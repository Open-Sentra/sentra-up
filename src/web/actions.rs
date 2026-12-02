use crate::{catalog, Cli};
use anyhow::{bail, ensure, Result};
use clap::Parser;
use serde::Deserialize;
use std::path::Path;

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Form {
    pub operation: String,
    #[serde(alias = "motor")]
    engine: String,
    package: String,
    source: String,
    version: String,
    root: String,
    prefix: String,
    config: String,
    output: String,
    key: String,
    uid: String,
    arguments: Vec<String>,
    service: bool,
    upgrade: bool,
    admin: bool,
    set: String,
    kit: String,
    sha256: String,
    packages: Vec<String>,
}

impl Form {
    pub fn command(&self) -> Result<(Vec<String>, crate::Cmd)> {
        let mut args = vec![self.operation.clone()];
        let engine = if self.engine.is_empty() {
            "all"
        } else {
            &self.engine
        };
        let op = self.operation.as_str();
        match op {
            "get" | "plan" | "inspect" | "build" | "status" | "start" | "stop" | "enable"
            | "disable" => {
                catalog::selection(engine)?;
                args.push(engine.to_owned());
            }
            "pack" | "export-v2" | "install" | "install-policy" | "run" | "verify"
            | "manager-config" => {
                ensure!(
                    !self.package.is_empty() && !self.package.starts_with('-'),
                    "Select a package directory."
                );
                args.push(self.package.clone());
            }
            "doctor" => {
                args.push("--json".into());
                if self.admin {
                    args.push("--admin".into());
                }
            }
            "configure" | "configure-plan" | "configure-set" => {
                args = vec![
                    "configure".into(),
                    if op == "configure-plan" {
                        "plan"
                    } else {
                        "start"
                    }
                    .into(),
                ];
                if op == "configure-plan" {
                    args.push("--json".into());
                }
                if op == "configure-set" {
                    args.push(format!("--set={}", self.set));
                }
                for p in &self.packages {
                    args.push(format!("--package={p}"));
                }
            }
            "release-set" => args.push(format!("--output={}", self.output)),
            "offline-create" => {
                args = vec![
                    "offline".into(),
                    "create".into(),
                    format!("--set={}", self.set),
                    format!("--output={}", self.output),
                ];
            }
            "offline-install" => {
                ensure!(
                    Path::new(&self.kit).is_absolute(),
                    "Select an absolute kit path"
                );
                args = vec![
                    "offline".into(),
                    "install".into(),
                    self.kit.clone(),
                    format!("--sha256={}", self.sha256),
                ];
            }
            "remove-package" => {
                ensure!(
                    !self.package.is_empty()
                        && !self.package.starts_with('-')
                        && !self.package.contains('/'),
                    "Select a prepared release ID."
                );
                args.push(self.package.clone());
            }
            "setup" => (),
            _ => bail!("Unknown operation."),
        }
        if op == "get" {
            ensure!(
                matches!(self.source.as_str(), "release" | "source"),
                "Select a package source."
            );
            args.push(format!("--from={}", self.source));
        }
        if op == "build" {
            catalog::valid_version(&self.version)?;
            args.push(format!("--version={}", self.version));
            if self.service {
                args.push("--service".into());
            }
        }
        if matches!(op, "setup" | "install" | "install-policy" | "get") && !self.root.is_empty() {
            ensure!(
                Path::new(&self.root).is_absolute(),
                "The installation target must be an absolute path."
            );
            args.push(format!("--root={}", self.root));
        }
        if op == "install" {
            if !self.prefix.is_empty() {
                ensure!(
                    self.root.is_empty() && self.config.is_empty(),
                    "Select only the destination directory when copying a package."
                );
                args.push(format!("--prefix={}", self.prefix));
            }
            if !self.config.is_empty() {
                args.push(format!("--config={}", self.config));
            }
        }
        if op == "setup" && self.upgrade {
            args.push("--upgrade".into());
        }
        if matches!(op, "pack" | "export-v2") && !self.output.is_empty() {
            args.push(format!("--output={}", self.output));
        }
        if op == "export-v2" {
            ensure!(!self.key.is_empty(), "Enter the signing key ID.");
            args.push(format!("--key-id={}", self.key));
        }
        if op == "manager-config" {
            args.push(format!("--uid={}", self.uid.parse::<u32>()?));
        }
        if op == "run" && !self.arguments.is_empty() {
            args.push("--".into());
            args.extend(self.arguments.iter().cloned());
        }
        let parsed = Cli::try_parse_from(
            std::iter::once("sentra-up").chain(args.iter().map(String::as_str)),
        )?;
        Ok((args, parsed.cmd.unwrap()))
    }
}
