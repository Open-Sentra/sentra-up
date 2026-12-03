use super::read_regular;
use anyhow::{ensure, Context, Result};
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::Read,
    path::Path,
};

pub(super) const BUILD: &[&str] = &["backend/bin/build-images", "target/sentra-web", "--archive"];
const ROLES: [&str; 3] = ["app", "postgres", "redis"];

fn descriptor(path: &Path) -> Result<(&'static str, BTreeSet<String>)> {
    let raw = String::from_utf8(read_regular(path, 2048)?)?;
    let mut values = BTreeMap::new();
    for line in raw.lines() {
        let (key, value) = line
            .split_once('=')
            .context("Invalid Docker image descriptor")?;
        ensure!(
            values.insert(key, value).is_none(),
            "Duplicate image descriptor field"
        );
    }
    let arch = match values.remove("WEB_IMAGE_ARCH") {
        Some("aarch64") => "aarch64",
        Some("x86_64") => "x86_64",
        _ => anyhow::bail!("Unsupported Docker image architecture"),
    };
    let mut tags = BTreeSet::new();
    for role in ROLES {
        let name = format!("WEB_{}_IMAGE", role.to_ascii_uppercase());
        let tag = values
            .remove(name.as_str())
            .context("Missing Docker image reference")?;
        let id = tag
            .strip_prefix(&format!("sentra-web-local/{role}:"))
            .context("Unexpected image namespace")?;
        ensure!(crate::release_set::digest(id), "Invalid Docker image ID");
        tags.insert(tag.to_owned());
    }
    ensure!(values.is_empty(), "Unknown Docker image descriptor field");
    Ok((arch, tags))
}

pub(super) fn platform(file: &Path) -> Result<&'static str> {
    Ok(descriptor(file)?.0)
}

#[derive(Deserialize)]
struct Image {
    #[serde(rename = "RepoTags")]
    tags: Option<Vec<String>>,
    #[serde(rename = "Config")]
    config: String,
}

fn members(tar: &Path, wanted: &BTreeSet<String>) -> Result<BTreeMap<String, Value>> {
    let mut results = BTreeMap::new();
    let mut archive = tar::Archive::new(File::open(tar)?);
    for item in archive.entries_with_seek()? {
        let entry = item?;
        let path = entry.path()?.to_string_lossy().into_owned();
        if wanted.contains(&path) {
            ensure!(
                entry.header().entry_type().is_file() && entry.size() <= 2 << 20,
                "Invalid image metadata"
            );
            let value = serde_json::from_reader(entry.take((2 << 20) + 1))?;
            ensure!(
                results.insert(path, value).is_none(),
                "Duplicate image metadata"
            );
        }
    }
    ensure!(
        results.len() == wanted.len(),
        "Docker image metadata missing"
    );
    Ok(results)
}

pub(super) fn verify_images(dir: &Path) -> Result<()> {
    let (arch, mut tags) = descriptor(&dir.join("images.env"))?;
    let tar = dir.join("images.tar");
    let manifest = members(&tar, &BTreeSet::from(["manifest.json".into()]))?;
    let images: Vec<Image> = serde_json::from_value(manifest["manifest.json"].clone())?;
    let mut configs = BTreeSet::new();
    for img in images {
        let named = img.tags.unwrap_or_default();
        if named.is_empty() {
            continue;
        }
        for tag in named {
            ensure!(tags.remove(&tag), "Unexpected image tag {tag}");
        }
        configs.insert(img.config);
    }
    ensure!(tags.is_empty(), "Incomplete Docker image bundle");
    let cpu = if arch == "aarch64" { "arm64" } else { "amd64" };
    for config in members(&tar, &configs)?.values() {
        ensure!(
            config["os"] == "linux" && config["architecture"] == cpu,
            "Incompatible container image"
        );
    }
    Ok(())
}
