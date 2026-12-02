use crate::{activity, catalog, console};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::{collections::BTreeSet, path::Path, process::Command};

pub fn read(db: &activity::Journal, id: i64, admin: bool, graphical: bool) -> Result<Value> {
    let op = db
        .operations(Some(id), None)?
        .pop()
        .context("Unknown operation ID")?;
    let mut units = BTreeSet::new();
    match op.operation.as_str() {
        "configure" | "offline" | "start" | "stop" | "enable" | "disable" | "install"
        | "status" => {
            let target = Path::new(&op.target)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("");
            let all = op.operation == "configure"
                || (op.operation == "offline" && op.inputs["action"].get("install").is_some())
                || op.target == "all";
            for e in catalog::ENGINES {
                if all || target == e.id || target.starts_with(&format!("{}-", e.id)) {
                    units.insert(e.unit);
                    units.extend(e.assets.iter().filter_map(|a| {
                        a.dest
                            .strip_prefix("/etc/systemd/system/")
                            .filter(|u| !u.contains('/') && u.ends_with(".service"))
                    }));
                }
            }
            if all {
                units.extend(["sentra-up-infra.service", "sentra-loopback-policy.service"]);
            }
        }
        "setup" => {
            units.insert("sentra-up.service");
        }
        _ => {}
    }
    let ended = op.ended.unwrap_or_else(activity::now);
    let ts = |ms: i64| format!("@{}.{:03}", ms / 1000, ms % 1000);
    let mut entries = Vec::new();
    let mut restricted = false;
    let note = if units.is_empty() {
        "This operation has no associated system service.".to_string()
    } else {
        let journal = Path::new("/usr/bin/journalctl");
        let mut cmd = if admin && unsafe { libc::geteuid() } != 0 {
            console::admin_program(journal, graphical)
        } else {
            Command::new(journal)
        };
        cmd.env("LC_ALL", "C");
        cmd.args([
            "--system",
            "--no-pager",
            "--output=json",
            "--output-fields=MESSAGE,_SYSTEMD_UNIT,UNIT,PRIORITY",
            "--lines=200",
            "--since",
            &ts(op.started),
            "--until",
            &ts(ended),
        ]);
        for u in &units {
            cmd.args(["--unit", u]);
        }
        let res = cmd.output()?;
        let note = String::from_utf8_lossy(&res.stderr).trim().to_string();
        restricted = !admin
            && (note.contains("insufficient permissions") || note.contains("not seeing messages"));
        ensure!(
            res.status.success() || restricted,
            "Cannot read the system journal: {note}"
        );
        for line in res.stdout.split(|b| *b == b'\n').filter(|s| !s.is_empty()) {
            let row: Value = serde_json::from_slice(line)?;
            entries.push(json!({"time_us":row["__REALTIME_TIMESTAMP"],"unit":row.get("UNIT").or(row.get("_SYSTEMD_UNIT")),"priority":row["PRIORITY"],"message":row["MESSAGE"].as_str().unwrap_or("[binary or oversized message]")}));
        }
        if restricted {
            "System journal access is restricted. Request administrator access to read this operation’s service logs.".into()
        } else if note.is_empty() && entries.is_empty() {
            "No visible journal entries for these services during this operation.".into()
        } else {
            note
        }
    };
    Ok(
        json!({"operation":id,"started":op.started,"ended":ended,"units":units,"entries":entries,"limit":200,"restricted":restricted,"note":note}),
    )
}

pub fn show(id: i64, as_json: bool, admin: bool) -> Result<()> {
    let report = read(&activity::Journal::open()?, id, admin, false)?;
    if as_json {
        return crate::print_json(&report);
    }
    for row in report["entries"].as_array().unwrap() {
        println!(
            "{}  {}  {}",
            row["time_us"].as_str().unwrap_or(""),
            console::terminal::field(row["unit"].as_str().unwrap_or("systemd")),
            console::terminal::field(row["message"].as_str().unwrap_or(""))
        );
    }
    println!(
        "{}",
        console::terminal::document(report["note"].as_str().unwrap_or(""))
    );
    Ok(())
}
