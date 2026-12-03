//! Terminal view of the plan reviewed before a shared-host installation.
use super::{host, Preview};
use crate::console::{
    section,
    terminal::{clean, Role, Terminal},
};

fn field(label: &str, value: &str) {
    println!("  {label:<14} {}", clean(value));
}

pub(super) fn plan(term: Terminal, p: &Preview) {
    section(term, "CONFIGURATION PLAN");
    field(
        "Host",
        &p.address
            .map(|a| a.to_string())
            .unwrap_or_else(|| "unknown".into()),
    );
    field("Capture", &p.settings.interface);
    field("Operator UID", &p.settings.uid.to_string());
    field("Tenant", &p.settings.tenant);

    println!();
    section(term, "ENGINE CHANGES");
    for engine in &p.engines {
        let config = match engine.configured {
            Some(true) => "configured",
            Some(false) => "needs configuration",
            None => "configuration requires administrator access to check",
        };
        let role = if engine.release.is_none() {
            Role::Error
        } else if engine
            .installed
            .as_ref()
            .is_some_and(|i| Some(&i.release) == engine.release.as_ref())
        {
            Role::Good
        } else {
            Role::Warn
        };
        println!(
            "{}  {}",
            term.color.paint(Role::Brand, &clean(&engine.id)),
            term.color.paint(role, engine.change)
        );
        if let Some(previous) = &engine.installed {
            field(
                "Installed",
                &format!(
                    "{}  {}",
                    previous.version.as_deref().unwrap_or("version unknown"),
                    previous.release
                ),
            );
        } else {
            field("Installed", "no recorded release");
        }
        if let Some(id) = &engine.release {
            field(
                "Selected",
                &format!(
                    "{}  {id}",
                    engine.version.as_deref().unwrap_or("version unknown")
                ),
            );
        } else {
            field("Selected", "no verified package selected");
        }
        field("Service", &format!("{} / {config}", engine.service));
    }
    for (title, lines, role) in [
        ("BLOCKERS", &p.blockers, Role::Error),
        ("INPUT REQUIRED", &p.required_inputs, Role::Warn),
    ] {
        if !lines.is_empty() {
            println!();
            section(term, title);
            for line in lines {
                println!("  {} {}", term.color.paint(role, ">"), clean(line));
            }
        }
    }
    println!();
    section(term, "HOST SETTINGS");
    field("Interfaces", &p.interfaces.join(", "));
    field(
        "TAP rules",
        p.tap_rule_directory
            .map(host::TapRules::dir)
            .unwrap_or("detect with administrator access"),
    );
    if p.tap_rule_directory == Some(host::TapRules::Packaged) {
        println!("  TAP will load verified package rules. Existing rules in /opt/sentra-tap/rules stay in place.");
    }
    field(
        "Manager",
        p.settings.origin.as_deref().unwrap_or("local Unix socket"),
    );
    field(
        "SOCB key",
        if p.settings.generate_socb_key {
            "local key"
        } else {
            p.settings
                .socb_public_key
                .as_ref()
                .and_then(|p| p.to_str())
                .unwrap_or("selection required")
        },
    );
    field("Host Redis", &p.distribution_redis);
    field("Docker Compose", &p.docker);
    for (source, id) in &p.settings.offline_images {
        field("Offline image", &format!("{source} -> {id}"));
    }
    println!();
    section(term, "PORTS");
    for (name, port) in &p.ports {
        field(name, &port.to_string());
    }
    println!();
    section(term, "PLANNED STEPS");
    for (i, step) in p.steps.iter().enumerate() {
        println!("  {}. {step}", i + 1);
    }
}

pub(super) fn phase(message: &str) {
    if let Some(term) = Terminal::interactive() {
        println!(
            "{}  {}",
            term.color.paint(Role::Accent, "[RUN ]"),
            clean(message)
        );
    } else {
        println!("{message}");
    }
}

pub(super) fn ready(label: &str) {
    if let Some(term) = Terminal::interactive() {
        println!(
            "{}  {}",
            term.color.paint(Role::Good, "[ OK ]"),
            clean(label)
        );
    } else {
        println!("{label}: ready");
    }
}
