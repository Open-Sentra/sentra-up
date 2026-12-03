//! The console hands its bound listener to a separate user process. A private Unix
//! socket lets later consoles discover or close that process without browser credentials.
use super::{auth::Login, serve, App, Paths};
use crate::{acquire, activity, Cli};
use anyhow::{anyhow, bail, ensure, Context, Result};
use std::{
    fs::{self, File, OpenOptions, TryLockError},
    io::{self, Read, Write},
    net::{Ipv4Addr, Shutdown, TcpListener},
    os::{
        fd::{AsFd, OwnedFd},
        unix::{fs::FileTypeExt, net::UnixStream, process::CommandExt},
    },
    path::PathBuf,
    process::{Command, Stdio},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::UnixListener,
    sync::watch,
};

const STATUS: u8 = b'?';
const CLOSE: u8 = b'X';
const CONTROL_TIMEOUT: Duration = Duration::from_secs(8);

fn directory() -> Result<File> {
    Ok(File::open(activity::state_directory()?)?)
}

// Keep the socket name short even when the user state directory is deeply nested.
#[cfg(not(target_os = "macos"))]
fn socket_path(dir: &File) -> Result<PathBuf> {
    Ok(crate::package::directory_path(dir)?.join("web.sock"))
}

#[cfg(target_os = "macos")]
fn socket_path(dir: &File) -> Result<PathBuf> {
    use std::{
        ffi::CStr,
        os::unix::{ffi::OsStrExt, fs::MetadataExt},
        path::Path,
    };
    let mut bytes = [0i8; libc::PATH_MAX as usize];
    // confstr returns the required size including the terminating NUL.
    let len = unsafe {
        libc::confstr(
            libc::_CS_DARWIN_USER_TEMP_DIR,
            bytes.as_mut_ptr(),
            bytes.len(),
        )
    };
    ensure!(
        len > 1 && len <= bytes.len(),
        "Darwin user temporary directory unavailable"
    );
    let path = Path::new(std::ffi::OsStr::from_bytes(
        unsafe { CStr::from_ptr(bytes.as_ptr()) }.to_bytes(),
    ));
    let meta = fs::symlink_metadata(path)?;
    ensure!(
        meta.is_dir() && meta.uid() == unsafe { libc::geteuid() } && meta.mode() & 0o077 == 0,
        "Expected a private macOS temporary directory"
    );
    let state = dir.metadata()?;
    Ok(path.join(format!("su-{:x}-{:x}.sock", state.dev(), state.ino())))
}

fn request(dir: &File, command: u8) -> Result<Option<u16>> {
    let mut stream = match UnixStream::connect(socket_path(dir)?) {
        Ok(stream) => stream,
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            ) =>
        {
            return Ok(None)
        }
        Err(e) => return Err(e.into()),
    };
    stream.set_read_timeout(Some(CONTROL_TIMEOUT))?;
    stream.set_write_timeout(Some(CONTROL_TIMEOUT))?;
    let mut bytes = [0; 2];
    let reply = stream
        .write_all(&[command])
        .and_then(|_| stream.read_exact(&mut bytes));
    match reply {
        Ok(()) => Ok(Some(u16::from_be_bytes(bytes))),
        // An authenticated browser may have closed this instance concurrently.
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::UnexpectedEof
                    | io::ErrorKind::ConnectionReset
                    | io::ErrorKind::BrokenPipe
            ) =>
        {
            Ok(None)
        }
        Err(e) => Err(e.into()),
    }
}

pub(super) fn active_port() -> Result<Option<u16>> {
    request(&directory()?, STATUS)
}

#[derive(serde::Serialize, serde::Deserialize)]
pub(super) enum PanelAddress {
    Started(u16),
    Existing(u16),
}
impl PanelAddress {
    pub(super) fn show(self) {
        match self {
            Self::Existing(port) => println!("Web panel is running: http://127.0.0.1:{port}"),
            Self::Started(port) => println!("Web panel: http://127.0.0.1:{port}\nYou can exit the console. To stop the panel, type close web or select Close web panel in the browser."),
        }
    }
}

pub(crate) fn close_panel() -> Result<()> {
    request(&directory()?, CLOSE)?;
    println!("The web panel is closed.");
    Ok(())
}

pub(super) fn launch(cli: &Cli, listener: TcpListener, login: &Login) -> Result<PanelAddress> {
    let (mut bootstrap, worker_end) = UnixStream::pair()?;
    let mut command = Command::new(std::env::current_exe()?);
    command.arg("--source-root").arg(acquire::source_dir(cli)?);
    if let Some(output) = &cli.output_root {
        command
            .arg("--output-root")
            .arg(std::path::absolute(output)?);
    }
    command
        .arg("web-worker")
        .stdin(OwnedFd::from(worker_end))
        .stdout(OwnedFd::from(listener))
        .stderr(Stdio::null());
    // setsid is async-signal-safe and leaves the terminal's process group before exec.
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = command.spawn().context("Could not start the web panel")?;
    drop(command);
    thread::spawn(move || {
        let _ = child.wait();
    });
    bootstrap.set_read_timeout(Some(Duration::from_secs(20)))?;
    serde_json::to_writer(&mut bootstrap, login)?;
    bootstrap.shutdown(Shutdown::Write)?;
    let ready: Ready = serde_json::from_reader(bootstrap.take(16 * 1024))
        .context("No startup response from the web panel")?;
    ready.map_err(|e| anyhow!(e))
}

struct Control {
    _directory: File,
    path: PathBuf,
    listener: UnixListener,
}
impl Drop for Control {
    fn drop(&mut self) {
        // The exclusive directory lock still belongs to this worker during unlink.
        let _ = fs::remove_file(&self.path);
    }
}

impl Control {
    async fn listen(&self, port: u16) -> io::Result<tokio::net::UnixStream> {
        loop {
            let (mut peer, _) = self.listener.accept().await?;
            match tokio::time::timeout(Duration::from_secs(1), peer.read_u8()).await {
                Ok(Ok(CLOSE)) => return Ok(peer),
                Ok(Ok(STATUS)) => {
                    let _ = peer.write_u16(port).await;
                }
                _ => {}
            }
        }
    }
}

// Hold the lock for the server's entire lifetime. After a crash, the kernel
// releases it and only the new owner is allowed to remove the stale socket.
fn claim(dir: &File) -> Result<Option<u16>> {
    let deadline = Instant::now() + CONTROL_TIMEOUT;
    loop {
        match dir.try_lock() {
            Ok(()) => return Ok(None),
            Err(TryLockError::Error(e)) => return Err(e.into()),
            Err(TryLockError::WouldBlock) => {
                if let Some(port) = request(dir, STATUS)? {
                    return Ok(Some(port));
                }
                ensure!(
                    Instant::now() < deadline,
                    "The web panel is starting or shutting down."
                );
                thread::sleep(Duration::from_millis(40));
            }
        }
    }
}

type Ready = Result<PanelAddress, String>;
fn reply(stream: &mut UnixStream, ready: Ready) -> Result<()> {
    serde_json::to_writer(&mut *stream, &ready)?;
    stream.shutdown(Shutdown::Write)?;
    Ok(())
}

pub(crate) fn worker(cli: &Cli) -> Result<()> {
    // The launcher transfers these sockets through exec using the standard
    // descriptors. Clone them with CLOEXEC and detach all job I/O from them.
    let mut bootstrap = UnixStream::from(io::stdin().as_fd().try_clone_to_owned()?);
    bootstrap
        .peer_addr()
        .context("Start web-worker with open web in the console")?;
    let listener = TcpListener::from(io::stdout().as_fd().try_clone_to_owned()?);
    let null = OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/null")?;
    rustix::stdio::dup2_stdin(&null)?;
    rustix::stdio::dup2_stdout(&null)?;
    let result = start_worker(cli, listener, &mut bootstrap);
    if let Err(e) = &result {
        let _ = reply(&mut bootstrap, Err(format!("{e:#}")));
    }
    result
}

fn start_worker(cli: &Cli, listener: TcpListener, bootstrap: &mut UnixStream) -> Result<()> {
    let address = listener.local_addr()?;
    ensure!(
        address.ip() == Ipv4Addr::LOCALHOST,
        "The web panel can only listen on localhost."
    );
    let port = address.port();
    let login: Login = serde_json::from_reader((&*bootstrap).take(4096))?;
    let dir = directory()?;
    if let Some(existing) = claim(&dir)? {
        return reply(bootstrap, Ok(PanelAddress::Existing(existing)));
    }
    let path = socket_path(&dir)?;
    match fs::symlink_metadata(&path) {
        Ok(meta) if meta.file_type().is_socket() => fs::remove_file(&path)?,
        Ok(_) => bail!("Another file occupies the web management socket path."),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    let source = acquire::source_dir(cli)?;
    let output = cli
        .output_root
        .clone()
        .unwrap_or_else(|| source.join("sentra-up-output"));
    let (stop, stopped) = watch::channel(false);
    let app = Arc::new(App {
        port,
        paths: Paths { source, output },
        login,
        access: Default::default(),
        jobs: Default::default(),
        journal: activity::Journal::open()?,
        stop,
    });
    listener.set_nonblocking(true)?;
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let http = tokio::net::TcpListener::from_std(listener)?;
            let control = Control {
                listener: UnixListener::bind(&path)?,
                path,
                _directory: dir,
            };
            reply(bootstrap, Ok(PanelAddress::Started(port)))?;
            let server = serve(http, app.clone(), stopped);
            tokio::pin!(server);
            let closing = tokio::select! {
                _ = &mut server => None,
                peer = control.listen(port) => {
                    app.stop.send_replace(true);
                    server.await;
                    Some(peer)
                }
            };
            app.jobs.lock().unwrap().shutdown();
            drop(control);
            if let Some(peer) = closing {
                peer?.write_u16(0).await?;
            }
            Ok(())
        })
}
