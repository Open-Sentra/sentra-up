use super::{actions::Form, Paths};
use crate::console;
use anyhow::{bail, ensure, Context, Result};
use serde::Serialize;
use std::{
    env, fs,
    io::{self, BufRead, BufReader, Read, Write},
    os::{
        fd::OwnedFd,
        unix::{
            fs::PermissionsExt,
            net::{UnixListener, UnixStream},
            process::CommandExt,
        },
    },
    process::{Child, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

const PROMPT_SOCKET: &str = "_SENTRA_UP_GET_PROMPT";
pub(crate) fn is_web_get() -> bool {
    env::var_os(PROMPT_SOCKET).is_some()
}
pub(crate) fn ask(text: &str) -> Result<Option<String>> {
    let mut stream =
        UnixStream::connect(env::var_os(PROMPT_SOCKET).context("Web session closed")?)?;
    writeln!(stream, "{}", serde_json::to_string(text)?)?;
    let mut line = String::new();
    if BufReader::new(stream)
        .take(32 * 1024)
        .read_line(&mut line)?
        == 0
    {
        bail!("Web operation cancelled.");
    }
    Ok(Some(serde_json::from_str(&line)?))
}

#[derive(Clone, Serialize)]
pub(super) struct Prompt {
    number: u64,
    text: String,
}
#[derive(Default, Clone, Serialize)]
pub(super) struct Report {
    id: u64,
    operation: String,
    status: String,
    log: String,
    truncated: bool,
    prompt: Option<Prompt>,
}
#[derive(Default)]
struct Active {
    output: Vec<u8>,
    report: Report,
    reply: Option<UnixStream>,
    cancelled: bool,
    count: u64,
    operation: Option<crate::activity::Operation>,
}
#[derive(Default)]
pub(super) struct Jobs {
    active: Arc<Mutex<Active>>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Jobs {
    pub fn report(&self) -> Report {
        let active = self.active.lock().unwrap();
        let mut report = active.report.clone();
        report
            .log
            .insert_str(0, &String::from_utf8_lossy(&active.output));
        report
    }
    pub fn start(
        &mut self,
        form: Form,
        paths: &Paths,
        db: &crate::activity::Journal,
        user: &str,
    ) -> Result<()> {
        ensure!(
            self.active.lock().unwrap().report.status != "running",
            "Finish or cancel the active operation first."
        );
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        let (args, cmd) = form.command()?;
        let admin = console::elevated(&cmd);
        let operation = db.begin("web", user, &cmd)?;
        if admin {
            operation.event(
                "system",
                "step",
                "Calling the installed CLI with administrator privileges.",
            );
        }
        let (child, logs, prompts) = (|| -> Result<_> {
            let mut command = console::native_command(admin, true)?;
            command.env_remove(PROMPT_SOCKET);
            if !admin {
                command
                    .arg("--source-root")
                    .arg(&paths.source)
                    .arg("--output-root")
                    .arg(&paths.output);
            }
            let prompts = if matches!(
                form.operation.as_str(),
                "get"
                    | "configure"
                    | "configure-set"
                    | "offline-create"
                    | "offline-install"
                    | "doctor"
                    | "remove-package"
            ) || matches!(&cmd, crate::Cmd::Start { component } if component == "all")
            {
                let dir = tempfile::Builder::new()
                    .permissions(fs::Permissions::from_mode(0o700))
                    .tempdir()?;
                let socket = dir.path().join("prompt");
                let listener = UnixListener::bind(&socket)?;
                listener.set_nonblocking(true)?;
                command.env(PROMPT_SOCKET, socket);
                Some((dir, listener))
            } else {
                None
            };
            let (logs, writer) = UnixStream::pair()?;
            logs.set_nonblocking(true)?;
            let stdout = OwnedFd::from(writer.try_clone()?);
            let stderr = OwnedFd::from(writer);
            operation.attach(&mut command);
            let child = command
                .args(&args)
                .process_group(0)
                .stdin(Stdio::null())
                .stdout(stdout)
                .stderr(stderr)
                .spawn()?;
            Ok((child, logs, prompts))
        })()
        .inspect_err(|_| operation.finish("failed"))?;
        let data = self.active.clone();
        {
            let mut active = data.lock().unwrap();
            let id = operation.id as u64;
            *active = Active {
                operation: Some(operation.clone()),
                report: Report {
                    id,
                    operation: form.operation,
                    status: "running".into(),
                    ..Default::default()
                },
                ..Default::default()
            };
        }
        self.worker = Some(thread::spawn(move || {
            let outcome = watch(
                child,
                logs,
                prompts.as_ref().map(|(_, socket)| socket),
                &data,
            );
            let mut a = data.lock().unwrap();
            a.report.prompt = None;
            a.reply = None;
            a.report.status = match outcome {
                Ok(true) if !a.cancelled => "done",
                _ if a.cancelled => "cancelled",
                Ok(_) => "failed",
                Err(e) => {
                    a.report.log.push_str(&format!("\n{e:#}"));
                    "failed"
                }
            }
            .into();
            operation.finish(&a.report.status);
        }));
        Ok(())
    }
    pub fn answer(&self, id: u64, number: u64, answer: &str) -> Result<()> {
        ensure!(answer.len() <= 4096, "Answer is too long.");
        let mut a = self.active.lock().unwrap();
        ensure!(
            !a.cancelled
                && a.report.id == id
                && a.report.prompt.as_ref().is_some_and(|p| p.number == number),
            "This question is no longer active."
        );
        let mut stream = a.reply.take().context("Question closed.")?;
        a.report.prompt = None;
        writeln!(stream, "{}", serde_json::to_string(answer)?)?;
        if let Some(op) = &a.operation {
            op.event("user", "answer", answer);
        }
        Ok(())
    }
    pub fn cancel(&self, id: u64) -> Result<()> {
        let mut a = self.active.lock().unwrap();
        ensure!(
            a.report.id == id && a.report.status == "running",
            "This operation has finished."
        );
        if let Some(op) = &a.operation {
            op.event("user", "cancel", "Cancellation requested.");
        }
        a.cancelled = true;
        a.reply = None;
        a.report.prompt = None;
        Ok(())
    }
    pub fn shutdown(&mut self) {
        {
            let mut a = self.active.lock().unwrap();
            if a.report.status == "running" && !a.cancelled {
                if let Some(op) = &a.operation {
                    op.event(
                        "system",
                        "cancel",
                        "Cancellation requested during panel shutdown.",
                    );
                }
            }
            a.cancelled = true;
            a.reply = None;
        }
        if let Some(worker) = self.worker.take() {
            // A transaction already handed to polkit/systemd can outlive the panel.
            // Give owned foreground processes time to exit and be reaped.
            let until = Instant::now() + Duration::from_secs(2);
            while !worker.is_finished() && Instant::now() < until {
                thread::sleep(Duration::from_millis(20));
            }
            if worker.is_finished() {
                let _ = worker.join();
            }
        }
    }
}

fn drain(logs: &mut UnixStream, data: &Mutex<Active>) -> io::Result<()> {
    let mut bytes = [0; 8192];
    for _ in 0..32 {
        match logs.read(&mut bytes) {
            Ok(0) => break,
            Ok(n) => {
                let mut a = data.lock().unwrap();
                a.output.extend_from_slice(&bytes[..n]);
                if a.output.len() > 80_000 {
                    let mut cut = a.output.len() - 64_000;
                    while a.output.get(cut).is_some_and(|b| b & 0xc0 == 0x80) {
                        cut += 1;
                    }
                    a.output.drain(..cut);
                    a.report.truncated = true;
                }
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

fn watch(
    mut child: Child,
    mut logs: UnixStream,
    listener: Option<&UnixListener>,
    data: &Mutex<Active>,
) -> Result<bool> {
    let mut stopped = None;
    let result = (|| -> Result<bool> {
        loop {
            drain(&mut logs, data)?;
            if data.lock().unwrap().cancelled {
                // Keep the child unreaped during the grace period so its group ID cannot be reused.
                if stopped.is_none() {
                    unsafe {
                        libc::kill(-(child.id() as i32), libc::SIGTERM);
                    }
                    stopped = Some(Instant::now());
                }
                if stopped.is_some_and(|t| t.elapsed() < Duration::from_millis(350)) {
                    thread::sleep(Duration::from_millis(35));
                    continue;
                }
                unsafe {
                    libc::kill(-(child.id() as i32), libc::SIGKILL);
                }
            }
            if let Some(status) = child.try_wait()? {
                drain(&mut logs, data)?;
                if !status.success() {
                    let mut active = data.lock().unwrap();
                    if let Some(op) = &active.operation {
                        op.event("system", "exit", &status.to_string());
                    }
                    active
                        .report
                        .log
                        .push_str(&format!("\nOperation ended ({status})."));
                }
                return Ok(status.success());
            }
            if !data.lock().unwrap().cancelled {
                if let Some((stream, _)) = listener.and_then(|socket| socket.accept().ok()) {
                    stream.set_read_timeout(Some(Duration::from_secs(1)))?;
                    let mut line = String::new();
                    BufReader::new(&stream).take(8192).read_line(&mut line)?;
                    let prompt: String = serde_json::from_str(&line)?;
                    let mut a = data.lock().unwrap();
                    if let Some(op) = &a.operation {
                        op.event("system", "prompt", &prompt);
                    }
                    a.count += 1;
                    a.report.prompt = Some(Prompt {
                        number: a.count,
                        text: prompt,
                    });
                    a.reply = Some(stream);
                }
            }
            thread::sleep(Duration::from_millis(35));
        }
    })();
    if result.is_err() && matches!(child.try_wait(), Ok(None)) {
        unsafe {
            libc::kill(-(child.id() as i32), libc::SIGKILL);
        }
        let _ = child.wait();
    }
    result
}
