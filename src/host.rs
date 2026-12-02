use crate::{
    catalog::Engine,
    checked, live,
    package::{self, hash},
    systemctl,
};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    env,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    process::Command,
};
use tempfile::{NamedTempFile, TempDir};
mod tap_rules;
pub(crate) use tap_rules::TapRules;

pub const STATE: &str = "/var/lib/sentra-up";
const POLICY: &str =
    "[Unit]\nBindsTo=sentra-loopback-policy.service\nAfter=sentra-loopback-policy.service\n";
pub(crate) enum Payload {
    File(PathBuf),
    Text(Vec<u8>),
}
pub(crate) struct Entry {
    pub(crate) data: Payload,
    pub(crate) dest: String,
    pub(crate) mode: u32,
}
impl Entry {
    fn file(src: PathBuf, dest: &str, mode: u32) -> Self {
        Self {
            data: Payload::File(src),
            dest: dest.into(),
            mode,
        }
    }
    fn text(content: impl AsRef<[u8]>, dest: &str) -> Self {
        Self {
            data: Payload::Text(content.as_ref().to_vec()),
            dest: dest.into(),
            mode: 0o644,
        }
    }
    fn digest(&self) -> Result<String> {
        match &self.data {
            Payload::File(src) => hash(src),
            Payload::Text(data) => Ok(format!("{:x}", Sha256::digest(data))),
        }
    }
}
pub fn path(root: &Path, absolute: &str) -> PathBuf {
    root.join(absolute.strip_prefix('/').expect("absolute catalog path"))
}
fn root_path(p: &Path) -> Result<PathBuf> {
    ensure!(
        p.is_dir() && !fs::symlink_metadata(p)?.is_symlink(),
        "select an existing installation root"
    );
    let root = p.canonicalize()?;
    // A live installation is explicit and privileged. A staging root owns no host services.
    if live(&root) {
        ensure!(
            unsafe { libc::geteuid() } == 0,
            "run the host installation as root"
        );
    }
    Ok(root)
}
pub(crate) fn trusted(root: &Path, p: &Path) -> Result<()> {
    if let Ok(meta) = fs::symlink_metadata(p) {
        ensure!(!meta.is_symlink(), "symlink destination: {}", p.display());
        if live(root) {
            ensure!(
                meta.uid() == 0 && meta.mode() & 0o022 == 0,
                "unsafe ownership or permissions: {} (uid {}, mode {:o})",
                p.display(),
                meta.uid(),
                meta.mode() & 0o7777
            );
        }
    }
    Ok(())
}
pub(crate) fn destination(root: &Path, dest: &str) -> Result<PathBuf> {
    let p = path(root, dest);
    for ancestor in p.ancestors().take_while(|p| p.starts_with(root)) {
        trusted(root, ancestor)?;
    }
    Ok(p)
}
fn directories(p: &Path, mode: u32) -> Result<()> {
    fs::DirBuilder::new().recursive(true).mode(mode).create(p)?;
    Ok(())
}
fn lock(root: &Path) -> Result<File> {
    // Host install commands run in a dedicated single-threaded CLI process.
    // Keep newly created system directories traversable and administrator-owned
    // regardless of the developer or sudo session's umask.
    unsafe {
        libc::umask(0o022);
    }

    let state = destination(root, STATE)?;
    directories(&state, 0o700)?;
    let lock = destination(root, "/var/lib/sentra-up/install.lock")?;
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(lock)?;
    file.lock()?;
    Ok(file)
}
fn fingerprint(root: &Path, p: &Path, mode: u32, digest: &str) -> Result<()> {
    trusted(root, p)?;
    let m = fs::symlink_metadata(p)?;
    ensure!(
        m.is_file() && m.nlink() == 1 && m.mode() & 0o7777 == mode && hash(p)? == digest,
        "existing file conflicts: {}",
        p.display()
    );
    Ok(())
}
// Preflight the whole set, then publish complete files without replacing an existing inode.
// An interrupted installation can resume by matching the files already published.
fn publish(root: &Path, entries: &[Entry]) -> Result<BTreeMap<String, (u32, String)>> {
    let mut inventory = BTreeMap::new();
    for e in entries {
        let dst = destination(root, &e.dest)?;
        let digest = e.digest()?;
        if dst.try_exists()? {
            fingerprint(root, &dst, e.mode, &digest)?;
        }
        inventory.insert(e.dest.clone(), (e.mode, digest));
    }
    for e in entries {
        let dst = destination(root, &e.dest)?;
        if dst.try_exists()? {
            continue;
        }
        let parent = dst.parent().unwrap();
        directories(parent, 0o755)?;
        let mut tmp = NamedTempFile::new_in(parent)?;
        match &e.data {
            Payload::File(src) => {
                io::copy(&mut File::open(src)?, &mut tmp)?;
            }
            Payload::Text(data) => tmp.write_all(data)?,
        }
        tmp.as_file()
            .set_permissions(fs::Permissions::from_mode(e.mode))?;
        tmp.persist_noclobber(dst)?;
    }
    Ok(inventory)
}
const CLI_PATH: &str = "/usr/local/bin/sentra-up";

pub fn setup(root: &Path, upgrade: bool) -> Result<()> {
    crate::activity::step(&format!("Preparing the management service under {root:?}."));
    let root = root_path(root)?;
    let _lock = lock(&root)?;
    let exe = env::current_exe()?;
    let dest = destination(&root, CLI_PATH)?;
    let dir = dest.parent().unwrap();
    let alias = dir.join("sentraup");
    let have_alias = match fs::symlink_metadata(&alias) {
        Ok(meta) => {
            ensure!(
                meta.is_symlink() && fs::read_link(&alias)? == Path::new("sentra-up"),
                "existing path conflicts: {}",
                alias.display()
            );
            true
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => false,
        Err(err) => return Err(err.into()),
    };
    let units = [
        Entry::text(
            include_str!("../packaging/sentra-up.socket"),
            "/etc/systemd/system/sentra-up.socket",
        ),
        Entry::text(
            include_str!("../packaging/sentra-up.service"),
            "/etc/systemd/system/sentra-up.service",
        ),
    ];
    let extension = Entry::text(crate::vscode::VSIX, crate::vscode::PATH);
    if upgrade && dest.try_exists()? {
        let metadata = fs::symlink_metadata(&dest)?;
        ensure!(
            metadata.is_file() && metadata.nlink() == 1 && metadata.mode() & 0o7777 == 0o755,
            "unexpected installed executable: {}",
            dest.display()
        );
        // Only replace a controller from an existing installation of our system service.
        for unit in &units {
            fingerprint(
                &root,
                &destination(&root, &unit.dest)?,
                unit.mode,
                &unit.digest()?,
            )?;
        }
        publish(&root, &[extension])?;
        if hash(&exe)? != hash(&dest)? {
            let mut tmp = NamedTempFile::new_in(dir)?;
            io::copy(&mut File::open(exe)?, &mut tmp)?;
            tmp.as_file()
                .set_permissions(fs::Permissions::from_mode(0o755))?;
            tmp.persist(&dest)?;
        }
    } else {
        let mut entries = vec![Entry::file(exe, CLI_PATH, 0o755), extension];
        entries.extend(units);
        publish(&root, &entries)
            .context("controller setup (use setup --upgrade for a previous installation)")?;
    }
    if !have_alias {
        std::os::unix::fs::symlink("sentra-up", &alias)?;
    }
    if live(&root) {
        checked(systemctl().arg("daemon-reload"))?;
        checked(systemctl().args(["enable", "--now", "sentra-up.socket", "sentra-up.service"]))?;
        if upgrade {
            checked(systemctl().args(["restart", "sentra-up.service"]))?;
        }
    }
    println!(
        "installed sentra-up and sentraup in {}",
        crate::console::terminal::field(root.display())
    );
    Ok(())
}
#[derive(Serialize, Deserialize)]
pub struct Receipt {
    pub release_id: String,
    pub files: BTreeMap<String, (u32, String)>,
}
pub fn receipt(e: &Engine) -> String {
    format!("{STATE}/{}.json", e.id)
}
pub fn validate_installed(root: &Path, e: &Engine, check_files: bool) -> Result<()> {
    let r: Receipt = serde_json::from_slice(
        &fs::read(destination(root, &receipt(e))?)
            .with_context(|| format!("{} is not installed by sentra-up", e.id))?,
    )?;
    if check_files {
        for (name, (mode, digest)) in r.files {
            let p = destination(root, &name)?;
            fingerprint(root, &p, mode, &digest)?;
        }
        for f in e.prerequisites {
            ensure!(path(root, f).is_file(), "{} requires {f}", e.id);
        }
    }
    Ok(())
}
fn install_config(root: &Path, e: &Engine, content: &[u8]) -> Result<()> {
    let name = e.prerequisites[0];
    let dst = destination(root, name)?;
    if dst.try_exists()? {
        ensure!(
            fs::symlink_metadata(&dst)?.is_file() && fs::read(&dst)? == content,
            "existing configuration differs: {name}"
        );
        return Ok(());
    }
    let parent = dst.parent().unwrap();
    directories(parent, 0o755)?;
    let mut tmp = NamedTempFile::new_in(parent)?;
    tmp.write_all(content)?;
    if live(root) {
        let account = match e.id {
            "control-plane" => "sentra-manager",
            "physics" => "sentra-physics",
            "cartograph" => "sentra-cartograph",
            _ => "sentra-tap",
        };
        let id = Command::new("/usr/bin/id").args(["-g", account]).output()?;
        ensure!(id.status.success(), "missing service account {account}");
        let gid = std::str::from_utf8(&id.stdout)?.trim().parse()?;
        std::os::unix::fs::fchown(tmp.as_file(), None, Some(gid))?;
    }
    tmp.as_file()
        .set_permissions(fs::Permissions::from_mode(0o640))?;
    tmp.persist_noclobber(dst)?;
    Ok(())
}
fn sysusers_path(e: &Engine) -> String {
    format!("/usr/lib/sysusers.d/sentra-up-{}.conf", e.id)
}
fn tmpfiles_path(e: &Engine) -> String {
    format!("/usr/lib/tmpfiles.d/sentra-up-{}.conf", e.id)
}
pub(crate) fn engine_entries(pkg: &Path, v: &package::Verified) -> Vec<Entry> {
    let e = v.engine;
    let mut entries = vec![Entry::file(pkg.join(&v.binary_path), e.executable, 0o755)];
    for a in e.assets {
        entries.push(Entry::file(pkg.join(e.project).join(a.src), a.dest, a.mode));
    }
    let sys = sysusers_path(e);
    let tmpfiles = tmpfiles_path(e);
    if !e.sysusers.is_empty() {
        entries.push(Entry::text(e.sysusers, &sys));
    }
    if !e.tmpfiles.is_empty() {
        entries.push(Entry::text(e.tmpfiles, &tmpfiles));
    }
    for unit in e.policy_units {
        entries.push(Entry::text(
            POLICY,
            &format!("/etc/systemd/system/{unit}.service.d/10-loopback-policy.conf"),
        ));
    }
    // After= orders only units already in the boot transaction.
    let before: Vec<_> = crate::catalog::ENGINES
        .iter()
        .take_while(|other| other.id != e.id)
        .map(|other| other.unit)
        .collect();
    if !before.is_empty() {
        entries.push(Entry::text(
            format!("[Unit]\nAfter={}\n", before.join(" ")),
            &format!("/etc/systemd/system/{}.d/40-sentra-up-order.conf", e.unit),
        ));
    }
    entries
}
pub fn install(p: &Path, root: &Path, config: Option<&Path>) -> Result<()> {
    install_profile(p, root, config, None)
}
pub(crate) fn install_profile(
    p: &Path,
    root: &Path,
    config: Option<&Path>,
    shared_rules: Option<TapRules>,
) -> Result<()> {
    crate::activity::step(&format!("Engine installation target: {}", root.display()));
    let root = root_path(root)?;
    let _package_lock = package::hold_directory(p)?;
    let _lock = lock(&root)?;
    let tmp = TempDir::new_in(path(&root, STATE))?;
    let pkg = package::snapshot(p, tmp.path())?;
    let v = package::verify(&pkg)?;
    ensure!(
        !v.legacy,
        "v1 packages support --prefix and run; rebuild for native service units"
    );
    let e = v.engine;
    let mut entries = engine_entries(&pkg, &v);
    let sys = sysusers_path(e);
    let tmpfiles = tmpfiles_path(e);
    let receipt_path = receipt(e);
    let existing = destination(&root, &receipt_path)?;
    let mut rules = shared_rules.unwrap_or_default();
    if existing.try_exists()? {
        let prev: Receipt = serde_json::from_slice(&fs::read(existing)?)?;
        ensure!(
            prev.release_id == v.id,
            "another release is installed: {}",
            prev.release_id
        );
        if e.id == "tap" {
            rules = TapRules::recorded(&prev, e)?;
            ensure!(shared_rules.is_none_or(|planned| planned == rules),
                "Installed TAP rules in {} differ from the verified package. Restore the files recorded in the TAP receipt before retrying.", rules.dir());
        }
    }
    if e.id == "tap" && rules == TapRules::Packaged {
        for entry in &mut entries {
            if let Some(name) = Path::new(&entry.dest)
                .strip_prefix(TapRules::Standard.dir())
                .ok()
                .and_then(Path::to_str)
            {
                entry.dest = rules.file(name);
            }
        }
    }
    let config = config.map(fs::read).transpose()?;
    if let Some(data) = &config {
        let dst = destination(&root, e.prerequisites[0])?;
        if dst.try_exists()? {
            ensure!(
                fs::symlink_metadata(&dst)?.is_file() && fs::read(dst)? == *data,
                "existing configuration differs"
            );
        }
    }
    if live(&root) {
        for asset in e.assets {
            if let Some(unit) = asset
                .dest
                .strip_prefix("/etc/systemd/system/")
                .filter(|s| !s.contains('/'))
            {
                let output = systemctl()
                    .args(["show", "--property=FragmentPath", "--value", unit])
                    .output()?;
                let fragment = std::str::from_utf8(&output.stdout)?.trim();
                ensure!(
                    output.status.success() && (fragment.is_empty() || fragment == asset.dest),
                    "systemd already resolves {unit} to {fragment}"
                );
            }
        }
    }
    let files = publish(&root, &entries)?;
    if live(&root) {
        if !e.sysusers.is_empty() {
            checked(Command::new("/usr/bin/systemd-sysusers").arg(&sys))?;
        }
        if e.id == "cartograph" {
            checked(
                Command::new("/usr/bin/systemd-sysusers")
                    .arg("/usr/lib/sysusers.d/sentra-cartograph.conf"),
            )?;
        }
        if !e.tmpfiles.is_empty() {
            checked(
                Command::new("/usr/bin/systemd-tmpfiles")
                    .arg("--create")
                    .arg(&tmpfiles),
            )?;
        }
        for name in e.upstream_tmp {
            if shared_rules.is_some() && *name == "sentra-redis" {
                continue;
            }
            let mut cmd = Command::new("/usr/bin/systemd-tmpfiles");
            cmd.arg("--create");
            if shared_rules.is_some() && *name == "sentra-cartograph" {
                cmd.arg("--exclude-prefix=/etc/sentra/pgbackrest");
            }
            checked(cmd.arg(format!("/usr/lib/tmpfiles.d/{name}.conf")))?;
        }
        checked(systemctl().arg("daemon-reload"))?;
    }
    if let Some(data) = &config {
        install_config(&root, e, data)?;
    }
    publish(
        &root,
        &[Entry::text(
            serde_json::to_vec(&Receipt {
                release_id: v.id,
                files,
            })?,
            &receipt_path,
        )],
    )?;
    println!(
        "{} installed in {} ({})",
        e.id,
        crate::console::terminal::field(root.display()),
        e.unit
    );
    Ok(())
}

pub fn install_policy(p: &Path, root: &Path) -> Result<()> {
    crate::activity::step(&format!("Preparing the loopback policy under {root:?}."));
    let root = root_path(root)?;
    let _lock = lock(&root)?;
    let tmp = TempDir::new_in(path(&root, STATE))?;
    let pkg = package::snapshot(p, tmp.path())?;
    let v = package::verify(&pkg)?;
    ensure!(
        v.engine.id == "control-plane" && !v.legacy,
        "use the native Control Plane package"
    );
    let entries: Vec<_> = crate::catalog::POLICY_ASSETS
        .iter()
        .map(|a| Entry::file(pkg.join(v.engine.project).join(a.src), a.dest, a.mode))
        .collect();
    if live(&root) {
        // A policy rollout on running services requires the upstream drain/restore procedure.
        for a in crate::catalog::POLICY_ASSETS {
            if let Some((unit, _)) = a
                .dest
                .strip_prefix("/etc/systemd/system/")
                .and_then(|s| s.split_once(".d/"))
            {
                let state = systemctl()
                    .args(["show", "--property=ActiveState", "--value", unit])
                    .output()?;
                let active = String::from_utf8(state.stdout)?;
                ensure!(
                    state.status.success() && matches!(active.trim(), "inactive" | "failed"),
                    "cannot stage policy while {unit} is active or unknown"
                );
            }
        }
    }
    publish(&root, &entries)?;
    if live(&root) {
        checked(systemctl().arg("daemon-reload"))?;
    }
    println!(
        "installed loopback policy and protected unit dependencies in {}",
        crate::console::terminal::field(root.display())
    );
    Ok(())
}
