use super::*;
use serde_json::Value;

#[derive(Serialize)]
struct Check {
    name: &'static str,
    status: &'static str,
    detail: String,
    next: &'static str,
}
fn check(name: &'static str, result: Result<String>, next: &'static str) -> Check {
    match result {
        Ok(detail) => Check {
            name,
            status: "pass",
            detail,
            next: "",
        },
        Err(err) => Check {
            name,
            status: if err
                .downcast_ref::<std::io::Error>()
                .is_some_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied)
            {
                "restricted"
            } else {
                "fail"
            },
            detail: err.to_string(),
            next,
        },
    }
}
fn restricted(name: &'static str) -> Check {
    Check {
        name,
        status: "restricted",
        detail: "This probe uses a protected service account.".into(),
        next: "Run doctor --admin to check this endpoint.",
    }
}
fn http(account: Option<&str>, socket: Option<&str>, url: &str) -> Result<String> {
    let mut cmd = if let Some(account) = account {
        install::as_user(account, "/usr/bin/curl")
    } else {
        Command::new("/usr/bin/curl")
    };
    cmd.args([
        "-q",
        "--noproxy",
        "*",
        "--max-time",
        "3",
        "--silent",
        "--show-error",
        "--max-filesize",
        "131072",
        "--write-out",
        "\n%{http_code}",
    ]);
    if let Some(sock) = socket {
        cmd.args(["--unix-socket", sock]);
    }
    let response = output(cmd.arg(url))?;
    let (body, status) = response.rsplit_once('\n').unwrap_or(("", response.trim()));
    let value: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    let mut reasons = Vec::new();
    if let Some(reason) = value["kafka_progress"]["reason"]
        .as_str()
        .filter(|r| ident(r))
    {
        reasons.push(format!("Kafka progress: {reason}"));
    }
    if let Some(capabilities) = value["capabilities"].as_array() {
        for c in capabilities
            .iter()
            .filter(|c| c["requirement"] == "required" && c["state"] != "available")
        {
            if let (Some(name), Some(reason)) = (
                c["name"].as_str().filter(|v| ident(v)),
                c["reason"].as_str().filter(|v| ident(v)),
            ) {
                reasons.push(format!("{name}: {reason}"));
            }
        }
    }
    let mut message = format!("HTTP {status}");
    if !reasons.is_empty() {
        message.push_str(&format!(" ({})", reasons.join(", ")));
    }
    ensure!(status == "200", "{message}");
    Ok(message)
}

fn compose_probe(args: &[&str]) -> Result<String> {
    let docker = install::compose();
    let mut cmd = Command::new("/usr/bin/timeout");
    cmd.env_clear()
        .env("HOME", "/root")
        .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
        .current_dir("/")
        .args(["--kill-after=2", "12"])
        .arg(docker.get_program())
        .args(docker.get_args())
        .args(args);
    output(&mut cmd)
}

pub fn doctor(admin: bool, as_json: bool) -> Result<()> {
    let root = unsafe { libc::geteuid() } == 0;
    if admin && !root {
        let mut cmd = console::native_command(true, crate::web::jobs::is_web_get())?;
        cmd.args(["doctor", "--admin"]);
        if as_json {
            cmd.arg("--json");
        }
        return crate::checked(&mut cmd);
    }
    let mut rows = Vec::new();
    for e in catalog::ENGINES {
        if e.docker() {
            if release_set::installed(Path::new("/"), e.id)?.is_none() {
                continue;
            }
            rows.push(check(
                "Sentra Web HTTP",
                super::web_probe_url().and_then(|url| http(None, None, &url)),
                "Inspect the Web Compose containers and sentra-web.service journal.",
            ));
        }
        let state = system_state(e.unit, "ActiveState");
        rows.push(check(
            e.unit,
            (|| {
                ensure!(state == "active", "Service state: {state}");
                Ok(state)
            })(),
            "Inspect the operation's service logs and run configure plan.",
        ));
    }
    let (settings, profile) = match read_settings() {
        Ok(Some(s)) if s.port_offset <= 9900 && s.port_offset % 100 == 0 => {
            (Some(s), Ok("Recorded configuration".into()))
        }
        Ok(Some(_)) => (None, Err(anyhow::anyhow!("Invalid recorded port offset"))),
        Ok(None) => (None, Err(anyhow::anyhow!("No shared-host configuration"))),
        Err(e) => (None, Err(e)),
    };
    rows.push(check(
        "Shared-host profile",
        profile,
        "Run configure plan to review the first installation.",
    ));
    if let Some(s) = settings {
        rows.push(check(
            "TAP capture interface",
            (|| {
                ensure!(
                    ident(&s.interface) && Path::new("/sys/class/net").join(&s.interface).is_dir(),
                    "Capture interface {} is unavailable",
                    s.interface
                );
                Ok(s.interface.clone())
            })(),
            "Check the capture NIC on this host.",
        ));
        let rule_check = || -> Result<String> {
            let text = fs::read_to_string("/etc/sentra-tap/sentra-tap.toml")?;
            let config: toml::Value = toml::from_str(&text)?;
            let rules = config
                .get("signatures")
                .and_then(|v| v.get("rules_files"))
                .and_then(|v| v.as_array())
                .context("Missing signatures.rules_files")?;
            ensure!(!rules.is_empty(), "No rule files configured");
            for item in rules {
                let file = item.as_str().context("Invalid rule path")?;
                let path = Path::new(file);
                ensure!(
                    path.is_absolute() && fs::metadata(path)?.is_file(),
                    "Rule file unavailable: {file}"
                );
                if root {
                    ensure!(
                        install::as_user("sentra-tap", "/usr/bin/test")
                            .arg("-r")
                            .arg(path)
                            .status()?
                            .success(),
                        "TAP cannot read {file}"
                    );
                } else {
                    fs::File::open(path)?;
                }
            }
            Ok(format!("{} readable configured rules", rules.len()))
        };
        rows.push(check(
            "TAP rules",
            rule_check(),
            "Check the rule paths and service-account permissions with doctor --admin.",
        ));
        let port = ports(s.port_offset)["kafka_ui"];
        rows.push(check(
            "Kafka UI broker connection",
            (|| {
                let res = output(Command::new("/usr/bin/curl").args([
                    "-q",
                    "--noproxy",
                    "*",
                    "-fsS",
                    "--max-time",
                    "4",
                    &format!("http://127.0.0.1:{port}/api/clusters"),
                ]))?;
                ensure!(
                    serde_json::from_str::<Vec<Value>>(&res)?
                        .iter()
                        .any(|v| v["name"] == "Sentra" && v["status"] == "ONLINE"),
                    "Kafka UI has no online Sentra broker"
                );
                Ok("Kafka UI reports the Sentra broker ONLINE".into())
            })(),
            "Inspect Kafka and Kafka UI in the shared Compose stack.",
        ));
        rows.push(if root {
            check(
                "Kafka metadata",
                compose_probe(&[
                    "exec",
                    "-T",
                    "kafka",
                    "/opt/kafka/bin/kafka-topics.sh",
                    "--bootstrap-server",
                    &format!("127.0.0.1:{}", ports(s.port_offset)["authenticated_broker"]),
                    "--command-config",
                    "/etc/sentra-admin.properties",
                    "--list",
                ])
                .and_then(|topics| {
                    ensure!(
                        topics.lines().any(|t| t == "sentra.features.v1"),
                        "Expected feature topic is missing"
                    );
                    Ok("Read broker metadata and found sentra.features.v1".into())
                }),
                "Inspect Kafka listeners, topic provisioning and broker credentials.",
            )
        } else {
            restricted("Kafka metadata")
        });
        rows.push(if root {
            check(
                "PostgreSQL",
                compose_probe(&[
                    "exec",
                    "-T",
                    "--user",
                    "postgres",
                    "postgres",
                    "psql",
                    "-XAt",
                    "-U",
                    "postgres",
                    "-d",
                    "cartograph",
                    "-c",
                    "SELECT 1",
                ])
                .and_then(|v| {
                    ensure!(v == "1", "Unexpected SQL response");
                    Ok("Cartograph database answered SELECT 1".into())
                }),
                "Inspect PostgreSQL health and the Cartograph database.",
            )
        } else {
            restricted("PostgreSQL")
        });
        let manager = if s.origin.is_some() {
            http(None, None, "http://127.0.0.1:8090/ready")
        } else {
            let account = (root.then(|| install::user(s.uid))).transpose();
            account.and_then(|name| {
                http(
                    name.as_deref(),
                    Some("/run/sentra-manager-cli/manager.sock"),
                    "http://localhost/ready",
                )
            })
        };
        rows.push(check(
            "Manager readiness",
            manager,
            "Check the Manager profile, operator access and service journal.",
        ));
        for (label, account, socket, url) in [
            (
                "Physics readiness",
                Some("sentra-physics"),
                None,
                "http://127.0.0.1:8083/health/ready",
            ),
            (
                "TAP readiness",
                Some("sentra-manager"),
                None,
                "http://127.0.0.1:9090/ready",
            ),
            (
                "Cartograph serve",
                None,
                None,
                "http://127.0.0.1:9464/ready",
            ),
            (
                "Cartograph ingest",
                None,
                None,
                "http://127.0.0.1:9465/ready",
            ),
            (
                "Cartograph worker",
                None,
                None,
                "http://127.0.0.1:9466/ready",
            ),
        ] {
            rows.push(if account.is_some() && !root {
                restricted(label)
            } else {
                check(
                    label,
                    http(account, socket, url),
                    "Inspect the service journal and the dependency checks above.",
                )
            });
        }
    }
    let healthy = rows.iter().all(|c| c.status == "pass");
    if as_json {
        crate::print_json(&json!({"healthy":healthy,"checks":rows}))?;
    } else {
        for c in rows {
            println!(
                "[{}] {} · {} {}",
                c.status,
                c.name,
                console::terminal::field(c.detail),
                c.next
            );
        }
    }
    Ok(())
}
