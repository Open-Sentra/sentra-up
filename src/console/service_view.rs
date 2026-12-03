//! Human-readable views of service replies. Pipes keep the controller's wire format.
use super::terminal::{clean, Role, Terminal};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt::Write;

pub(crate) fn reply(action: &str, body: &str) -> Option<String> {
    let term = Terminal::detect();
    if !term.controls {
        return None;
    }
    if action == "status" {
        return status(term, body);
    }
    let mut out = format!(
        "{}   {}\n",
        term.color.paint(Role::Brand, "SERVICE ACTION"),
        action
    );
    for line in body.lines() {
        let (op, rest) = line.split_once(' ')?;
        let unit = rest.strip_suffix(" OK")?;
        if op != action {
            return None;
        }
        writeln!(
            out,
            "  {}  {}",
            term.color.paint(Role::Good, "OK"),
            clean(unit)
        )
        .unwrap();
    }
    Some(out)
}

fn table(term: Terminal) -> String {
    let mut out = format!("{}\n", term.color.paint(Role::Brand, "SERVICE STATUS"));
    if term.width >= 80 {
        writeln!(
            out,
            "{:<34} {:<9} {:<11} {:<12} STARTUP",
            "UNIT", "LOAD", "ACTIVE", "SUBSTATE"
        )
        .unwrap();
    }
    out
}

fn unit(
    out: &mut String,
    term: Terminal,
    name: &str,
    load: &str,
    active: &str,
    sub: &str,
    startup: &str,
) {
    let role = match (load, active) {
        (_, "failed") | ("error" | "bad-setting", _) => Role::Error,
        ("not-found" | "masked", _) | (_, "activating" | "deactivating") => Role::Warn,
        (_, "active") => Role::Good,
        _ => Role::Secondary,
    };
    let name = clean(name);
    let load = clean(load);
    let active = clean(active);
    let sub = clean(sub);
    let startup = clean(startup);
    if term.width >= 80 {
        let state = term.color.paint(role, &format!("{active:<11}"));
        writeln!(out, "  {name:<32} {load:<9} {state} {sub:<12} {startup}").unwrap();
    } else {
        writeln!(
            out,
            "  {name}\n    {} / {sub}\n    Load {load} | Startup {startup}",
            term.color.paint(role, &active)
        )
        .unwrap();
    }
}

// Existing daemons send one engine heading followed by systemctl property lists
// and optional Compose container lines. Keep their original order and details.
fn status(term: Terminal, body: &str) -> Option<String> {
    let mut out = table(term);
    let mut fields = BTreeMap::new();
    let mut group = false;
    for line in body.lines() {
        let key_value = line.split_once('=').filter(|(k, _)| {
            matches!(
                *k,
                "Id" | "LoadState" | "ActiveState" | "SubState" | "UnitFileState"
            )
        });
        if key_value.is_none() || key_value.is_some_and(|(key, _)| fields.contains_key(key)) {
            flush(&mut out, term, &mut fields)?;
        }
        if let Some((engine, managed)) = line.split_once(" managed=") {
            let label = match managed {
                "true" => "managed",
                "false" => "unmanaged",
                _ => return None,
            };
            writeln!(
                out,
                "{}  ({label})",
                term.color.paint(Role::Brand, &clean(engine))
            )
            .unwrap();
            group = true;
        } else if !group {
            return None;
        } else if let Some((key, value)) = key_value {
            fields.insert(key, value);
        } else if !line.is_empty() {
            writeln!(out, "  {}", clean(line)).unwrap();
        }
    }
    flush(&mut out, term, &mut fields)?;
    group.then_some(out)
}

fn flush(out: &mut String, term: Terminal, fields: &mut BTreeMap<&str, &str>) -> Option<()> {
    if !fields.is_empty() {
        unit(
            out,
            term,
            fields.get("Id")?,
            fields.get("LoadState")?,
            fields.get("ActiveState")?,
            fields.get("SubState").unwrap_or(&"-"),
            fields.get("UnitFileState").unwrap_or(&"-"),
        );
        fields.clear();
    }
    Some(())
}

pub(crate) fn inventory(report: &Value) -> Option<String> {
    let term = Terminal::detect();
    if !term.controls {
        return None;
    }
    let mut out = table(term);
    let mut previous = "";
    for entry in report["units"].as_array()? {
        let owner = entry["owner"].as_str().unwrap_or("host");
        if owner != previous {
            writeln!(out, "{}", term.color.paint(Role::Brand, &clean(owner))).unwrap();
            previous = owner;
        }
        let fields = &entry["properties"];
        let get = |key: &str| {
            fields[key]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or("-")
        };
        unit(
            &mut out,
            term,
            entry["unit"].as_str()?,
            get("LoadState"),
            get("ActiveState"),
            get("SubState"),
            get("UnitFileState"),
        );
    }
    if let Some(error) = report["error"].as_str().filter(|s| !s.is_empty()) {
        writeln!(
            out,
            "{} {}",
            term.color.paint(Role::Warn, "Systemd:"),
            clean(error)
        )
        .unwrap();
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::console::terminal::Color;

    #[test]
    fn status_lists_each_unit_and_preserves_container_details() {
        let body = "cartograph managed=true\nId=sentra-cartograph.target\nActiveState=active\nLoadState=loaded\nSubState=active\nUnitFileState=enabled\nId=sentra-cartograph-ingest.service\nActiveState=failed\nLoadState=loaded\nSubState=failed\nweb managed=false\nId=sentra-web.service\nActiveState=inactive\nLoadState=not-found\nSubState=dead\nweb-db Up 3 minutes\x1b[31m\n";
        for width in [32, 80, 120] {
            let term = Terminal {
                color: Color::Plain,
                controls: true,
                links: false,
                unicode: false,
                width,
            };
            let output = status(term, body).unwrap();
            for field in [
                "cartograph  (managed)",
                "sentra-cartograph.target",
                "sentra-cartograph-ingest.service",
                "enabled",
                "failed",
                "not-found",
                "web  (unmanaged)",
                "web-db Up 3 minutes",
            ] {
                assert!(output.contains(field));
            }
            assert!(!output.contains('\x1b'));
            assert_eq!(output.contains("SUBSTATE"), width >= 80);
            assert!(status(term, "unrecognized reply").is_none());
        }
    }
}
