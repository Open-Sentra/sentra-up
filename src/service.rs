use crate::{
    catalog::{selection, Engine},
    host, systemctl,
};
use anyhow::{bail, ensure, Context, Result};
use std::{
    env,
    io::{Read, Write},
    net::Shutdown,
    os::{
        fd::FromRawFd,
        unix::net::{UnixListener, UnixStream},
    },
    path::Path,
    time::Duration,
};
const SOCKET: &str = "/run/sentra-up.sock";
fn action(op: &str) -> Result<()> {
    ensure!(
        matches!(op, "start" | "stop" | "status" | "enable" | "disable"),
        "unknown service action"
    );
    Ok(())
}
pub fn client(op: &str, component: &str) -> Result<()> {
    crate::activity::step(&format!(
        "Requested {op} for {component} through the socket."
    ));
    action(op)?;
    selection(component)?;
    let mut s = UnixStream::connect(SOCKET).map_err(|e| {
        let advice = match e.kind() {
            std::io::ErrorKind::PermissionDenied => {
                "Administrator access is required for this service command."
            }
            std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused => {
                "Check systemctl status sentra-up.socket sentra-up.service on the Linux host."
            }
            _ => "Check the management socket and system journal.",
        };
        anyhow::Error::new(e).context(format!(
            "Cannot {op} {component} through {SOCKET}. {advice}"
        ))
    })?;
    writeln!(s, "{op} {component}")?;
    s.shutdown(Shutdown::Write)?;
    let mut response = String::new();
    s.take(65536).read_to_string(&mut response)?;
    if let Some(body) = response.strip_prefix("OK\n") {
        if let Some(text) = crate::console::service_view::reply(op, body) {
            print!("{text}");
        } else {
            print!("{}", crate::console::terminal::document(body));
        }
        Ok(())
    } else {
        bail!(
            "{}",
            response
                .strip_prefix("ERR\n")
                .unwrap_or("invalid controller response")
                .trim()
        )
    }
}
fn query(args: &[&str]) -> Result<(bool, String)> {
    let output = systemctl().args(args).output()?;
    let mut body = String::from_utf8_lossy(&output.stdout).into_owned();
    body.push_str(&String::from_utf8_lossy(&output.stderr));
    Ok((output.status.success(), body.trim().into()))
}
fn preflight(op: &str, e: &Engine) -> Result<()> {
    let starting = matches!(op, "start" | "enable");
    host::validate_installed(Path::new("/"), e, starting)?;
    if starting && !e.policy_units.is_empty() {
        let (ok, state) = query(&[
            "show",
            "--property=LoadState",
            "--value",
            "sentra-loopback-policy.service",
        ])?;
        ensure!(
            ok && state == "loaded",
            "install Control Plane's loopback policy before starting {}",
            e.id
        );
    }
    if starting && e.id == "physics" && !crate::configure::shared()? {
        for unit in ["redis.service", "redis-server.service"] {
            ensure!(
                !query(&["is-active", "--quiet", unit])?.0
                    && !query(&["is-enabled", "--quiet", unit])?.0,
                "{unit} conflicts with sentra-redis.service"
            );
        }
    }
    Ok(())
}
fn service_units(e: &Engine) -> impl Iterator<Item = &str> {
    std::iter::once(e.unit).chain(e.assets.iter().filter_map(|asset| {
        let unit = asset.dest.strip_prefix("/etc/systemd/system/")?;
        (e.unit.ends_with(".target") && unit.ends_with(".service") && !unit.contains('/'))
            .then_some(unit)
    }))
}
fn handle(request: &str) -> Result<String> {
    let parts: Vec<_> = request.split_whitespace().collect();
    ensure!(parts.len() == 2, "expected ACTION COMPONENT");
    let op = parts[0];
    action(op)?;
    let mut engines = selection(parts[1])?;
    // The four-engine profile predates the containerized Web package.
    if parts[1] == "all" && op != "status" {
        let web = crate::catalog::engine("web")?;
        if !Path::new(&host::receipt(web)).try_exists()? {
            engines.retain(|e| !e.docker());
        }
    }
    if matches!(op, "stop" | "disable") {
        engines.reverse();
    }
    // Hold a shared lock from preflight through the systemd operation. An
    // upgrade takes the exclusive lock before inspecting or replacing files.
    let _installation = if op != "status" {
        let path = host::destination(Path::new("/"), &format!("{}/install.lock", host::STATE))?;
        let file = std::fs::File::open(path).context("No managed installation lock")?;
        file.try_lock_shared()
            .context("Engine installation in progress. Retry after it completes")?;
        Some(file)
    } else {
        None
    };
    if op != "status" {
        for e in &engines {
            preflight(op, e)?;
        }
    }
    let mut result = String::new();
    for e in engines {
        if op == "status" {
            let managed = host::validate_installed(Path::new("/"), e, false).is_ok();
            result.push_str(&format!("{} managed={managed}\n", e.id));
            for unit in service_units(e) {
                let (ok, state) = query(&[
                    "show",
                    "--property=Id,LoadState,ActiveState,SubState,UnitFileState",
                    unit,
                ])?;
                ensure!(
                    ok || state.lines().any(|line| line == "LoadState=not-found"),
                    "Could not read {unit} from systemd: {state}"
                );
                result.push_str(&format!("{state}\n"));
            }
            if e.docker() && managed {
                let output = std::process::Command::new("/usr/bin/docker")
                    .args([
                        "--host",
                        "unix:///var/run/docker.sock",
                        "ps",
                        "--all",
                        "--filter",
                        "label=com.docker.compose.project=sentra-web",
                        "--filter",
                        "label=com.docker.compose.oneoff=False",
                        "--format",
                        "{{.Names}} {{.Status}}",
                    ])
                    .output()?;
                if output.status.success() {
                    result.push_str(&String::from_utf8_lossy(&output.stdout));
                }
            }
            continue;
        }
        let command = if op == "start" && e.docker() && query(&["is-active", "--quiet", e.unit])?.0
        {
            "reload"
        } else {
            op
        };
        let (ok, details) = query(&[command, e.unit])?;
        ensure!(
            ok,
            "{result}Could not {op} {}: {details}\nInspect the unit with journalctl -u {}.",
            e.unit,
            e.unit
        );
        if op == "start" {
            for unit in service_units(e) {
                ensure!(
                    query(&["is-active", "--quiet", unit])?.0,
                    "{result}{unit} did not become active; inspect journalctl -u {unit}"
                );
            }
        }
        result.push_str(&format!("{op} {} OK\n", e.unit));
    }
    Ok(result)
}
fn respond(s: &mut UnixStream) -> Result<()> {
    s.set_read_timeout(Some(Duration::from_secs(5)))?;
    s.set_write_timeout(Some(Duration::from_secs(5)))?;
    let mut data = String::new();
    s.take(129).read_to_string(&mut data)?;
    ensure!(data.len() <= 128, "request too long");
    let reply = match handle(&data) {
        Ok(body) => format!("OK\n{body}"),
        Err(e) => format!("ERR\n{e:#}\n"),
    };
    s.write_all(reply.as_bytes())?;
    Ok(())
}
pub fn serve() -> Result<()> {
    ensure!(
        env::var("LISTEN_PID").ok().as_deref() == Some(&std::process::id().to_string())
            && env::var("LISTEN_FDS").as_deref() == Ok("1"),
        "expected sentra-up.socket from systemd"
    );
    // systemd hands the listening Unix socket to this process on fd 3.
    let listener = unsafe { UnixListener::from_raw_fd(3) };
    ensure!(
        listener.local_addr()?.as_pathname() == Some(Path::new(SOCKET)),
        "unexpected administration socket"
    );
    for conn in listener.incoming() {
        if let Err(e) = respond(&mut conn?) {
            eprintln!("request: {e:#}");
        }
    }
    Ok(())
}
