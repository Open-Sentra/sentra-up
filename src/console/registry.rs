use crate::{monitor, Cli};
use clap::{Command, CommandFactory};

pub(super) struct Entry {
    pub name: String,
    pub about: String,
    pub group: &'static str,
    pub aliases: Vec<String>,
}
pub(super) struct Registry {
    pub parser: Command,
    pub entries: Vec<Entry>,
}
const LOCAL: &[(&str, &str, &[&str])] = &[
    ("help", "List commands or show options for a command", &[]),
    (
        "menu",
        "Choose how to acquire engines using the keyboard",
        &[],
    ),
    ("links", "Show the full project URLs", &[]),
    (
        "open web",
        "Open the local panel or show its current address",
        &[],
    ),
    ("close web", "Close the local web panel", &[]),
    (
        "clear",
        "Clear the screen and command history and return to the welcome screen",
        &[],
    ),
    (
        "workspace",
        "Show the full source path and engine inventory",
        &[],
    ),
    ("version", "Show the Sentra Up version", &[]),
    ("exit", "Exit the console", &["quit"]),
];
pub const GROUPS: [&str; 6] = [
    "Acquisition and builds",
    "Package management",
    "Service management",
    "Monitoring and history",
    "Console",
    "Other",
];
impl Registry {
    pub fn new() -> Self {
        let mut parser = Cli::command();
        parser.build();
        let mut entries = vec![];
        for cmd in parser.get_subcommands().filter(|c| !c.is_hide_set()) {
            let name = cmd.get_name();
            let group = match name {
                "console" | "serve" | "help" => continue,
                "get" | "prepare" | "build" | "plan" | "inspect" => GROUPS[0],
                "install" | "install-policy" | "manager-config" | "pack" | "export-v2"
                | "verify" | "remove-package" | "release-set" | "offline" => GROUPS[1],
                "setup" | "configure" | "start" | "stop" | "enable" | "disable" | "status"
                | "run" => GROUPS[2],
                "overview" | "doctor" | "logs" | "services" | "packages" | "operations"
                | "activity" => GROUPS[3],
                "update" | "github" | "license" | "browse" | "explain" => GROUPS[4],
                _ => GROUPS[5],
            };
            let about = monitor::GUIDES
                .iter()
                .find(|g| g.id == name)
                .map(|g| g.title.to_string())
                .unwrap_or_else(|| cmd.get_about().map(ToString::to_string).unwrap_or_default());
            entries.push(Entry {
                name: name.into(),
                about,
                group,
                aliases: cmd.get_visible_aliases().map(str::to_owned).collect(),
            });
        }
        for &(name, about, aliases) in LOCAL {
            entries.push(Entry {
                name: name.into(),
                about: about.into(),
                group: GROUPS[4],
                aliases: aliases.iter().map(|a| a.to_string()).collect(),
            });
        }
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        Self { parser, entries }
    }
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().flat_map(|e| {
            std::iter::once(e.name.as_str()).chain(e.aliases.iter().map(String::as_str))
        })
    }
    pub fn local_help(&self, args: &[String]) -> Option<String> {
        let topic = args.join(" ");
        if matches!(topic.as_str(), "web" | "open" | "close") {
            return Some("open web    Open the local panel or show its address. It stays open after the console exits.\nclose web   Close the panel.".into());
        }
        self.entries
            .iter()
            .find(|e| {
                (e.name == topic || e.aliases.contains(&topic))
                    && LOCAL.iter().any(|(n, _, _)| *n == e.name)
            })
            .map(|e| format!("{}    {}", e.name, e.about))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parser_and_console_share_visible_commands() {
        let r = Registry::new();
        let names: std::collections::BTreeSet<_> = r.names().collect();
        for cmd in r.parser.get_subcommands() {
            let name = cmd.get_name();
            let visible = !cmd.is_hide_set() && !matches!(name, "console" | "serve");
            assert_eq!(names.contains(name), visible, "{name}");
        }
        assert_eq!(names.len(), r.names().count());
        for name in [
            "open web",
            "close web",
            "workspace",
            "menu",
            "links",
            "quit",
            "exit",
        ] {
            assert!(names.contains(name));
        }
    }
}
