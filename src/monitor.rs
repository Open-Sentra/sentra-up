use crate::{catalog, systemctl};
use anyhow::{bail, ensure, Context, Result};
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

#[cfg(not(target_os = "macos"))]
fn counters() -> Option<(u64, u64)> {
    let s = fs::read_to_string("/proc/stat").ok()?;
    let ticks: Vec<u64> = s
        .lines()
        .next()?
        .split_whitespace()
        .skip(1)
        .take(8)
        .map(str::parse)
        .collect::<Result<_, _>>()
        .ok()?;
    Some((ticks.iter().sum(), ticks.get(3)? + ticks.get(4)?))
}
#[cfg(not(target_os = "macos"))]
fn numbers(path: &str) -> Vec<f64> {
    fs::read_to_string(path)
        .unwrap_or_default()
        .split_whitespace()
        .filter_map(|s| s.parse().ok())
        .collect()
}
#[cfg(not(target_os = "macos"))]
pub fn metrics() -> Value {
    let first = counters();
    std::thread::sleep(std::time::Duration::from_millis(150));
    let cpu = first.zip(counters()).and_then(|((a, i), (b, j))| {
        let total = b.checked_sub(a)?;
        let busy = total.checked_sub(j.checked_sub(i)?)?;
        (total > 0).then(|| 100.0 * busy as f64 / total as f64)
    });
    let info = fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let kb = |key: &str| {
        info.lines()
            .find_map(|l| {
                l.strip_prefix(key)?
                    .split_whitespace()
                    .next()?
                    .parse::<u64>()
                    .ok()
            })
            .map(|n| n * 1024)
    };
    let mem=kb("MemTotal:").zip(kb("MemAvailable:")).map(|(total,available)| {
        json!({"total":total, "used":total.saturating_sub(available), "available":available})
    });
    let cpu_count = fs::read_to_string("/proc/stat").ok().map(|s| {
        s.lines()
            .filter(|l| {
                l.strip_prefix("cpu")
                    .and_then(|s| s.as_bytes().first())
                    .is_some_and(u8::is_ascii_digit)
            })
            .count()
    });
    json!({
        "sampled":crate::activity::now(),
        "host":fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default().trim(),
        "cpu_percent":cpu, "cpus":cpu_count, "memory":mem, "disk":disk_metrics(),
        "uptime":numbers("/proc/uptime").first(),
        "load":numbers("/proc/loadavg").into_iter().take(3).collect::<Vec<_>>()
    })
}
fn disk_metrics() -> Option<Value> {
    rustix::fs::statvfs("/").ok().map(|v| {
        json!({
            "mount":"/", "total":v.f_blocks*v.f_frsize,
            "used":(v.f_blocks-v.f_bfree)*v.f_frsize, "available":v.f_bavail*v.f_frsize
        })
    })
}

#[cfg(target_os = "macos")]
pub fn metrics() -> Value {
    use sysinfo::{System, MINIMUM_CPU_UPDATE_INTERVAL};
    let mut system = System::new();
    system.refresh_cpu_usage();
    system.refresh_memory();
    std::thread::sleep(MINIMUM_CPU_UPDATE_INTERVAL);
    system.refresh_cpu_usage();
    let load = System::load_average();
    json!({
        "sampled":crate::activity::now(), "host":System::host_name().unwrap_or_default(),
        "cpu_percent":system.global_cpu_usage(), "cpus":system.cpus().len(),
        "memory":{"total":system.total_memory(), "used":system.used_memory(), "available":system.available_memory()},
        "disk":disk_metrics(), "uptime":System::uptime(), "load":[load.one,load.five,load.fifteen]
    })
}
pub fn services() -> Value {
    if cfg!(target_os = "macos") {
        return json!({"sampled":crate::activity::now(),"units":[],"error":"Engine services run on Linux hosts with systemd."});
    }
    let mut units = Vec::new();
    for e in catalog::ENGINES {
        units.push((Some(e.id), e.unit, true));
        let mut seen = BTreeSet::from([e.unit]);
        for a in e.assets {
            if let Some(u) = a
                .dest
                .strip_prefix("/etc/systemd/system/")
                .filter(|s| !s.contains('/') && s.ends_with(".service"))
            {
                if seen.insert(u) {
                    units.push((Some(e.id), u, false));
                }
            }
        }
    }
    for u in [
        "sentra-up.service",
        "sentra-up.socket",
        "sentra-loopback-policy.service",
    ] {
        units.push((None, u, false));
    }
    const PROPERTIES: &str = "--property=Id,LoadState,ActiveState,SubState,UnitFileState,MainPID,ActiveEnterTimestamp,NRestarts,MemoryCurrent";
    let output = systemctl()
        .env("SYSTEMD_BUS_TIMEOUT", "3s")
        .args(["show", "--all", PROPERTIES])
        .args(units.iter().map(|(_, unit, _)| unit))
        .output();
    let mut properties = BTreeMap::new();
    let mut error = None;
    match output {
        Ok(o) => {
            let text = String::from_utf8_lossy(&o.stdout);
            for section in text.trim().split("\n\n") {
                let fields: BTreeMap<String, String> = section
                    .lines()
                    .filter_map(|s| s.split_once('='))
                    .map(|(a, b)| (a.into(), b.into()))
                    .collect();
                if let Some(id) = fields.get("Id") {
                    properties.insert(id.clone(), fields);
                }
            }
            if !o.status.success() {
                error = Some(String::from_utf8_lossy(&o.stderr).trim().to_string());
            }
        }
        Err(e) => error = Some(e.to_string()),
    }
    let rows=units.into_iter().map(|(owner,unit,primary)|json!({"owner":owner,"unit":unit,"primary":primary,"properties":properties.get(unit)})).collect::<Vec<_>>();
    json!({"sampled":crate::activity::now(),"units":rows,"error":error})
}

fn record(path: &Path) -> Result<Value> {
    let f = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(path)?;
    let m = f.metadata()?;
    ensure!(
        m.is_file() && m.len() <= 2_000_000,
        "Invalid package record."
    );
    let mut buf = Vec::new();
    f.take(2_000_001).read_to_end(&mut buf)?;
    ensure!(buf.len() <= 2_000_000, "Package record is too large.");
    Ok(serde_json::from_slice(&buf)?)
}
pub fn packages(out: &Path) -> Result<Vec<Value>> {
    let mut rows = Vec::new();
    let dir = match out.join("releases").read_dir() {
        Ok(dir) => dir,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(rows),
        Err(e) => return Err(e.into()),
    };
    for ent in dir {
        let ent = ent?;
        if !ent.file_type()?.is_dir() {
            continue;
        }
        let path = ent.path();
        for (name, kind) in [
            ("build-record.json", "build"),
            ("release-record.json", "release"),
            ("manifest.json", "legacy"),
        ] {
            let file = path.join(name);
            if fs::symlink_metadata(&file).is_err() {
                continue;
            }
            let id = ent.file_name().to_string_lossy().into_owned();
            let meta = record(&file);
            let row = match meta {
                Ok(r) => {
                    let source = &r["sources"][0];
                    let repository = r
                        .get("repository")
                        .or_else(|| r.get("source_repository"))
                        .or_else(|| source.get("project"));
                    let commit = source
                        .get("commit")
                        .or_else(|| r.get("commit"))
                        .or_else(|| r.get("source_commit"));
                    let mut files = BTreeMap::new();
                    if let Some(inventory) = r["artifacts"].as_object() {
                        for (path, digest) in inventory {
                            if let Some(digest) = digest.as_str() {
                                files.insert(path.as_str(), digest);
                            }
                        }
                    } else if let (Some(path), Some(sha)) = (
                        r["artifact"]["path"].as_str(),
                        r["artifact"]["sha256"].as_str(),
                    ) {
                        files.insert(path, sha);
                    }
                    json!({
                        "id":id, "path":path, "kind":kind, "record":name,
                        "component":r.get("profile").or_else(||r.get("component")),
                        "version":r["version"], "commit":commit, "repository":repository,
                        "artifacts":files.len(), "files":files, "state":r.get("state"), "tag":r.get("tag"), "plan":r.get("plan_id")
                    })
                }
                Err(e) => {
                    json!({"id":id,"path":path,"kind":kind,"error":e.to_string(),"record":name})
                }
            };
            rows.push(row);
            break;
        }
    }
    rows.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
    Ok(rows)
}
#[derive(Serialize)]
pub struct Entry {
    name: String,
    path: PathBuf,
    directory: bool,
}
pub fn browse(path: &Path, offset: usize) -> Result<Value> {
    let dir = fs::canonicalize(path)
        .with_context(|| format!("Could not open directory: {}", path.display()))?;
    ensure!(dir.is_dir(), "Select a directory.");
    let mut entries = Vec::new();
    for item in dir.read_dir()? {
        let item = item?;
        let Ok(m) = fs::metadata(item.path()) else {
            continue;
        };
        if !m.is_dir() && !m.is_file() {
            continue;
        }
        entries.push(Entry {
            name: item.file_name().to_string_lossy().into_owned(),
            path: item.path(),
            directory: m.is_dir(),
        });
    }
    entries.sort_by(|a, b| {
        b.directory
            .cmp(&a.directory)
            .then_with(|| a.name.cmp(&b.name))
    });
    let total = entries.len();
    let rows: Vec<_> = entries.into_iter().skip(offset).take(200).collect();
    Ok(json!({"path":dir,"parent":dir.parent(),"total":total,"offset":offset,"entries":rows}))
}

#[derive(Serialize)]
pub struct Guide {
    pub id: &'static str,
    pub title: &'static str,
    pub group: &'static str,
    pub description: &'static str,
}
const fn guide(
    id: &'static str,
    title: &'static str,
    group: &'static str,
    description: &'static str,
) -> Guide {
    Guide {
        id,
        title,
        group,
        description,
    }
}
pub const GUIDES:&[Guide]=&[
    guide("get","Get and install an engine","Acquisition","Download the selected engine from GitHub Releases or prepare its source repository. Build and installation steps require confirmation."),
    guide("plan","Show the installation plan","Inspection","List the engine executable, unit files and required system inputs from the catalog."),
    guide("inspect","Inspect the source repository","Inspection","Check the local Git commit, Cargo lockfile and service files used for the build."),
    guide("build","Build from source","Acquisition","Build the selected commit in a separate directory. The package records the version, source and file hashes."),
    guide("verify","Verify package integrity","Package","Compare files in the selected directory against the package inventory and SHA-256 records."),
    guide("remove-package","Remove prepared packages","Package","Choose a release ID or all prepared packages in this workspace. You can remove the workspace copy of an installed release. Installed services and exported archives are kept."),
    guide("pack","Create a release archive","Package","Convert a verified package into an archive for GitHub Releases."),
    guide("export-v2","Create a sentractl candidate","Package","Generate a v2 manifest for signing. Supply the signing key ID and a new output directory."),
    guide("install","Install a prepared package","Installation","Verify the package and install the engine files under the target root. Optionally supply a configuration file."),
    guide("install-policy","Install network policy","Installation","Install the Control Plane loopback policy and systemd dependencies under the selected root."),
    guide("manager-config","Generate Manager configuration","Installation","Fill in the Control Plane template with the local user ID. You can save the result as a TOML file."),
    guide("setup","Install the management service","Installation","Install the Sentra Up executable, socket and management service under the target root. Select upgrade to update an existing installation."),
    guide("run","Run a package in the foreground","Execution","Verify the package and run the engine with the supplied arguments. Monitor its output here or cancel the web job."),
    guide("status","Query service status","Service","Query the management socket for engine installation and systemd state."),
    guide("configure","Prepare and Start All","Service","Review host networking, packages, Kafka and database settings. Confirm the shared-host plan before installing and starting all selected engines."),
    guide("configure-plan","Preview engine changes","Inspection","Compare installed and selected release IDs before changing any services."),
    guide("doctor","Run health checks","Inspection","Check the capture interface, rules, broker, database and engine readiness. Administrator access enables protected probes."),
    guide("release-set","Save a verified release set","Package","Export the installed engine versions and SHA-256 records from the last successful configure start."),
    guide("configure-set","Start a saved release set","Service","Verify the prepared packages against a release set and review this host's settings before startup."),
    guide("offline-create","Create an offline kit","Package","Archive the controller, pinned engine packages, Physics database extensions and Docker images for a disconnected Linux host."),
    guide("offline-install","Install an offline kit","Installation","Verify the archive with its trusted SHA-256, import its packages and images, then review the target host configuration."),
    guide("start","Start service","Service","Check the installation and dependencies, then start the selected engine's primary unit."),
    guide("stop","Stop service","Service","Stop the engine's primary unit. Selecting all engines applies the shutdown order."),
    guide("enable","Enable at boot","Service","Check the installation, then enable the engine's systemd unit at boot."),
    guide("disable","Disable at boot","Service","Remove the engine's autostart links. Use Stop to stop a running engine."),
];
pub fn explain(op: Option<&str>) -> Result<()> {
    if let Some(name) = op {
        let Some(g) = GUIDES.iter().find(|g| g.id == name) else {
            bail!("Unknown operation: {name}")
        };
        println!("{} · {}\n{}", g.id, g.title, g.description);
    } else {
        for g in GUIDES {
            println!("{:<16} {}", g.id, g.title);
        }
    }
    Ok(())
}

pub fn overview(db: &crate::activity::Journal) -> Result<Value> {
    Ok(json!({"metrics":metrics(),"services":services(),"operations":db.operations(None,None)?}))
}
