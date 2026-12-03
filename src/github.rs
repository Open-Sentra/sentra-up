use crate::{
    archive,
    catalog::{self, Engine},
    console::{
        progress::{self, Transfer},
        terminal,
    },
    package,
};
use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{self, IsTerminal, Read, Write},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use tempfile::TempDir;

pub const ORG: &str = "Open-Sentra";
pub const ORG_URL: &str = "https://github.com/Open-Sentra";
#[derive(Debug)]
pub struct ReleaseUnavailable;
impl std::fmt::Display for ReleaseUnavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("No accessible release for this engine and architecture")
    }
}
impl std::error::Error for ReleaseUnavailable {}

pub struct Github {
    authenticated: bool,
    progress_to_stderr: bool,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    assets: Vec<Asset>,
}
#[derive(Deserialize)]
struct Asset {
    id: u64,
    name: String,
    size: u64,
    digest: Option<String>,
}

fn hex(s: &str, length: usize) -> bool {
    s.len() == length
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}
impl Github {
    pub fn connect(progress_to_stderr: bool) -> Self {
        let authenticated = Command::new("gh")
            .args(["auth", "token", "--hostname", "github.com"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        Self {
            authenticated,
            progress_to_stderr,
        }
    }
    fn progress(&self, message: std::fmt::Arguments<'_>) {
        if self.progress_to_stderr {
            eprintln!("{message}");
        } else {
            println!("{message}");
        }
    }
    fn request(
        &self,
        endpoint: &str,
        accept: &str,
        out: &mut impl Write,
        limit: u64,
    ) -> Result<()> {
        let mut command = if self.authenticated {
            let mut c = Command::new("gh");
            c.args([
                "api",
                "--hostname",
                "github.com",
                "--method",
                "GET",
                "-H",
                &format!("Accept: {accept}"),
                endpoint,
            ]);
            c
        } else {
            let mut c = Command::new("curl");
            c.args([
                "-q",
                "--fail",
                "--silent",
                "--show-error",
                "--location",
                "--proto",
                "=https",
                "--proto-redir",
                "=https",
                "--connect-timeout",
                "15",
                "--speed-limit",
                "1",
                "--speed-time",
                "60",
                "-H",
                &format!("Accept: {accept}"),
                &format!("https://api.github.com/{endpoint}"),
            ]);
            c
        };
        if io::stderr().is_terminal() || progress::in_console() {
            command.stderr(Stdio::piped());
        }
        let mut child = command
            .stdout(Stdio::piped())
            .spawn()
            .context("GitHub access requires gh or curl")?;
        let log = child
            .stderr
            .take()
            .map(|err| std::thread::spawn(move || terminal::tool_log(err, io::stderr())));
        let bytes = io::copy(&mut child.stdout.take().unwrap().take(limit + 1), out);
        if !matches!(bytes, Ok(n) if n <= limit) {
            let _ = child.kill();
        }
        let status = child.wait()?;
        if let Some(log) = log {
            log.join()
                .map_err(|_| anyhow::anyhow!("Could not read GitHub output"))??;
        }
        ensure!(bytes? <= limit, "GitHub response exceeds size limit");
        ensure!(status.success(), "GitHub request failed ({endpoint})");
        Ok(())
    }
    fn json<T: serde::de::DeserializeOwned>(&self, endpoint: &str) -> Result<T> {
        let mut buffer = Vec::new();
        self.request(
            endpoint,
            "application/vnd.github+json",
            &mut buffer,
            8 << 20,
        )?;
        Ok(serde_json::from_slice(&buffer)?)
    }
    pub fn clone_missing(
        &self,
        root: &Path,
        engine: &Engine,
        output: terminal::BuildOutput<'_>,
    ) -> Result<()> {
        let (dest, state) = catalog::source_entry(root, engine);
        if dest.try_exists()? {
            ensure!(
                state == catalog::SourceState::Available,
                "Directory exists but contains no Git repository: {}",
                dest.display()
            );
            output.note(
                format_args!(
                    "Using existing repository: {}",
                    terminal::field(dest.display())
                ),
                self.progress_to_stderr,
            )?;
            return Ok(());
        }
        let scratch = TempDir::new_in(root)?;
        let checkout = scratch.path().join("checkout");
        let remote = format!("{ORG}/{}", engine.project);
        output.note(
            format_args!("{remote} → {}", terminal::field(dest.display())),
            self.progress_to_stderr,
        )?;
        if self.authenticated {
            output.run(
                Command::new("gh")
                    .args(["repo", "clone", &format!("github.com/{remote}")])
                    .arg(&checkout)
                    .stdout(Stdio::from(io::stderr())),
                true,
            )?;
        } else {
            output.run(
                Command::new("git")
                    .args(["clone", "--", &format!("https://github.com/{remote}.git")])
                    .arg(&checkout)
                    .stdout(Stdio::from(io::stderr())),
                true,
            )?;
        }
        rustix::fs::renameat_with(
            rustix::fs::CWD,
            &checkout,
            rustix::fs::CWD,
            &dest,
            rustix::fs::RenameFlags::NOREPLACE,
        )?;
        Ok(())
    }
    pub fn download(&self, engine: &Engine, out: &Path) -> Result<PathBuf> {
        let repo = format!("repos/{ORG}/{}", engine.project);
        let release: Release = progress::stage("GitHub release metadata", || {
            self.json(&format!("{repo}/releases/latest"))
        })
        .with_context(|| {
            format!(
                "Could not fetch an accessible release for {}",
                engine.project
            )
        })
        .context(ReleaseUnavailable)?;
        let arch = std::env::consts::ARCH;
        let name = archive::asset_name(engine, arch);
        let asset = release
            .assets
            .iter()
            .find(|a| a.name == name)
            .or_else(|| {
                release
                    .assets
                    .iter()
                    .find(|a| !engine.docker() && a.name == engine.binary)
            })
            .with_context(|| {
                if engine.docker() {
                    return format!(
                        "{} {} requires Docker archive {name}",
                        engine.project, release.tag_name
                    );
                }
                format!(
                    "{} {} contains neither {name} nor {}",
                    engine.project, release.tag_name, engine.binary
                )
            })
            .context(ReleaseUnavailable)?;
        let digest = asset
            .digest
            .as_deref()
            .and_then(|d| d.strip_prefix("sha256:"))
            .filter(|d| hex(d, 64))
            .context("Missing SHA-256 digest for the GitHub asset")?;
        ensure!(
            (1..=archive::MAX_BYTES).contains(&asset.size),
            "invalid release asset size"
        );
        let releases = out.join("releases");
        fs::create_dir_all(&releases)?;
        let scratch = TempDir::new_in(&releases)?;
        let file = scratch.path().join("asset");
        self.progress(format_args!(
            "{} {} · {}",
            engine.project,
            terminal::field(&release.tag_name),
            terminal::field(&asset.name)
        ));
        let mut target = File::create_new(&file)?;
        let mut transfer = Transfer::new(&mut target, Some(asset.size));
        self.request(
            &format!("{repo}/releases/assets/{}", asset.id),
            "application/octet-stream",
            &mut transfer,
            asset.size,
        )?;
        transfer.finish();
        progress::stage("Downloaded file size and SHA-256 digest", || {
            ensure!(
                target.metadata()?.len() == asset.size && package::hash(&file)? == digest,
                "GitHub release size or SHA-256 mismatch"
            );
            Ok(())
        })?;
        drop(target);
        let pkg = if asset.name == name {
            archive::extract(File::open(file)?, scratch.path(), engine)?
        } else {
            self.import_binary(
                engine,
                &repo,
                &release.tag_name,
                asset,
                &file,
                scratch.path(),
            )?
        };
        archive::publish(&pkg, &releases)
    }
    fn import_binary(
        &self,
        e: &Engine,
        repo: &str,
        tag: &str,
        asset: &Asset,
        file: &Path,
        scratch: &Path,
    ) -> Result<PathBuf> {
        let version = tag.strip_prefix('v').unwrap_or(tag);
        catalog::valid_version(version).context("A single-binary release requires a semver tag")?;
        ensure!(
            package::architecture(file)? == std::env::consts::ARCH,
            "binary architecture mismatch"
        );
        #[derive(Deserialize)]
        struct Commit {
            sha: String,
        }
        // Resolve the exact tag, even if a branch has the same name.
        let commit: Commit = self.json(&format!("{repo}/commits/tags%2F{tag}"))?;
        ensure!(hex(&commit.sha, 40), "invalid GitHub commit");
        let dir = scratch.join("import");
        let binary = package::binary_path(e);
        let dest = dir.join(&binary);
        fs::create_dir_all(dest.parent().unwrap())?;
        fs::rename(file, &dest)?;
        fs::set_permissions(&dest, fs::Permissions::from_mode(0o755))?;
        let binary_sha256 = package::hash(&dest)?;
        let mut artifacts = BTreeMap::from([(binary, binary_sha256.clone())]);
        for rel in catalog::package_assets(e)
            .map(|a| a.src)
            .chain(package::supplemental(e).iter().copied())
        {
            let path = format!("{}/{rel}", e.project);
            let dest = dir.join(&path);
            fs::create_dir_all(dest.parent().unwrap())?;
            let mut destination = File::create_new(&dest)?;
            let mut transfer = Transfer::new(&mut destination, None);
            let result = self.request(
                &format!("{repo}/contents/{}?ref={}", rel, commit.sha),
                "application/vnd.github.raw+json",
                &mut transfer,
                64 << 20,
            );
            if let Err(err) = result {
                if !package::supplemental(e).contains(&rel) {
                    return Err(err);
                }
                // Older tags may lack the shared-host support files. Keep the
                // base package usable and never record an incomplete download.
                fs::remove_file(&dest)?;
                eprintln!("Optional shared-host input unavailable: {rel}");
                continue;
            }
            transfer.finish();
            artifacts.insert(path, package::hash(&dest)?);
        }
        let record = Import {
            schema_version: 1,
            kind: "sentra-up-github-release".into(),
            repository: format!("{ORG}/{}", e.project),
            component: e.id.into(),
            version: version.into(),
            tag: tag.into(),
            commit: commit.sha,
            asset_id: asset.id,
            binary_sha256,
            artifacts,
        };
        let raw = serde_json::to_vec(&record)?;
        let id = import_id(e, &raw);
        fs::write(dir.join("release-record.json"), raw)?;
        let renamed = scratch.join(id);
        fs::rename(dir, &renamed)?;
        package::verify(&renamed)?;
        Ok(renamed)
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Import {
    schema_version: u8,
    kind: String,
    repository: String,
    component: String,
    version: String,
    tag: String,
    commit: String,
    asset_id: u64,
    binary_sha256: String,
    artifacts: BTreeMap<String, String>,
}
fn import_id(e: &Engine, raw: &[u8]) -> String {
    format!("{}-{}", e.id, &format!("{:x}", Sha256::digest(raw))[..32])
}
pub fn verify_import(
    p: &Path,
    id: &str,
    files: &BTreeSet<String>,
) -> Result<(&'static Engine, String)> {
    let file = p.join("release-record.json");
    ensure!(
        fs::metadata(&file)?.len() <= 1 << 20,
        "large release record"
    );
    let raw = fs::read(file)?;
    let r: Import = serde_json::from_slice(&raw)?;
    let e = catalog::engine(&r.component)?;
    ensure!(
        !e.docker(),
        "Docker releases require a complete image archive"
    );
    let binary = package::binary_path(e);
    catalog::valid_version(&r.version)?;
    ensure!(
        r.schema_version == 1
            && r.kind == "sentra-up-github-release"
            && r.repository == format!("{ORG}/{}", e.project)
            && r.version == r.tag.strip_prefix('v').unwrap_or(&r.tag)
            && r.asset_id > 0
            && hex(&r.commit, 40)
            && import_id(e, &raw) == id
            && r.artifacts.get(&binary) == Some(&r.binary_sha256),
        "invalid release provenance"
    );
    let paths = package::inventory_paths(e, files);
    ensure!(
        files.len() == paths.len() + 1 && r.artifacts.len() == paths.len(),
        "invalid release inventory"
    );
    for path in paths {
        if !files.contains(&path) || r.artifacts.get(&path) != Some(&package::hash(&p.join(&path))?)
        {
            bail!("release artifact mismatch: {path}");
        }
    }
    Ok((e, binary))
}
