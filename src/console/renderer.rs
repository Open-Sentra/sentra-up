use super::{
    banner,
    registry::{Registry, GROUPS},
    terminal::{clean, clip, Role, Terminal},
};
use crate::{
    catalog::{self, SourceState},
    github::ORG_URL,
};
use std::path::Path;
use unicode_width::UnicodeWidthStr;

const LINKS: [(&str, &str); 4] = [
    ("GitHub", ORG_URL),
    (
        "Documentation",
        "https://github.com/Open-Sentra/sentra-up/blob/main/docs/ARCHITECTURE.md",
    ),
    (
        "Releases",
        "https://github.com/Open-Sentra/sentra-up/releases",
    ),
    (
        "License",
        "https://github.com/Open-Sentra/sentra-up/blob/main/LICENSE",
    ),
];

fn link(index: usize, enabled: bool) -> String {
    let (label, url) = LINKS[index];
    if enabled {
        format!("\x1b]8;;{url}\x1b\\{label}\x1b]8;;\x1b\\")
    } else {
        format!("{label} ({url})")
    }
}
pub fn links(t: Terminal, full: bool) {
    if t.links && !full {
        println!(
            "{}",
            t.color.paint(
                Role::Accent,
                &(0..LINKS.len())
                    .map(|i| link(i, true))
                    .collect::<Vec<_>>()
                    .join("    ")
            )
        );
    } else {
        for (i, (name, url)) in LINKS.iter().enumerate() {
            if full || link(i, false).width() <= t.width {
                println!("{}", link(i, false));
            } else {
                println!("{name}\n{url}");
            } // Terminals soft-wrap the intact, copyable URL.
        }
    }
}
pub(crate) fn section(t: Terminal, title: &str) {
    let mut line = clip(title, t.width);
    if t.width >= 40 {
        let n = t.width.saturating_sub(line.width() + 2).min(96);
        line.push_str("  ");
        let rule = if t.unicode { "─" } else { "-" };
        println!(
            "{}{}",
            t.color.paint(Role::Brand, &line),
            t.color.paint(Role::Border, &rule.repeat(n))
        );
    } else {
        println!("{}", line);
    }
}
pub fn opening(t: Terminal, root: &Path, available: Option<&crate::update::Release>) {
    let version = crate::update::display(available);
    let title = "OpenSentra / Engine management console";
    println!("{}", t.color.paint(Role::Brand, &banner::next(t.width)));
    if t.width >= 70 && title.width() + version.width() < t.width {
        let gap = t
            .width
            .min(100)
            .saturating_sub(title.width() + version.width())
            .max(1);
        println!("{title}{}{version}", " ".repeat(gap));
    } else if let Some(r) = available.filter(|_| version.width() + 11 > t.width) {
        println!("OpenSentra  v{}", crate::update::CURRENT);
        println!("Update available: v{}", r.version);
    } else {
        println!("OpenSentra  {version}");
    }
    links(t, false);
    println!();
    workspace(t, root, false);
    println!();
    section(t, "GET ENGINES");
    let choices = ["[1] Download a GitHub release", "[2] Build from source"];
    if !cfg!(target_os = "linux") {
        println!("{}", choices[0]);
    } else if t.width >= 70 {
        println!("{}     {}", choices[0], choices[1]);
    } else {
        for item in choices {
            println!("{item}");
        }
    }
    println!("Enter: console    menu: select");
    if t.width >= 70 {
        println!(
            "{}",
            t.color.paint(
                Role::Secondary,
                "Up/Down: history    Ctrl+R: search    Tab: complete    help: commands"
            )
        );
    }
    println!();
}
pub fn workspace(t: Terminal, root: &Path, full: bool) {
    section(t, "WORKSPACE");
    let rows: Vec<_> = catalog::ENGINES
        .iter()
        .map(|e| (e.project, catalog::source_entry(root, e).1))
        .collect();
    let available = rows
        .iter()
        .filter(|r| matches!(r.1, SourceState::Available))
        .count();
    let path = clean(&root.display().to_string()).into_owned();
    let summary = format!("Local sources    {available} / {}", rows.len());
    let location = format!("Source directory   {path}");
    if full {
        println!("{location}");
        println!("{summary}");
    } else if t.width >= 100 {
        let col = t.width.min(120) - summary.width() - 3;
        let left = clip(&location, col);
        println!("{left}{}{summary}", " ".repeat(col - left.width() + 3));
    } else {
        println!("{}", clip(&location, t.width));
        println!("{summary}");
    }
    println!();
    if t.width >= 70 {
        println!("{:<26} SOURCE STATUS", "ENGINE");
    }
    for (project, state) in rows {
        let (label, role) = match state {
            SourceState::Available => ("AVAILABLE", Role::Good),
            SourceState::Missing => ("MISSING", Role::Warn),
            SourceState::Unknown => ("UNKNOWN", Role::Secondary),
        };
        let sep = if t.width >= 70 {
            " ".repeat(26usize.saturating_sub(project.width()))
        } else {
            "  ".to_owned()
        };
        println!("{project}{sep}{}", t.color.paint(role, label));
    }
}
pub fn help(t: Terminal, reg: &Registry) {
    section(t, "COMMAND GUIDE");
    for group in GROUPS {
        let mut entries = reg.entries.iter().filter(|e| e.group == group).peekable();
        if entries.peek().is_none() {
            continue;
        }
        println!();
        section(t, group);
        for e in entries {
            let name = if e.aliases.is_empty() {
                e.name.clone()
            } else {
                format!("{} ({})", e.name, e.aliases.join(", "))
            };
            if t.width >= 70 {
                let padding = " ".repeat(19usize.saturating_sub(name.width()));
                println!(
                    "  {}{padding}{}",
                    t.color.paint(Role::Accent, &name),
                    clip(&e.about, t.width.saturating_sub(21))
                );
            } else {
                println!("  {}", t.color.paint(Role::Accent, &name));
                println!("    {}", clip(&e.about, t.width.saturating_sub(4)));
            }
        }
    }
    println!("\nhelp <command>   Detailed help");
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fixed_https_only_and_balanced() {
        for i in 0..4 {
            let s = link(i, true);
            assert!(s.starts_with("\x1b]8;;https://github.com/Open-Sentra"));
            assert!(s.ends_with("\x1b]8;;\x1b\\"));
            assert!(!link(i, false).contains('\x1b'));
        }
    }
}
