use crate::{catalog::Engine, package};
use anyhow::{ensure, Context, Result};
use flate2::{read::GzDecoder, write::GzEncoder, Compression};
use rustix::fs::{renameat_with, RenameFlags, CWD};
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::{self, Read},
    os::unix::fs::PermissionsExt,
    path::{Component, Path, PathBuf},
};
use tempfile::{NamedTempFile, TempDir};

pub const MAX_BYTES: u64 = 2 << 30;

pub fn asset_name(e: &Engine, arch: &str) -> String {
    format!("sentra-up-{}-linux-{arch}.tar.gz", e.id)
}

pub fn pack(source: &Path, output: &Path) -> Result<PathBuf> {
    crate::activity::step(&format!(
        "Preparing the distribution archive at {output:?}."
    ));
    fs::create_dir_all(output)?;
    let output = output.canonicalize()?;
    ensure!(
        !output.starts_with(source.canonicalize()?),
        "output overlaps package"
    );
    let scratch = TempDir::new_in(&output)?;
    let source = package::snapshot(source, scratch.path())?;
    let v = package::verify(&source)?;
    ensure!(!v.legacy, "rebuild this package with service assets");
    let arch = package::architecture(&source.join(&v.binary_path))?;
    let name = output.join(asset_name(v.engine, arch));
    let mut tmp = NamedTempFile::new_in(&output)?;
    let gzip = GzEncoder::new(&mut tmp, Compression::fast());
    let mut tar = tar::Builder::new(gzip);
    for member in v.files {
        let mut input = File::open(source.join(&member))?;
        let mut header = tar::Header::new_ustar();
        header.set_size(input.metadata()?.len());
        header.set_mode(if member == v.binary_path {
            0o755
        } else {
            0o644
        });
        tar.append_data(&mut header, Path::new(&v.id).join(member), &mut input)?;
    }
    tar.into_inner()?.finish()?;
    tmp.persist_noclobber(&name)?;
    Ok(name)
}

// Extract only catalogued regular files into new private scratch. Archive metadata
// never controls ownership, effective permissions, links, or host paths.
pub fn extract(file: File, scratch: &Path, engine: &Engine) -> Result<PathBuf> {
    let mut allowed: BTreeSet<_> = package::paths(engine).into_iter().collect();
    allowed.extend(
        package::supplemental(engine)
            .iter()
            .map(|p| format!("{}/{p}", engine.project)),
    );
    allowed.extend(["build-record.json", "plan.json", "release-record.json"].map(String::from));
    let binary = package::binary_path(engine);
    let mut archive = tar::Archive::new(GzDecoder::new(file).take(MAX_BYTES + 1));
    let mut root = None;
    let mut total = 0u64;
    for (n, item) in archive.entries()?.raw(true).enumerate() {
        ensure!(n < 256, "too many archive entries");
        let mut entry = item?;
        let path = entry.path()?.into_owned();
        let mut parts = path.components();
        let Some(Component::Normal(first)) = parts.next() else {
            anyhow::bail!("invalid archive root")
        };
        let id = first.to_str().context("invalid release directory")?;
        ensure!(
            id.strip_prefix(&format!("{}-", engine.id))
                .is_some_and(|s| s.len() == 32
                    && s.bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())),
            "wrong engine or release directory"
        );
        ensure!(
            root.get_or_insert_with(|| scratch.join(id)) == &scratch.join(id),
            "multiple release roots"
        );
        ensure!(
            parts.clone().all(|c| matches!(c, Component::Normal(_))),
            "invalid archive path"
        );
        let rel = parts
            .as_path()
            .to_str()
            .context("invalid archive filename")?;
        let dest = scratch.join(&path);
        if entry.header().entry_type().is_dir() {
            ensure!(
                rel.is_empty() || allowed.iter().any(|f| Path::new(f).starts_with(rel)),
                "unknown directory"
            );
            fs::create_dir_all(dest)?;
            continue;
        }
        ensure!(
            entry.header().entry_type().is_file() && allowed.contains(rel),
            "unexpected archive member {}",
            path.display()
        );
        total = total
            .checked_add(entry.size())
            .context("archive size overflow")?;
        ensure!(total <= MAX_BYTES, "release exceeds size limit");
        fs::create_dir_all(dest.parent().unwrap())?;
        let mut out = File::create_new(&dest)?;
        let written = io::copy(&mut entry, &mut out)?;
        ensure!(written == entry.size(), "short archive member");
        out.set_permissions(fs::Permissions::from_mode(if rel == binary {
            0o755
        } else {
            0o644
        }))?;
    }
    let root = root.context("empty archive")?;
    let v = package::verify(&root)?;
    ensure!(
        !v.legacy && v.engine.id == engine.id,
        "release profile mismatch"
    );
    ensure!(
        package::architecture(&root.join(v.binary_path))? == std::env::consts::ARCH,
        "release architecture mismatch"
    );
    Ok(root)
}

pub fn publish(source: &Path, releases: &Path) -> Result<PathBuf> {
    let dest = releases.join(source.file_name().context("release directory")?);
    match renameat_with(CWD, source, CWD, &dest, RenameFlags::NOREPLACE) {
        Ok(()) => (),
        Err(rustix::io::Errno::EXIST) => {
            let cached = package::verify(&dest)?;
            let v = package::verify(source)?;
            ensure!(cached.files == v.files, "cached release differs");
            for f in v.files {
                ensure!(
                    package::hash(&dest.join(&f))? == package::hash(&source.join(&f))?,
                    "cached release differs: {f}"
                );
            }
        }
        Err(e) => return Err(e.into()),
    }
    Ok(dest)
}
