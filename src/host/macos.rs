use super::*;

// /var is a symlink on macOS. Do not relax destination() to follow it.
pub(super) const STATE: &str = "/private/var/db/sentra-up";
pub(super) const RECEIPT: &str = "/private/var/db/sentra-up/controller.json";
pub(super) const PENDING: &str = "/private/var/db/sentra-up/controller.pending";

fn read_receipt(root: &Path, p: &Path) -> Result<(Inventory, Inventory)> {
    if !p.try_exists()? {
        return Ok((Inventory::new(), Inventory::new()));
    }
    let m = fs::symlink_metadata(p)?;
    ensure!(
        m.is_file() && m.nlink() == 1 && m.mode() & 0o7777 == 0o644,
        "invalid controller receipt: {}",
        p.display()
    );
    let bytes = fs::read(p)?;
    let digest = format!("{:x}", Sha256::digest(&bytes));
    fingerprint(root, p, 0o644, &digest)?;
    let files: Inventory = serde_json::from_slice(&bytes).context("invalid controller receipt")?;
    ensure!(
        files.len() == 2
            && files.contains_key(CLI_PATH)
            && files.iter().all(|(name, (mode, sha))| {
                sha.len() == 64
                    && sha.bytes().all(|b| b.is_ascii_hexdigit())
                    && if name == CLI_PATH {
                        *mode == 0o755
                    } else {
                        *mode == 0o644
                            && name
                                .strip_prefix("/usr/local/share/sentra-up/vscode/sentra-up-vscode-")
                                .and_then(|v| v.strip_suffix(".vsix"))
                                .is_some_and(|v| semver::Version::parse(v).is_ok())
                    }
            }),
        "invalid controller inventory: {}",
        p.display()
    );
    Ok((files, Inventory::from([(RECEIPT.into(), (0o644, digest))])))
}

// Caller holds the controller lock and has already checked the alias. Only
// destinations selected by this binary (never paths from the receipt) are written.
pub(super) fn install(root: &Path, exe: &Path, extension: Entry, upgrade: bool) -> Result<()> {
    let receipt = destination(root, RECEIPT)?;
    let pending = destination(root, PENDING)?;
    let resuming = pending.try_exists()?;
    let cli = destination(root, CLI_PATH)?;
    let (previous, receipt_inventory) = read_receipt(root, &receipt)?;
    let empty = Inventory::new();

    if let Some((mode, digest)) = previous.get(CLI_PATH) {
        if resuming {
            // Atomic replacements never leave a recorded executable missing.
            ensure!(
                cli.try_exists()?,
                "recorded controller executable is missing"
            );
        } else {
            fingerprint(root, &cli, *mode, digest)
                .context("controller differs from its receipt")?;
        }
    } else if upgrade && !resuming {
        ensure!(
            !cli.try_exists()?,
            "cannot upgrade an executable without a controller receipt"
        );
    }

    // Snapshot once so the published executable and the receipt always describe
    // the same bytes, even if a new build replaces current_exe during setup.
    let binary = Entry {
        dest: CLI_PATH.into(),
        mode: 0o755,
        data: Payload::Text(fs::read(exe)?),
    };
    let files = Publication::prepare(
        root,
        vec![extension, binary],
        if upgrade { &previous } else { &empty },
    )
    .context("macOS controller setup (use setup --upgrade for a previous installation)")?;
    let changing = previous != files.files;
    ensure!(
        upgrade || previous.is_empty() || !changing,
        "use setup --upgrade for a previous installation"
    );

    let bytes = serde_json::to_vec(&files.files)?;
    let marker = Publication::prepare(root, vec![Entry::text(&bytes, PENDING)], &empty)
        .context("unfinished controller setup; retry with the same controller build")?;
    let record = Publication::prepare(root, vec![Entry::text(bytes, RECEIPT)], &receipt_inventory)?;
    // Pin both targets before the first write. On a retry Publication accepts
    // only the recorded predecessor or this exact target for each replacement.
    if changing {
        marker.commit(root)?;
    }
    files.commit(root)?;
    record.commit(root)?;
    if changing || resuming {
        fs::remove_file(&pending)?;
        File::open(pending.parent().unwrap())?.sync_all()?;
    }
    Ok(())
}
