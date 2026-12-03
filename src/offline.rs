use crate::{
    archive, catalog, configure, package,
    release_set::{self, ReleaseSet},
    Cli,
};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    process::Command,
};
use tempfile::{NamedTempFile, TempDir};

const TEMPLATE: &str = include_str!("../packaging/shared/compose.yaml");
type Images = BTreeMap<String, String>;

// Physics embeds DuckDB 1.2.2. Its first tenant initialization loads both
// extensions even when the broker and database images are already installed.
pub(crate) const DUCKDB: &str = "v1.2.2";
pub(crate) fn duckdb_platform() -> &'static str {
    if cfg!(target_arch = "aarch64") {
        "linux_arm64"
    } else {
        "linux_amd64"
    }
}
pub(crate) fn physics_extensions() -> [(&'static str, &'static str); 2] {
    if cfg!(target_arch = "aarch64") {
        [
            (
                "icu.duckdb_extension",
                "f38d8f42b56e63fb03ccf027d70d7134029335106002d036ed3131be37f81ae2",
            ),
            (
                "json.duckdb_extension",
                "d39ab8ccc7ecaf2d5e50a95b769711925301311b4a3f6e7afd65698e2c067e04",
            ),
        ]
    } else {
        [
            (
                "icu.duckdb_extension",
                "1395274fbfe936829f6e1368cba8e8c8c3bf05b6325a6579f8988e5e0eb293cd",
            ),
            (
                "json.duckdb_extension",
                "bd96910779b53fb116587910686cb3a328f2af9c7bbf3075d7c6d5d68625a3de",
            ),
        ]
    }
}
fn fetch_extensions(dir: &Path) -> Result<()> {
    for (name, digest) in physics_extensions() {
        let url = format!(
            "https://extensions.duckdb.org/{DUCKDB}/{}/{name}.gz",
            duckdb_platform()
        );
        let compressed = NamedTempFile::new_in(dir)?;
        crate::checked(
            Command::new("/usr/bin/curl")
                .args([
                    "-q",
                    "--fail",
                    "--silent",
                    "--show-error",
                    "--location",
                    "--proto",
                    "=https",
                    "--proto-redir",
                    "=https",
                    "--max-time",
                    "120",
                    "--retry",
                    "2",
                    "--max-filesize",
                    "67108864",
                    "--output",
                ])
                .arg(compressed.path())
                .arg(url),
        )?;
        let file = dir.join(name);
        let mut input = flate2::read::GzDecoder::new(compressed.reopen()?).take((128 << 20) + 1);
        ensure!(
            io::copy(&mut input, &mut File::create_new(&file)?)? <= 128 << 20
                && package::hash(&file)? == digest,
            "Invalid upstream DuckDB extension: {name}"
        );
    }
    Ok(())
}

#[derive(clap::Subcommand, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Action {
    /// Assemble the controller, pinned engine packages and Docker images
    Create {
        #[arg(long)]
        set: PathBuf,
        #[arg(long)]
        output: PathBuf,
    },
    /// Verify and import a trusted kit, then configure this host
    Install {
        kit: PathBuf,
        #[arg(long)]
        sha256: String,
    },
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema: u32,
    controller: String,
    images: Images,
    files: BTreeMap<String, String>,
}
fn references() -> impl Iterator<Item = &'static str> {
    TEMPLATE
        .lines()
        .filter_map(|l| l.trim().strip_prefix("image: "))
}
fn validate(images: &Images) -> Result<()> {
    ensure!(
        images.len() == references().count()
            && references().all(|r| images
                .get(r)
                .and_then(|id| id.strip_prefix("sha256:"))
                .is_some_and(release_set::digest)),
        "Invalid offline image inventory"
    );
    Ok(())
}
pub fn read_images(path: &Path) -> Result<Images> {
    let imgs = serde_json::from_value(package::read_json(path)?)?;
    validate(&imgs)?;
    Ok(imgs)
}
fn alias(reference: &str, id: &str) -> String {
    format!(
        "sentra-up-offline/{}:{}",
        reference
            .split('@')
            .next()
            .unwrap()
            .rsplit('/')
            .next()
            .unwrap(),
        &id[7..]
    )
}
fn docker() -> Command {
    let path = Path::new("/usr/bin/docker");
    let needs_admin = unsafe { libc::geteuid() } != 0
        && std::os::unix::net::UnixStream::connect("/run/docker.sock")
            .is_err_and(|e| e.kind() == io::ErrorKind::PermissionDenied);
    let mut c = if needs_admin {
        crate::console::admin_program(path, crate::web::jobs::is_web_get())
    } else {
        Command::new(path)
    };
    c.args(["--host", "unix:///var/run/docker.sock"]);
    if unsafe { libc::geteuid() } == 0 {
        c.env_clear()
            .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
            .env("HOME", "/root")
            .current_dir("/");
    }
    c
}
fn image_id(reference: &str) -> Result<String> {
    let res = docker()
        .args([
            "image",
            "inspect",
            "-f",
            "{{.Id}} {{.Os}} {{.Architecture}}",
            reference,
        ])
        .output()?;
    ensure!(
        res.status.success(),
        "Cannot inspect {reference} on the system Docker engine"
    );
    let line = std::str::from_utf8(&res.stdout)?;
    let mut fields = line.split_whitespace();
    let id = fields.next().context("Missing image ID")?;
    let arch = if std::env::consts::ARCH == "x86_64" {
        "amd64"
    } else {
        "arm64"
    };
    ensure!(
        id.strip_prefix("sha256:").is_some_and(release_set::digest)
            && fields.next() == Some("linux")
            && fields.next() == Some(arch),
        "Incompatible image {reference}"
    );
    Ok(id.into())
}
pub fn compose(images: &Images) -> Result<String> {
    if images.is_empty() {
        return Ok(TEMPLATE.into());
    }
    validate(images)?;
    let mut body = TEMPLATE.to_owned();
    for (reference, id) in images {
        let tag = alias(reference, id);
        ensure!(
            image_id(&tag)? == *id,
            "Local image differs from the kit: {tag}"
        );
        body = body.replace(
            &format!("image: {reference}\n"),
            &format!("image: {tag}\n    pull_policy: never\n"),
        );
    }
    Ok(body)
}
fn names(with_web: bool) -> BTreeSet<String> {
    [
        "sentra-up",
        "release-set.json",
        "images.tar",
        "duckdb-notices.txt",
    ]
    .into_iter()
    .map(str::to_owned)
    .chain(
        physics_extensions()
            .into_iter()
            .map(|(name, _)| name.to_owned()),
    )
    .chain(
        catalog::ENGINES
            .iter()
            .filter(|e| with_web || !e.docker())
            .map(|e| archive::asset_name(e, std::env::consts::ARCH)),
    )
    .collect()
}
fn create(cli: &Cli, set_path: &Path, output: &Path) -> Result<()> {
    let set = ReleaseSet::read(set_path)?;
    let releases = release_set::output_root(cli)?.join("releases");
    let out = std::path::absolute(output)?;
    ensure!(
        !out.try_exists()?,
        "Output already exists: {}",
        out.display()
    );
    let parent = out.parent().context("Select an output file")?;
    let scratch = TempDir::new_in(parent)?;
    let dir = scratch.path();
    for e in catalog::ENGINES
        .iter()
        .filter(|e| set.engines.contains_key(e.id))
    {
        let pkg = releases.join(&set.engines[e.id].release);
        let snapshot = TempDir::new_in(dir)?;
        let pkg = package::snapshot(&pkg, snapshot.path())?;
        let v = set.verify(&pkg)?;
        ensure!(
            package::supplemental(e)
                .iter()
                .all(|f| v.files.contains(&format!("{}/{f}", e.project))),
            "Rebuild {} with all configuration inputs before offline export",
            e.id
        );
        archive::pack(&pkg, dir)?;
    }
    release_set::write(&dir.join("release-set.json"), &set, false)?;
    fs::copy(std::env::current_exe()?, dir.join("sentra-up"))?;
    fs::write(
        dir.join("duckdb-notices.txt"),
        include_bytes!("../packaging/shared/duckdb-notices.txt"),
    )?;
    fetch_extensions(dir)?;
    let mut images = Images::new();
    for reference in references() {
        if image_id(reference).is_err() {
            crate::checked(docker().args(["pull", reference])).context(
                "Image preparation requires access to the system Docker engine and pinned images",
            )?;
        }
        images.insert(reference.into(), image_id(reference)?);
    }
    let image_archive = dir.join("images.tar");
    crate::checked(
        docker()
            .args(["image", "save"])
            .args(images.values())
            .stdout(File::create_new(&image_archive)?),
    )?;
    let files = names(set.engines.contains_key("web"))
        .into_iter()
        .map(|name| Ok((name.clone(), package::hash(&dir.join(name))?)))
        .collect::<Result<_>>()?;
    release_set::write(
        &dir.join("kit.json"),
        &Manifest {
            schema: 1,
            controller: env!("SENTRAUP_VERSION").into(),
            images,
            files,
        },
        false,
    )?;
    let mut tmp = NamedTempFile::new_in(parent)?;
    {
        let mut tar = tar::Builder::new(&mut tmp);
        for name in std::iter::once("kit.json".into()).chain(names(set.engines.contains_key("web")))
        {
            tar.append_path_with_name(dir.join(&name), &name)?;
        }
        tar.finish()?;
    }
    tmp.as_file().sync_all()?;
    let hash = package::hash(tmp.path())?;
    tmp.persist_noclobber(&out)?;
    println!(
        "{}  {}",
        hash,
        crate::console::terminal::field(out.display())
    );
    Ok(())
}

struct Hashed<R> {
    inner: R,
    hash: Sha256,
}
impl<R: Read> Read for Hashed<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.hash.update(&buf[..n]);
        Ok(n)
    }
}
fn unpack(path: &Path, expected: &str, dir: &Path) -> Result<Manifest> {
    ensure!(
        release_set::digest(expected),
        "Enter the trusted 64-character SHA-256 of the complete kit"
    );
    let file = File::open(path)?;
    const MAX: u64 = 24 << 30;
    ensure!(
        file.metadata()?.is_file() && file.metadata()?.len() <= MAX,
        "Invalid kit file size"
    );
    let mut tar = tar::Archive::new(Hashed {
        inner: file.take(MAX + 1),
        hash: Sha256::new(),
    });
    let mut need = names(true);
    need.insert("kit.json".into());
    for entry in tar.entries()?.raw(true) {
        let mut entry = entry?;
        let name = entry
            .path()?
            .to_str()
            .context("Invalid kit member")?
            .to_owned();
        ensure!(
            need.remove(&name) && entry.header().entry_type().is_file(),
            "Unexpected or duplicate kit member"
        );
        let limit = match name.as_str() {
            "kit.json" | "release-set.json" => 1 << 20,
            "sentra-up" | "icu.duckdb_extension" | "json.duckdb_extension" => 128 << 20,
            "images.tar" => 16 << 30,
            _ => archive::MAX_BYTES,
        };
        ensure!(entry.size() <= limit, "Oversized kit member {name}");
        let mut out = File::create_new(dir.join(name))?;
        ensure!(
            io::copy(&mut entry, &mut out)? == entry.size(),
            "Incomplete kit member"
        );
    }
    let web_asset = archive::asset_name(catalog::engine("web")?, std::env::consts::ARCH);
    let with_web = !need.remove(&web_asset);
    ensure!(need.is_empty(), "Missing kit members: {need:?}");
    let mut input = tar.into_inner();
    io::copy(&mut input, &mut io::sink())?;
    ensure!(
        format!("{:x}", input.hash.finalize()) == expected,
        "Kit SHA-256 mismatch"
    );
    let manifest: Manifest = serde_json::from_value(package::read_json(&dir.join("kit.json"))?)?;
    ensure!(
        manifest.schema == 1
            && manifest.controller == env!("SENTRAUP_VERSION")
            && manifest.files.keys().cloned().collect::<BTreeSet<_>>() == names(with_web),
        "Use the matching bundled controller and complete kit"
    );
    validate(&manifest.images)?;
    for (name, hash) in &manifest.files {
        ensure!(
            release_set::digest(hash) && package::hash(&dir.join(name))? == *hash,
            "Invalid kit checksum: {name}"
        );
    }
    Ok(manifest)
}
fn load_images(file: &Path, images: &Images) -> Result<()> {
    crate::checked(docker().args(["image", "load"]).stdin(File::open(file)?))
        .context("Offline import requires access to the system Docker engine")?;
    for (reference, id) in images {
        ensure!(
            image_id(id)? == *id,
            "Image ID unavailable after loading {reference}"
        );
        let tag = alias(reference, id);
        if let Ok(existing) = image_id(&tag) {
            ensure!(existing == *id, "Conflicting local image: {tag}");
        } else {
            crate::checked(docker().args(["image", "tag", id, &tag]))?;
        }
    }
    Ok(())
}
fn install(cli: &Cli, path: &Path, expected: &str) -> Result<()> {
    let out = release_set::output_root(cli)?;
    fs::create_dir_all(&out)?;
    let scratch = TempDir::new_in(&out)?;
    let dir = scratch.path();
    let manifest = unpack(path, expected, dir)?;
    for (name, digest) in physics_extensions() {
        ensure!(
            manifest.files[name] == digest,
            "Unexpected DuckDB extension content: {name}"
        );
    }
    let set_path = dir.join("release-set.json");
    let set = ReleaseSet::read(&set_path)?;
    ensure!(
        manifest.files.contains_key(&archive::asset_name(
            catalog::engine("web")?,
            &set.architecture
        )) == set.engines.contains_key("web"),
        "Web package and release set disagree"
    );
    let mut packages = Vec::new();
    for e in catalog::ENGINES
        .iter()
        .filter(|e| set.engines.contains_key(e.id))
    {
        let blob = File::open(dir.join(archive::asset_name(e, &set.architecture)))?;
        let pkg = archive::extract(blob, dir, e)?;
        set.verify(&pkg)?;
        packages.push(pkg);
    }
    let images = dir.join("images.json");
    release_set::write(&images, &manifest.images, false)?;
    println!("Verified the kit, controller, image archive and the pinned engine packages.");
    load_images(&dir.join("images.tar"), &manifest.images)?;
    let releases = out.join("releases");
    fs::create_dir_all(&releases)?;
    for pkg in packages {
        archive::publish(&pkg, &releases)?;
    }
    configure::run(
        cli,
        &configure::Options {
            action: configure::Action::Start,
            set: Some(set_path),
            offline_images: Some(images),
            ..Default::default()
        },
    )
}
pub fn run(cli: &Cli, action: &Action) -> Result<()> {
    match action {
        Action::Create { set, output } => create(cli, set, output),
        Action::Install { kit, sha256 } => install(cli, kit, sha256),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verify_complete_kit_before_importing_anything() -> Result<()> {
        let stage = TempDir::new()?;
        let kit = stage.path().join("test.tar");
        let mut tar = tar::Builder::new(File::create_new(&kit)?);
        let mut files = BTreeMap::new();
        for name in names(true) {
            let path = stage.path().join(&name);
            fs::write(&path, name.as_bytes())?;
            files.insert(name.clone(), package::hash(&path)?);
            tar.append_path_with_name(path, name)?;
        }
        let images = references()
            .map(|r| (r.to_owned(), format!("sha256:{}", "a".repeat(64))))
            .collect();
        let manifest = Manifest {
            schema: 1,
            controller: env!("SENTRAUP_VERSION").into(),
            images,
            files,
        };
        let meta = stage.path().join("kit.json");
        release_set::write(&meta, &manifest, false)?;
        tar.append_path_with_name(&meta, "kit.json")?;
        tar.finish()?;
        drop(tar);
        let checksum = package::hash(&kit)?;
        let scratch = TempDir::new()?;
        assert!(unpack(&kit, &"0".repeat(64), scratch.path()).is_err());
        let scratch = TempDir::new()?;
        assert_eq!(
            unpack(&kit, &checksum, scratch.path())?.files,
            manifest.files
        );
        Ok(())
    }
}
