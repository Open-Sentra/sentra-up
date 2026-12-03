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
mod macos;
mod publish;
use publish::{publish, Inventory, Publication};
mod tap_rules;
#[cfg(test)]
mod tests;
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
pub(crate) fn lock(root: &Path) -> Result<File> {
    lock_in(root, STATE)
}
fn lock_in(root: &Path, state: &str) -> Result<File> {
    // Host install commands run in a dedicated single-threaded CLI process.
    // Keep newly created system directories traversable and administrator-owned
    // regardless of the developer or sudo session's umask.
    unsafe {
        libc::umask(0o022);
    }

    directories(&destination(root, state)?, 0o700)?;
    let lock = destination(root, &format!("{state}/install.lock"))?;
    if state == macos::STATE && lock.try_exists()? {
        let m = fs::symlink_metadata(&lock)?;
        ensure!(
            m.is_file() && m.nlink() == 1 && m.mode() & 0o7777 == 0o600,
            "invalid controller lock: {}",
            lock.display()
        );
    }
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
const CLI_PATH: &str = "/usr/local/bin/sentra-up";

pub fn setup(root: &Path, upgrade: bool) -> Result<()> {
    let (linux, state, description) = match env::consts::OS {
        "linux" => (true, STATE, "management service"),
        "macos" => (false, macos::STATE, "macOS controller CLI"),
        os => anyhow::bail!("Controller setup is not supported on {os}; use macOS or Linux."),
    };
    crate::activity::step(&format!("Preparing the {description} under {root:?}."));
    let root = root_path(root)?;
    let _lock = lock_in(&root, state)?;
    let exe = env::current_exe()?;
    let dest = destination(&root, CLI_PATH)?;
    let dir = dest.parent().unwrap();
    let alias = dir.join("sentraup");
    let have_alias = match fs::symlink_metadata(&alias) {
        Ok(meta) => {
            ensure!(
                meta.is_symlink() && {
                    let target = fs::read_link(&alias)?;
                    if linux {
                        target == Path::new("sentra-up")
                    } else {
                        target.as_os_str() == "sentra-up" && (!live(&root) || meta.uid() == 0)
                    }
                },
                "existing path conflicts: {}",
                alias.display()
            );
            true
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => false,
        Err(err) => return Err(err.into()),
    };
    let extension = Entry::text(crate::vscode::VSIX, crate::vscode::PATH);
    if linux {
        install_linux_controller(&root, exe, &dest, extension, upgrade)?;
    } else {
        macos::install(&root, &exe, extension, upgrade)?;
    }
    if !have_alias {
        std::os::unix::fs::symlink("sentra-up", &alias)?;
    }
    if linux && live(&root) {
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
    if !linux {
        println!("macOS: controller CLI and VS Code extension bundle only. Engines require Linux with systemd.");
    }
    Ok(())
}

fn install_linux_controller(
    root: &Path,
    exe: PathBuf,
    dest: &Path,
    extension: Entry,
    upgrade: bool,
) -> Result<()> {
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
    if upgrade && dest.try_exists()? {
        let metadata = fs::symlink_metadata(dest)?;
        ensure!(
            metadata.is_file() && metadata.nlink() == 1 && metadata.mode() & 0o7777 == 0o755,
            "unexpected installed executable: {}",
            dest.display()
        );
        // Only replace a controller from an existing installation of our system service.
        for unit in &units {
            fingerprint(
                root,
                &destination(root, &unit.dest)?,
                unit.mode,
                &unit.digest()?,
            )?;
        }
        publish(root, vec![extension])?;
        if hash(&exe)? != hash(dest)? {
            let mut tmp = NamedTempFile::new_in(dest.parent().unwrap())?;
            io::copy(&mut File::open(exe)?, &mut tmp)?;
            tmp.as_file()
                .set_permissions(fs::Permissions::from_mode(0o755))?;
            tmp.persist(dest)?;
        }
    } else {
        let mut entries = vec![Entry::file(exe, CLI_PATH, 0o755), extension];
        entries.extend(units);
        publish(root, entries)
            .context("controller setup (use setup --upgrade for a previous installation)")?;
    }
    for e in crate::catalog::ENGINES {
        let file = destination(root, &receipt(e))?;
        if file.try_exists()? {
            let old: Receipt = serde_json::from_slice(&fs::read(file)?)?;
            crate::release_set::publish_installed(root, e.id, &old.release_id, None)?;
        }
    }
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
    if check_files {
        ensure!(
            !destination(root, &pending(e))?.try_exists()?,
            "{} upgrade is incomplete. Retry configure with the selected package",
            e.id
        );
    }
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
            "web" => "root",
            _ => "sentra-tap",
        };
        let id = Command::new("/usr/bin/id").args(["-g", account]).output()?;
        ensure!(id.status.success(), "missing service account {account}");
        let gid = std::str::from_utf8(&id.stdout)?.trim().parse()?;
        std::os::unix::fs::fchown(tmp.as_file(), None, Some(gid))?;
    }
    tmp.as_file()
        .set_permissions(fs::Permissions::from_mode(if e.docker() {
            0o644
        } else {
            0o640
        }))?;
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
        if a.src.starts_with(crate::catalog::WEB_OPS_PREFIX)
            && !v.files.contains(&format!("{}/{}", e.project, a.src))
        {
            continue;
        }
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
    crate::activity::step(&format!("Engine installation target: {}", root.display()));
    let root = root_path(root)?;
    let _package_lock = package::hold_directory(p)?;
    let _lock = lock(&root)?;
    let tmp = TempDir::new_in(path(&root, STATE))?;
    let pkg = package::snapshot(p, tmp.path())?;
    let v = package::verify(&pkg)?;
    let plan = prepare_engine(&root, &pkg, &v, None)?;
    let mut config = config.map(fs::read).transpose()?;
    if v.engine.docker()
        && config.is_none()
        && live(&root)
        && !destination(&root, v.engine.prerequisites[0])?.try_exists()?
    {
        config = crate::configure::installed_web_config()?;
    }
    if let Some(data) = &config {
        if v.engine.docker() {
            crate::configure::validate_web_env(data)?;
        }
        let dst = destination(&root, v.engine.prerequisites[0])?;
        if dst.try_exists()? {
            ensure!(
                fs::symlink_metadata(&dst)?.is_file() && fs::read(dst)? == *data,
                "existing configuration differs"
            );
        }
    }
    plan.install(&root, config.as_deref())
}

fn pending(e: &Engine) -> String {
    format!("{STATE}/{}.pending", e.id)
}

pub(crate) struct EngineInstall {
    engine: &'static Engine,
    shared: bool,
    files: Publication,
    receipt: Publication,
    upgrade_from: Option<String>,
    release_id: String,
    pin: crate::release_set::Pin,
    marker: Option<Publication>,
}

// The caller holds install.lock and supplies a verified private package snapshot.
pub(crate) fn prepare_engine(
    root: &Path,
    pkg: &Path,
    v: &package::Verified,
    shared_rules: Option<TapRules>,
) -> Result<EngineInstall> {
    ensure!(
        !v.legacy,
        "v1 packages support --prefix and run; rebuild for native service units"
    );
    let e = v.engine;
    if live(root) {
        ensure!(
            v.architecture(pkg)? == env::consts::ARCH,
            "Engine package architecture does not match this host"
        );
    }
    let mut entries = engine_entries(pkg, v);
    let receipt_path = receipt(e);
    let existing = destination(root, &receipt_path)?;
    let marker = destination(root, &pending(e))?;
    let resuming = marker.try_exists()?;
    let mut rules = shared_rules.unwrap_or_default();
    let mut previous = Inventory::new();
    let mut receipt_inventory = Inventory::new();
    let mut upgrade_from = None;
    if existing.try_exists()? {
        let bytes = fs::read(&existing)?;
        let digest = format!("{:x}", Sha256::digest(&bytes));
        fingerprint(root, &existing, 0o644, &digest)?;
        receipt_inventory.insert(receipt_path.clone(), (0o644, digest));
        let prev: Receipt = serde_json::from_slice(&bytes)?;
        if prev.release_id != v.id {
            ensure!(shared_rules.is_some(), "another release is installed: {}. Use configure start to select and upgrade the installed engines", prev.release_id);
            upgrade_from = Some(prev.release_id.clone());
        }
        if e.id == "tap" {
            rules = TapRules::recorded(&prev, e)?;
            ensure!(shared_rules.is_none_or(|planned| planned == rules),
                "Installed TAP rules in {} differ from the verified package. Restore the files recorded in the TAP receipt before retrying.", rules.dir());
        }
        previous = prev.files;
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
    if live(root) {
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
    let empty = Inventory::new();
    let files = Publication::prepare(
        root,
        entries,
        if upgrade_from.is_some() {
            &previous
        } else {
            &empty
        },
    )?;
    ensure!(previous.keys().all(|path| files.files.contains_key(path)), "Unexpected paths in the installed {} receipt. Review the installed inventory before changing releases", e.id);
    let record = Receipt {
        release_id: v.id.clone(),
        files: files.files.clone(),
    };
    let bytes = serde_json::to_vec(&record)?;
    // Pin the entire inventory across retries, including builds that reuse an ID.
    let marker = if upgrade_from.is_some() || resuming {
        Some(Publication::prepare(root, vec![Entry::text(&bytes, &pending(e))], &empty)
            .with_context(|| format!("{} has an unfinished upgrade. Retry configure with the previously selected package", e.id))?)
    } else {
        None
    };
    let receipt = Publication::prepare(
        root,
        vec![Entry::text(bytes, &receipt_path)],
        if upgrade_from.is_some() {
            &receipt_inventory
        } else {
            &empty
        },
    )?;
    Ok(EngineInstall {
        engine: e,
        shared: shared_rules.is_some(),
        files,
        receipt,
        upgrade_from,
        release_id: v.id.clone(),
        pin: crate::release_set::pin(pkg, v)?,
        marker,
    })
}

impl EngineInstall {
    pub(crate) fn install(&self, root: &Path, config: Option<&[u8]>) -> Result<()> {
        let e = self.engine;
        let sys = sysusers_path(e);
        let tmpfiles = tmpfiles_path(e);
        if let Some(marker) = &self.marker {
            marker.commit(root)?;
        }
        if let Some(old) = &self.upgrade_from {
            println!("Upgrading {}: {} -> {}", e.id, old, self.release_id);
            if live(root) {
                checked(systemctl().args(["stop", e.unit]))?;
            }
        }
        self.files.commit(root)?;
        if live(root) {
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
                if self.shared && *name == "sentra-redis" {
                    continue;
                }
                let mut cmd = Command::new("/usr/bin/systemd-tmpfiles");
                cmd.arg("--create");
                if self.shared && *name == "sentra-cartograph" {
                    cmd.arg("--exclude-prefix=/etc/sentra/pgbackrest");
                }
                checked(cmd.arg(format!("/usr/lib/tmpfiles.d/{name}.conf")))?;
            }
            checked(systemctl().arg("daemon-reload"))?;
        }
        if let Some(data) = config {
            install_config(root, e, data)?;
        }
        self.receipt.commit(root)?;
        crate::release_set::publish_installed(root, e.id, &self.release_id, Some(&self.pin))?;
        if self.marker.is_some() {
            let marker = destination(root, &pending(e))?;
            fs::remove_file(&marker)?;
            File::open(marker.parent().unwrap())?.sync_all()?;
        }
        println!(
            "{} installed in {} ({})",
            e.id,
            crate::console::terminal::field(root.display()),
            e.unit
        );
        Ok(())
    }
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
    publish(&root, entries)?;
    if live(&root) {
        checked(systemctl().arg("daemon-reload"))?;
    }
    println!(
        "installed loopback policy and protected unit dependencies in {}",
        crate::console::terminal::field(root.display())
    );
    Ok(())
}
