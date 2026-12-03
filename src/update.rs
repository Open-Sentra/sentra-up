//! Updates for the controller itself. Engine releases have a separate format.
use crate::{checked, package};
use anyhow::{ensure, Context, Result};
use clap::ValueEnum;
use semver::Version;
use serde::{Deserialize, Serialize};
use std::{
    env,
    fs::{self, File},
    io::{self, Read, Write},
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use tempfile::NamedTempFile;

const API: &str = "https://api.github.com/repos/Open-Sentra/sentra-up/releases/latest";
const DOWNLOAD: &str = "https://github.com/Open-Sentra/sentra-up/releases/download";
const INSTALLED: &str = "/usr/local/bin/sentra-up";
const MAX_BINARY: u64 = 128 << 20;
pub const CURRENT: &str = env!("SENTRAUP_VERSION");
pub const BINARY_UPDATES_SUPPORTED: bool = cfg!(target_os = "linux");

#[derive(Clone, Copy, Serialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Check,
    Apply,
}

#[derive(Deserialize)]
struct Metadata {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}
#[derive(Deserialize)]
struct Asset {
    name: String,
    size: u64,
    digest: Option<String>,
}
pub struct Release {
    pub version: Version,
    asset: Asset,
}

fn fetch(url: &str, limit: u64, seconds: &str, writer: &mut impl Write) -> Result<()> {
    let mut curl = if unsafe { libc::geteuid() } == 0 {
        let mut cmd = Command::new("/usr/bin/curl");
        cmd.env_clear();
        cmd
    } else {
        Command::new("curl")
    };
    let mut child = curl
        .args([
            "-q",
            "--fail",
            "--silent",
            "--location",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--connect-timeout",
            "3",
            "--max-time",
            seconds,
            "--user-agent",
            "sentra-up",
            "--max-filesize",
            &limit.to_string(),
            url,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("GitHub release checks require curl")?;
    let bytes = io::copy(&mut child.stdout.take().unwrap().take(limit + 1), writer);
    if !matches!(bytes, Ok(n) if n <= limit) {
        let _ = child.kill();
    }
    let status = child.wait()?;
    ensure!(
        bytes? <= limit,
        "GitHub release response exceeds the size limit"
    );
    ensure!(
        status.success(),
        "Could not retrieve the official GitHub release ({status})"
    );
    Ok(())
}

fn candidate(meta: Metadata, current: &Version, os: &str, arch: &str) -> Result<Option<Release>> {
    if meta.draft || meta.prerelease {
        return Ok(None);
    }
    let v = Version::parse(
        meta.tag_name
            .strip_prefix('v')
            .context("Expected a v-prefixed release tag")?,
    )?;
    ensure!(
        v.pre.is_empty() && v.build.is_empty(),
        "Expected a stable release tag"
    );
    if v <= *current {
        return Ok(None);
    }
    let name = format!("sentra-up-{os}-{arch}");
    let asset = meta
        .assets
        .into_iter()
        .find(|a| a.name == name)
        .with_context(|| format!("Release v{v} is missing {name}"))?;
    ensure!(
        (1..=MAX_BINARY).contains(&asset.size),
        "Invalid controller release size"
    );
    let hash = asset
        .digest
        .as_deref()
        .and_then(|d| d.strip_prefix("sha256:"))
        .unwrap_or("");
    ensure!(
        hash.len() == 64
            && hash
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
        "GitHub did not supply a valid SHA-256 digest"
    );
    Ok(Some(Release { version: v, asset }))
}

pub fn check() -> Result<Option<Release>> {
    let mut body = Vec::new();
    fetch(API, 2 << 20, "4", &mut body)?;
    candidate(
        serde_json::from_slice(&body)?,
        &Version::parse(CURRENT)?,
        env::consts::OS,
        env::consts::ARCH,
    )
}

pub fn display(release: Option<&Release>) -> String {
    match release {
        Some(r) => format!("v{CURRENT} · Update available: v{}", r.version),
        None => format!("v{CURRENT}"),
    }
}

fn manual_upgrade(release: &Release) -> String {
    let asset = &release.asset.name;
    let version = &release.version;
    format!(
        "Download: {DOWNLOAD}/v{version}/{asset}\nVerify against: {DOWNLOAD}/v{version}/SHA256SUMS\nFor a system installation, run: chmod +x ./{asset} && sudo ./{asset} setup --upgrade"
    )
}

pub fn report(release: Option<&Release>) {
    match release {
        Some(r) if !BINARY_UPDATES_SUPPORTED => {
            println!("{}\n{}", display(Some(r)), manual_upgrade(r));
        }
        Some(r) => println!(
            "{}\nRun update apply to install v{}.",
            display(Some(r)),
            r.version
        ),
        None => println!("Sentra Up v{CURRENT} is up to date."),
    }
}

fn verify(path: &Path, asset: &Asset) -> Result<()> {
    ensure!(
        fs::metadata(path)?.len() == asset.size,
        "Controller download size mismatch"
    );
    let hash = format!("sha256:{}", package::hash(path)?);
    ensure!(
        asset.digest.as_deref() == Some(&hash),
        "Controller download SHA-256 mismatch"
    );
    ensure!(
        package::architecture(path)? == env::consts::ARCH,
        "Controller architecture mismatch"
    );
    Ok(())
}

pub fn install(release: &Release) -> Result<PathBuf> {
    ensure!(BINARY_UPDATES_SUPPORTED, "{}", manual_upgrade(release));
    let exe = env::current_exe()?;
    let installed = exe == Path::new(INSTALLED);
    if installed || unsafe { libc::geteuid() } == 0 {
        for path in exe.ancestors() {
            crate::host::trusted(Path::new("/"), path)?;
        }
    }
    if installed && unsafe { libc::geteuid() } != 0 {
        // The trusted installed CLI re-fetches and verifies the exact version as root.
        checked(Command::new("/usr/bin/sudo").args([
            "--",
            INSTALLED,
            "update",
            "apply",
            "--expected-version",
            &release.version.to_string(),
        ]))?;
        return Ok(exe);
    }
    let running = File::open("/proc/self/exe")?;
    running.lock()?;
    let original = running.metadata()?;
    let dest = fs::symlink_metadata(&exe)?;
    ensure!(
        dest.is_file() && dest.ino() == original.ino() && dest.dev() == original.dev(),
        "The running executable has been replaced. Restart Sentra Up and check again."
    );
    ensure!(
        dest.uid() == unsafe { libc::geteuid() } && dest.mode() & 0o7000 == 0,
        "The executable must be updated by its owner"
    );
    let parent = exe.parent().context("Missing executable directory")?;
    let mut file = NamedTempFile::new_in(parent)
        .context("Cannot stage an update beside the current executable")?;
    let url = format!("{DOWNLOAD}/v{}/{}", release.version, release.asset.name);
    fetch(&url, release.asset.size, "120", file.as_file_mut())?;
    file.as_file().sync_all()?;
    verify(file.path(), &release.asset)?;
    file.as_file()
        .set_permissions(fs::Permissions::from_mode(dest.mode() & 0o777))?;
    let staged = file.into_temp_path();
    let staged_path: &Path = staged.as_ref();
    let reported = Command::new(staged_path)
        .env_clear()
        .arg("--version")
        .output()?;
    ensure!(
        reported.status.success()
            && String::from_utf8_lossy(&reported.stdout).trim()
                == format!("sentra-up {}", release.version),
        "Downloaded executable does not report the advertised version"
    );
    if installed {
        checked(
            Command::new(staged_path)
                .env_clear()
                .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
                .args(["setup", "--upgrade"]),
        )?;
    } else {
        staged.persist(&exe)?;
        File::open(parent)?.sync_all()?;
    }
    println!("Installed Sentra Up v{}.", release.version);
    Ok(exe)
}

pub fn run(action: Action, expected: Option<&str>) -> Result<Option<PathBuf>> {
    let release = check()?;
    if let Some(expected) = expected {
        ensure!(
            release
                .as_ref()
                .is_some_and(|r| r.version.to_string() == expected),
            "The available release changed. Check for updates again."
        );
    }
    match (action, release.as_ref()) {
        (Action::Apply, Some(r)) => Ok(Some(install(r)?)),
        _ => {
            report(release.as_ref());
            Ok(None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macos_update_checks_select_the_matching_release_asset() -> Result<()> {
        let current = Version::parse("1.0.0")?;
        for arch in ["aarch64", "x86_64"] {
            let name = format!("sentra-up-macos-{arch}");
            let metadata = |tag: &str| Metadata {
                tag_name: tag.into(),
                draft: false,
                prerelease: false,
                assets: vec![Asset {
                    name: name.clone(),
                    size: 100,
                    digest: Some(format!("sha256:{}", "0".repeat(64))),
                }],
            };
            assert!(candidate(metadata("v1.0.0"), &current, "macos", arch)?.is_none());
            let release = candidate(metadata("v1.0.1"), &current, "macos", arch)?.unwrap();
            assert_eq!(release.asset.name, name);
            assert!(manual_upgrade(&release).contains(&format!("sudo ./{name} setup --upgrade")));
        }
        Ok(())
    }
}
