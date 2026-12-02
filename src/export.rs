//! Unsigned sentractl v2 candidates. The release signer owns private keys and trust.
use crate::{host, package};
use anyhow::{ensure, Context, Result};
use rustix::fs::{renameat_with, RenameFlags, CWD};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs,
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::Path,
    process::Command,
};
use tempfile::TempDir;

fn component(id: &str, unit: &str, unit_id: &str, all_ids: &[String], deps: &[&str]) -> Value {
    json!({
        "id":id, "display_name":unit, "runtime":"systemd", "artifact_ids":all_ids,
        "dependencies":deps, "desired_state":"running", "critical":true,
        "timeouts":{"start_seconds":120,"stop_seconds":60},
        "restart_policy":{"mode":"on-failure","max_attempts":6,"window_seconds":60},
        "health":{"type":"systemd_active","timeout_seconds":5},
        "license":{"start_action":"existing_processing"},
        "systemd":{"unit":unit,"binary_artifact_id":"engine-binary","unit_artifact_id":unit_id,"lifecycle":true}
    })
}

pub fn candidate(source: &Path, output: &Path, key_id: &str) -> Result<String> {
    crate::activity::step(&format!("Preparing a v2 manifest candidate at {output:?}."));
    let mut key_chars = key_id.bytes();
    ensure!(
        (2..=63).contains(&key_id.len())
            && key_chars.next().is_some_and(|b| b.is_ascii_lowercase())
            && key_chars.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
        "invalid v2 release key ID"
    );
    let output = std::path::absolute(output)?;
    let parent = output
        .parent()
        .context("select an output directory name")?
        .canonicalize()?;
    ensure!(
        !parent.starts_with(source.canonicalize()?),
        "output overlaps source package"
    );
    ensure!(!output.try_exists()?, "output already exists");
    let scratch = TempDir::new_in(&parent)?;
    let pkg = package::snapshot(source, scratch.path())?;
    let v = package::verify(&pkg)?;
    ensure!(!v.legacy, "rebuild the engine for native service assets");
    let arch = package::architecture(&pkg.join(&v.binary_path))?;
    let record_file = if pkg.join("release-record.json").is_file() {
        "release-record.json"
    } else {
        "build-record.json"
    };
    let record = package::read_json(&pkg.join(record_file))?;
    let stage = scratch.path().join("bundle");
    fs::DirBuilder::new().mode(0o700).create(&stage)?;
    let payload = stage.join("payload");
    fs::DirBuilder::new().mode(0o700).create(&payload)?;
    let mut artifacts = Vec::new();
    let mut ids = Vec::new();
    let mut units = std::collections::BTreeMap::new();
    for (index, entry) in host::engine_entries(&pkg, &v).into_iter().enumerate() {
        let dest = entry.dest;
        let vendor_path = dest.replacen("/etc/systemd/system/", "/usr/lib/systemd/system/", 1);
        let unit = vendor_path
            .strip_prefix("/usr/lib/systemd/system/")
            .filter(|name| {
                !name.contains('/') && (name.ends_with(".service") || name.ends_with(".target"))
            });
        let id = if dest == v.engine.executable {
            "engine-binary".to_string()
        } else if let Some(unit) = unit {
            format!("unit-{}", unit.split('.').next().unwrap())
        } else {
            format!("asset-{index}")
        };
        if let Some(name) = unit {
            units.insert(name.to_string(), id.clone());
        }
        let path = format!("payload/{id}");
        let file = stage.join(&path);
        match entry.data {
            host::Payload::File(src) => {
                fs::copy(src, &file)?;
            }
            host::Payload::Text(data) => fs::write(&file, data)?,
        }
        fs::set_permissions(&file, fs::Permissions::from_mode(entry.mode))?;
        let size = fs::metadata(&file)?.len();
        ensure!(
            size > 0 && size <= 17_179_869_184,
            "invalid v2 artifact size: {dest}"
        );
        let kind = if dest == v.engine.executable {
            "native_binary"
        } else if unit.is_some() {
            "systemd_unit"
        } else {
            "static_file"
        };
        let mut artifact = json!({"id":id,"kind":kind,"install_path":vendor_path,"path":path,
            "size_bytes":size,"sha256":package::hash(&file)?,"mode":format!("{:04o}", entry.mode)});
        if entry.mode & 0o111 != 0 {
            artifact["signature"] = json!({"algorithm":"ed25519","key_id":key_id,"path":format!("signatures/{id}.json")});
        }
        ids.push(id);
        artifacts.push(artifact);
    }
    let e = v.engine;
    let mut components = Vec::new();
    if e.id == "cartograph" {
        for (role, deps) in [
            ("serve", &[][..]),
            ("ingest", &[][..]),
            ("worker", &["cartograph-ingest"][..]),
        ] {
            let id = format!("cartograph-{role}");
            let unit = format!("sentra-{id}.service");
            components.push(component(
                &id,
                &unit,
                units.get(&unit).context("missing role unit")?,
                &ids,
                deps,
            ));
        }
    } else {
        components.push(component(
            e.id,
            e.unit,
            units.get(e.unit).context("missing service unit")?,
            &ids,
            &[],
        ));
    }
    let date = Command::new("/usr/bin/date")
        .args(["-u", "+%Y-%m-%dT%H:%M:%SZ"])
        .output()?;
    ensure!(date.status.success(), "unable to read UTC publication time");
    let mut manifest = json!({"schema_version":2,"version":record["version"],"channel":"development",
        "published_at":std::str::from_utf8(&date.stdout)?.trim(),"minimum_sentractl_version":"2.0.0",
        "minimum_hostd_protocol":1,"mode":"air-gapped","platforms":[{"os":"linux","arch":arch}],
        "artifacts":artifacts,"components":components});
    // Canonical JSON for this schema uses sorted ASCII keys, integers and UTF-8.
    let identity = format!("{:x}", Sha256::digest(serde_json::to_vec(&manifest)?));
    manifest["release_id"] = json!(format!("{}-{}", e.id, &identity[..32]));
    let raw = serde_json::to_vec(&manifest)?;
    let manifest_path = stage.join("manifest.json");
    fs::write(&manifest_path, &raw)?;
    fs::set_permissions(&manifest_path, fs::Permissions::from_mode(0o644))?;
    renameat_with(CWD, &stage, CWD, &output, RenameFlags::NOREPLACE)?;
    Ok(format!("{:x}", Sha256::digest(raw)))
}
