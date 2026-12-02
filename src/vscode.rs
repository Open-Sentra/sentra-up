//! The extension uses the controller on the workspace host, including Remote SSH.
use crate::checked;
use anyhow::{ensure, Context, Result};
use std::{env, fs, path::PathBuf, process::Command};

pub(crate) const VSIX: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/sentra-up.vsix"));
pub(crate) const PATH: &str = concat!(
    "/usr/local/share/sentra-up/vscode/sentra-up-vscode-",
    env!("SENTRAUP_VERSION"),
    ".vsix"
);

#[derive(clap::ValueEnum, Clone, Copy, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    /// Report the extension protocol, controller version and bundled package path
    Info,
    /// Install the bundled VSIX into the calling user's VS Code profile
    Install,
}

pub fn run(action: Action) -> Result<()> {
    match action {
        Action::Info => crate::print_json(&serde_json::json!({
            "protocol": 1, "version": env!("SENTRAUP_VERSION"), "vsix": PATH
        })),
        Action::Install => {
            ensure!(
                unsafe { libc::geteuid() } != 0,
                "Run vscode install as your VS Code user."
            );
            let package = PathBuf::from(PATH);
            let bytes = fs::read(&package).context(
                "Run sentra-up setup to stage the VSIX, or download it from GitHub Releases.",
            )?;
            ensure!(
                bytes == VSIX,
                "Installed VSIX differs from the controller bundle. Run setup --upgrade."
            );
            checked(Command::new("code").arg("--install-extension").arg(package).arg("--force"))
                .context("Open an integrated terminal on the target VS Code host, or use Extensions: Install from VSIX.")
        }
    }
}

pub fn client() -> bool {
    env::var_os("SENTRAUP_CLIENT").as_deref() == Some(std::ffi::OsStr::new("vscode"))
}
