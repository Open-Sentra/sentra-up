use crate::{
    catalog::{self, Engine},
    console::terminal::BuildOutput,
};
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{self, Read},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use tempfile::{NamedTempFile, TempDir};

pub fn architecture(binary: &Path) -> Result<&'static str> {
    let mut header = [0; 20];
    File::open(binary)?.read_exact(&mut header)?;
    ensure!(
        header[..6] == *b"\x7fELF\x02\x01",
        "expected a little-endian ELF64 executable"
    );
    match u16::from_le_bytes([header[18], header[19]]) {
        62 => Ok("x86_64"),
        183 => Ok("aarch64"),
        machine => bail!("unsupported ELF machine {machine}"),
    }
}

pub fn hash(path: &Path) -> Result<String> {
    let mut h = Sha256::new();
    io::copy(
        &mut File::open(path).with_context(|| format!("open {}", path.display()))?,
        &mut h,
    )?;
    Ok(format!("{:x}", h.finalize()))
}
fn sum(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn bytes(v: &Value) -> Result<Vec<u8>> {
    Ok(serde_json::to_vec(v)?)
}
pub fn read_json(p: &Path) -> Result<Value> {
    Ok(serde_json::from_slice(&read_regular(
        p,
        8 * 1024 * 1024 - 1,
    )?)?)
}
pub fn read_regular(p: &Path, limit: u64) -> Result<Vec<u8>> {
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(p)?;
    let meta = file.metadata()?;
    ensure!(
        meta.is_file() && meta.len() <= limit,
        "Expected a size-limited regular file: {}",
        p.display()
    );
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= limit,
        "Input grew beyond its size limit"
    );
    Ok(bytes)
}
fn cmd(dir: &Path, program: &str, args: &[&str]) -> Result<String> {
    let res = Command::new(program).args(args).current_dir(dir).output()?;
    ensure!(
        res.status.success(),
        "{program} {args:?} in {}: {}",
        dir.display(),
        String::from_utf8_lossy(&res.stderr)
    );
    Ok(String::from_utf8(res.stdout)?.trim_end().into())
}
fn commit(root: &Path, e: &Engine) -> Result<(PathBuf, String, String)> {
    let src = catalog::checkout(root, e);
    ensure!(
        src.canonicalize().with_context(|| format!(
            "Cannot open the {} checkout at {}. Use workspace to check the source directory.",
            e.id,
            src.display()
        ))? == src
            && Path::new(&cmd(&src, "git", &["rev-parse", "--show-toplevel"])?) == src,
        "expected independent checkout {}",
        src.display()
    );
    ensure!(
        cmd(
            &src,
            "git",
            &["status", "--porcelain", "--untracked-files=normal"]
        )?
        .is_empty(),
        "dirty checkout: {}. Check git status in this repository. The build uses a clean, committed revision.",
        src.display()
    );
    cmd(&src, "git", &["ls-files", "--error-unmatch", e.lockfile()])?;
    let sha = cmd(&src, "git", &["rev-parse", "HEAD"])?;
    let lock = hash(&src.join(e.lockfile()))?;
    ensure!(
        fs::symlink_metadata(src.join(e.lockfile()))?.is_file(),
        "invalid dependency lockfile"
    );
    Ok((src, sha, lock))
}
pub fn inspect(root: &Path, e: &Engine) -> Result<Value> {
    let (src, sha, lock) = commit(root, e)?;
    for a in catalog::package_assets(e).filter(|a| !a.src.starts_with("target/")) {
        ensure!(
            fs::symlink_metadata(src.join(a.src))
                .with_context(|| a.src)?
                .is_file(),
            "missing asset {}",
            a.src
        );
    }
    if e.docker() {
        return Ok(
            json!({"engine":e,"runtime":"docker-compose","source_commit":sha,"composer_lock_sha256":lock,"build_command":web::BUILD}),
        );
    }
    Ok(
        json!({"engine":e,"source_commit":sha,"cargo_lock_sha256":lock,"cargo_args":catalog::argv(e)}),
    )
}
mod web;

pub fn binary_path(e: &Engine) -> String {
    if e.docker() {
        return format!("{}/backend/bin/stack", e.project);
    }
    format!("{}/target/release/{}", e.project, e.binary)
}
pub fn paths(e: &Engine) -> Vec<String> {
    let mut paths = vec![binary_path(e)];
    paths.extend(catalog::package_assets(e).map(|a| format!("{}/{}", e.project, a.src)));
    paths
}
pub fn supplemental(e: &Engine) -> &'static [&'static str] {
    match e.id {
        "tap" => &["config/sentra-tap.local-afpacket.toml"],
        "control-plane" => &["config/sentra-manager.toml"],
        "cartograph" => &[
            "deploy/kafka/topics-v1.toml",
            "deploy/postgres/runtime-role-grants-v14-split.sql",
            "deploy/postgres/runtime-role-grants-v15-split.sql",
            "deploy/postgres/runtime-role-grants-v16-split.sql",
            "deploy/postgres/runtime-role-grants-v17-split.sql",
            "deploy/postgres/runtime-role-grants-v18-split.sql",
        ],
        _ => &[],
    }
}
pub fn inventory_paths(e: &Engine, files: &BTreeSet<String>) -> Vec<String> {
    let mut expected = paths(e);
    // Web packages built before scheduled recovery shipped without the entire operations cohort.
    if e.docker() {
        let prefix = format!("{}/{}", e.project, catalog::WEB_OPS_PREFIX);
        if !files.iter().any(|path| path.starts_with(&prefix)) {
            expected.retain(|path| !path.starts_with(&prefix));
        }
    }
    expected.extend(
        supplemental(e)
            .iter()
            .map(|p| format!("{}/{p}", e.project))
            .filter(|p| files.contains(p)),
    );
    expected
}
fn ensure_unique_file(p: &Path, bytes: &[u8]) -> Result<()> {
    let mut tmp = NamedTempFile::new_in(p.parent().unwrap())?;
    io::Write::write_all(&mut tmp, bytes)?;
    if let Err(err) = tmp.persist_noclobber(p) {
        ensure!(
            err.error.kind() == io::ErrorKind::AlreadyExists && fs::read(p)? == bytes,
            "plan conflict {}",
            p.display()
        );
    }
    Ok(())
}
fn resolve_dir(path: &Path) -> Result<PathBuf> {
    let existing = path
        .ancestors()
        .find(|p| p.exists())
        .context("missing parent directory")?;
    let suffix = path.strip_prefix(existing)?;
    ensure!(
        !suffix
            .components()
            .any(|c| c == std::path::Component::ParentDir),
        "ambiguous directory path"
    );
    Ok(existing.canonicalize()?.join(suffix))
}
pub fn output_directory(root: &Path, out: &Path) -> Result<PathBuf> {
    let root = resolve_dir(root)?;
    let out = resolve_dir(out)?;
    ensure!(
        out != root
            && !catalog::ENGINES.iter().any(
                |e| out.starts_with(root.join(e.repo)) || out.starts_with(root.join(e.project))
            ),
        "output overlaps engine checkout"
    );
    fs::create_dir_all(&out)?;
    for name in ["releases", "plans"] {
        let child = out.join(name);
        if let Ok(st) = fs::symlink_metadata(&child) {
            ensure!(
                st.is_dir(),
                "expected a real directory: {}",
                child.display()
            );
        }
    }
    Ok(out)
}
pub fn build(
    root: &Path,
    out: &Path,
    e: &Engine,
    version: &str,
    reuse: bool,
    output: BuildOutput<'_>,
) -> Result<PathBuf> {
    crate::activity::step(&format!("Preparing {} package version {}.", e.id, version));
    let (src, sha, lock) = commit(root, e)?;
    let out = output_directory(root, out)?;
    let work = TempDir::new_in(&out)?;
    let checkout = work.path().join("source");
    output.run(
        Command::new("git")
            .args(["clone", "--quiet", "--no-local", "--no-checkout", "--"])
            .arg(&src)
            .arg(&checkout),
        false,
    )?;
    cmd(
        &checkout,
        "git",
        &[
            "-c",
            "core.hooksPath=/dev/null",
            "checkout",
            "--detach",
            "--quiet",
            &sha,
        ],
    )?;
    ensure!(
        hash(&checkout.join(e.lockfile()))? == lock,
        "lockfile differs from commit"
    );
    let mut step = vec!["cargo"];
    if e.docker() {
        step = web::BUILD.to_vec();
    } else {
        step.extend(catalog::argv(e));
    }
    let mut package_paths = paths(e);
    for rel in supplemental(e) {
        if checkout.join(rel).try_exists()? {
            package_paths.push(format!("{}/{rel}", e.project));
        }
    }
    let outputs: Vec<_> = package_paths
        .clone()
        .into_iter()
        .map(|p| p.split_once('/').unwrap().1.to_owned())
        .collect();
    let recipe = json!({"directory":src.file_name().and_then(|s|s.to_str()).context("checkout name")?,"locks":[e.lockfile()],"steps":[step],"outputs":outputs});
    let source =
        json!({"project":e.project,"commit":sha,"locks":{(e.lockfile()):lock},"recipe":recipe});
    let tools = if e.docker() {
        json!({"docker":cmd(&checkout,"docker",&["--version"])?,"sentra-up":env!("SENTRAUP_VERSION"),"platform":std::env::consts::ARCH})
    } else {
        json!({"cargo":cmd(&checkout,"cargo",&["--version"])?,"rustc":cmd(&checkout,"rustc",&["-Vv"])?,"sentra-up":env!("SENTRAUP_VERSION")})
    };
    let plan = json!({"schema_version":1,"profile":e.id,"version":version,"predecessor_manifest_sha256":null,"config_sha256":sum(&serde_json::to_vec(e)?),"sources":[source],"tools":tools});
    let plan_bytes = bytes(&plan)?;
    let plan_id = sum(&plan_bytes);
    let id = format!("{}-{}", e.id, &plan_id[..32]);
    let releases = out.join("releases");
    fs::create_dir_all(&releases)?;
    let dest = releases.join(&id);
    if reuse && dest.try_exists()? {
        verify(&dest)?;
        ensure!(
            fs::read(dest.join("plan.json"))? == plan_bytes,
            "cached plan mismatch"
        );
        return Ok(dest);
    }
    ensure!(!dest.exists(), "release already exists: {}", dest.display());
    fs::create_dir_all(out.join("plans"))?;
    ensure_unique_file(
        &out.join("plans").join(format!("{plan_id}.json")),
        &plan_bytes,
    )?;
    output.note(
        format_args!("building {} at {} ({version})", e.id, &sha[..12]),
        true,
    )?;
    // Obtain static service inputs from the committed tree before the build runs.
    let pkg = work.path().join(&id);
    for rel in outputs.iter().filter(|rel| !rel.starts_with("target/")) {
        let file = checkout.join(rel);
        ensure!(
            file.canonicalize()? == file && file.is_file(),
            "invalid asset {}",
            rel
        );
        let target = pkg.join(e.project).join(rel);
        fs::create_dir_all(target.parent().unwrap())?;
        fs::copy(file, target)?;
    }
    if e.docker() {
        let images = pkg.join(e.project).join("target/sentra-web");
        output.run(
            Command::new(checkout.join(web::BUILD[0]))
                .arg(images)
                .arg("--archive")
                .current_dir(&checkout),
            true,
        )?;
    } else {
        let target = work.path().join("target");
        output.run(
            Command::new("cargo")
                .args(catalog::argv(e))
                .env("CARGO_TARGET_DIR", &target)
                .current_dir(&checkout)
                .stdout(Stdio::from(io::stderr())),
            true,
        )?;
        let binary = pkg.join(binary_path(e));
        fs::create_dir_all(binary.parent().unwrap())?;
        fs::copy(target.join("release").join(e.binary), &binary)?;
        ensure!(
            architecture(&binary)? == std::env::consts::ARCH,
            "Native engine build produced a different architecture"
        );
    }
    let artifacts: BTreeMap<_, _> = package_paths
        .into_iter()
        .map(|p| Ok((p.clone(), hash(&pkg.join(p))?)))
        .collect::<Result<_>>()?;
    let record = json!({"schema_version":1,"kind":"sentrapd-build-record","release_id":id,"plan_id":plan_id,"profile":e.id,"version":version,"builder_uid":fs::metadata(&pkg)?.uid(),"sources":[source],"tools":tools,"artifacts":artifacts,"bundle_artifacts":{},"state":"BUILT_UNSIGNED","production_accepted":false});
    fs::write(pkg.join("build-record.json"), bytes(&record)?)?;
    fs::write(pkg.join("plan.json"), plan_bytes)?;
    verify(&pkg)?;
    fs::rename(pkg, &dest)?;
    Ok(dest)
}
pub struct Verified {
    pub id: String,
    pub engine: &'static Engine,
    pub binary_path: String,
    pub files: BTreeSet<String>,
    pub legacy: bool,
}

impl Verified {
    pub fn architecture(&self, root: &Path) -> Result<&'static str> {
        if self.engine.docker() {
            web::platform(
                &root
                    .join(self.engine.project)
                    .join("target/sentra-web/images.env"),
            )
        } else {
            architecture(&root.join(&self.binary_path))
        }
    }
}

/// Locate an open directory for path-based readers. Perform removal relative
/// to the open handle because Darwin returns a pathname that may be renamed.
pub(crate) fn directory_path(dir: &File) -> io::Result<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        use std::{ffi::OsString, os::unix::ffi::OsStringExt};
        Ok(OsString::from_vec(rustix::fs::getpath(dir)?.into_bytes()).into())
    }
    #[cfg(not(target_os = "macos"))]
    {
        use std::os::fd::AsRawFd;
        Ok(format!("/proc/self/fd/{}", dir.as_raw_fd()).into())
    }
}
pub(crate) fn open_directory(path: &Path) -> Result<File> {
    Ok(File::options()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path)?)
}

pub(crate) fn hold_directory(path: &Path) -> Result<File> {
    let dir = open_directory(path)?;
    dir.lock_shared()?;
    Ok(dir)
}
fn inventory(dir: &Path, base: &Path, out: &mut BTreeSet<String>) -> Result<()> {
    for ent in fs::read_dir(dir)? {
        let p = ent?.path();
        let m = fs::symlink_metadata(&p)?;
        if m.is_dir() {
            ensure!(
                p.strip_prefix(base)?.components().count() < 10,
                "unexpected directory depth"
            );
            inventory(&p, base, out)?;
        } else {
            ensure!(
                m.is_file() && m.nlink() == 1,
                "invalid package member {}",
                p.display()
            );
            out.insert(
                p.strip_prefix(base)?
                    .to_str()
                    .context("invalid filename")?
                    .into(),
            );
        }
    }
    Ok(())
}
pub fn verify(p: &Path) -> Result<Verified> {
    crate::activity::step(&format!("Verifying package files: {}", p.display()));
    ensure!(
        fs::symlink_metadata(p)?.is_dir(),
        "expected release directory"
    );
    let mut files = BTreeSet::new();
    inventory(p, p, &mut files)?;
    let id = p
        .file_name()
        .and_then(|s| s.to_str())
        .context("release ID")?
        .to_owned();
    let (e, binary, legacy) = if files.contains("build-record.json") {
        let m = read_json(&p.join("build-record.json"))?;
        let plan = read_json(&p.join("plan.json"))?;
        let e = catalog::engine(m["profile"].as_str().context("profile")?)?;
        let pid = hash(&p.join("plan.json"))?;
        ensure!(
            m["kind"] == "sentrapd-build-record"
                && m["schema_version"] == 1
                && m["state"] == "BUILT_UNSIGNED"
                && m["production_accepted"] == false
                && m["bundle_artifacts"] == json!({})
                && m["release_id"] == id
                && id == format!("{}-{}", e.id, &pid[..32])
                && m["plan_id"] == pid,
            "invalid build record"
        );
        for k in ["sources", "tools", "version", "profile"] {
            ensure!(plan[k] == m[k], "plan mismatch: {k}");
        }
        let sources = plan["sources"].as_array().context("plan sources")?;
        ensure!(
            plan["schema_version"] == 1
                && sources.len() == 1
                && sources[0]["project"] == e.project
                && (sources[0]["recipe"]["directory"] == e.repo
                    || sources[0]["recipe"]["directory"] == e.project)
                && (if e.docker() {
                    plan["tools"]["docker"].is_string()
                        && sources[0]["recipe"]["steps"] == json!([web::BUILD])
                } else {
                    plan["tools"]["cargo"].is_string() && plan["tools"]["rustc"].is_string()
                }),
            "source plan mismatch"
        );
        ensure!(
            sources[0]["commit"].as_str().is_some_and(
                |s| matches!(s.len(), 40 | 64) && s.bytes().all(|c| c.is_ascii_hexdigit())
            ),
            "invalid Git commit"
        );
        for (value, length) in [
            (&sources[0]["locks"][e.lockfile()], 64),
            (&plan["config_sha256"], 64),
        ] {
            ensure!(
                value
                    .as_str()
                    .is_some_and(|s| s.len() == length && s.bytes().all(|c| c.is_ascii_hexdigit())),
                "invalid source identity"
            );
        }
        catalog::valid_version(plan["version"].as_str().context("missing version")?)?;
        let expected = inventory_paths(e, &files);
        let artifacts = m["artifacts"].as_object().context("artifact inventory")?;
        ensure!(
            files.len() == expected.len() + 2 && artifacts.len() == expected.len(),
            "unexpected package inventory"
        );
        for f in expected {
            ensure!(
                files.contains(&f) && artifacts.get(&f) == Some(&json!(hash(&p.join(&f))?)),
                "artifact mismatch: {f}"
            );
        }
        (e, binary_path(e), false)
    } else if files.contains("release-record.json") {
        let (e, binary) = crate::github::verify_import(p, &id, &files)?;
        (e, binary, false)
    } else {
        let m = read_json(&p.join("manifest.json"))?;
        let e = catalog::engine(m["component"].as_str().context("component")?)?;
        ensure!(
            !e.docker(),
            "Docker packages require a Compose image bundle"
        );
        let binary = format!("bin/{}", e.binary);
        let ver = m["version"].as_str().context("version")?;
        let sha = m["source_commit"].as_str().context("commit")?;
        ensure!(
            sha.len() == 40
                && sha.bytes().all(|b| b.is_ascii_hexdigit())
                && id == format!("{}-{}-{}", e.id, ver.replace('.', "-"), &sha[..12]),
            "legacy release ID mismatch"
        );
        let recipe = read_json(&p.join("recipes.json"))?;
        let r = &recipe["components"][e.id];
        let features: Vec<_> = if e.id == "tap" {
            vec!["--no-default-features"]
        } else {
            vec![]
        };
        ensure!(
            recipe["schema_version"] == 1
                && r["features"] == json!(features)
                && m["cargo_lock_sha256"]
                    .as_str()
                    .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                && r["binary"] == e.binary
                && r["package"] == e.package
                && r["directory"] == e.repo
                && m["source_repository"] == e.repo
                && m["build_argv"] == json!([vec!["cargo"], catalog::argv(e)].concat()),
            "legacy recipe mismatch"
        );
        ensure!(
            files
                == [
                    binary.as_str(),
                    "manifest.json",
                    "build.log",
                    "recipes.json"
                ]
                .into_iter()
                .map(String::from)
                .collect(),
            "unexpected v1 members"
        );
        ensure!(
            m["schema_version"] == 1
                && m["format"] == "sentra-up-community-v1"
                && m["release_id"] == id
                && m["production_accepted"] == false
                && m["sentractl_v2_installable"] == false
                && m["artifact"]["path"] == binary
                && m["artifact"]["sha256"] == hash(&p.join(&binary))?
                && m["artifact"]["size_bytes"] == fs::metadata(p.join(&binary))?.len()
                && m["recipe_sha256"] == hash(&p.join("recipes.json"))?,
            "invalid legacy package"
        );
        (e, binary, true)
    };
    if !legacy && !e.docker() {
        architecture(&p.join(&binary))?;
    }
    if e.docker() {
        web::verify_images(&p.join(e.project).join("target/sentra-web"))?;
    }
    ensure!(
        fs::metadata(p.join(&binary))?.permissions().mode() & 0o111 != 0,
        "binary is not executable"
    );
    Ok(Verified {
        id,
        engine: e,
        binary_path: binary,
        files,
        legacy,
    })
}
pub fn snapshot(p: &Path, dir: &Path) -> Result<PathBuf> {
    let _package_lock = hold_directory(p)?;
    let v = verify(p)?;
    let dst = dir.join(v.id);
    fs::create_dir(&dst)?;
    for f in v.files {
        let target = dst.join(&f);
        fs::create_dir_all(target.parent().unwrap())?;
        fs::copy(p.join(&f), target)?;
    }
    verify(&dst)?;
    Ok(dst)
}
pub fn stage(p: &Path, prefix: &Path) -> Result<PathBuf> {
    let prefix = prefix.canonicalize()?;
    let src = p.canonicalize()?;
    ensure!(
        !src.starts_with(&prefix) && !prefix.starts_with(&src),
        "overlapping paths"
    );
    let releases = prefix.join("releases");
    fs::create_dir_all(&releases)?;
    ensure!(
        releases == releases.canonicalize()?,
        "symlinked releases directory"
    );
    let tmp = TempDir::new_in(&releases)?;
    let staged = snapshot(p, tmp.path())?;
    let dst = releases.join(staged.file_name().unwrap());
    ensure!(!dst.exists(), "release already installed");
    fs::rename(staged, &dst)?;
    Ok(dst)
}
