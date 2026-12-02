use crate::{acquire, catalog::Engine, console, host, monitor, package};
use anyhow::{ensure, Context, Result};
use rustix::fs::{renameat_with, RenameFlags};
use std::{
    fs, io,
    os::{fd::AsRawFd, unix::fs::MetadataExt},
    path::{Path, PathBuf},
    process::Stdio,
};

pub(crate) fn installed(engine: &Engine) -> Result<Option<String>> {
    let receipt = host::destination(Path::new("/"), &host::receipt(engine))?;
    match fs::read(receipt) {
        Ok(bytes) => Ok(Some(
            serde_json::from_slice::<host::Receipt>(&bytes)?.release_id,
        )),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn check_installed(v: &package::Verified) -> Result<()> {
    // Legacy packages can only be copied to a prefix or run in the foreground.
    if v.legacy {
        return Ok(());
    }
    let id = match installed(v.engine) {
        Err(e)
            if e.downcast_ref::<io::Error>()
                .is_some_and(|e| e.kind() == io::ErrorKind::PermissionDenied) =>
        {
            let mut cmd = console::native_command(true, crate::web::jobs::is_web_get())?;
            let reply = cmd
                .args(["installed-release", v.engine.id])
                .stderr(Stdio::inherit())
                .output()?;
            ensure!(
                reply.status.success(),
                "Could not verify the installed {} release. The package was kept.",
                v.engine.id
            );
            serde_json::from_slice(&reply.stdout).context("Invalid installed release response")?
        }
        result => result?,
    };
    ensure!(
        id.as_deref() != Some(&v.id),
        "Package {} is the installed {} release and must be kept.",
        v.id,
        v.engine.id
    );
    Ok(())
}

pub(super) fn run(out: &Path, requested: Option<&str>, yes: bool, dry_run: bool) -> Result<()> {
    let releases = out.join("releases");
    if let Ok(meta) = fs::symlink_metadata(&releases) {
        ensure!(meta.is_dir(), "Expected a real releases directory");
    }
    let rows = monitor::packages(out)?;
    let id = if let Some(id) = requested {
        id
    } else {
        if rows.is_empty() {
            println!(
                "No prepared packages in {}.",
                console::terminal::field(releases.display())
            );
            return Ok(());
        }
        for (index, row) in rows.iter().enumerate() {
            println!(
                "  {}. {}  {}",
                index + 1,
                console::terminal::field(row["id"].as_str().unwrap_or("")),
                console::terminal::field(row["version"].as_str().unwrap_or("unknown version"))
            );
        }
        let answer = acquire::ask("Select a package number to remove [Enter to cancel]:")?
            .unwrap_or_default();
        if answer.is_empty() {
            println!("Removal cancelled.");
            return Ok(());
        }
        let index = answer.parse::<usize>().ok().and_then(|n| n.checked_sub(1));
        index
            .and_then(|n| rows.get(n))
            .and_then(|r| r["id"].as_str())
            .context("Select a listed package number")?
    };
    let row = rows
        .iter()
        .find(|r| r["id"].as_str() == Some(id))
        .context("Choose an exact release ID from 'packages'")?;
    ensure!(
        row.get("error").is_none(),
        "Unreadable package record for {}",
        console::terminal::field(id)
    );
    let path = releases.join(id);
    let display = console::terminal::field(path.display());
    let parent = package::open_directory(&releases)?;
    let locked = package::open_directory(&path)?;
    locked
        .try_lock()
        .context("Package is in use. Retry after the operation completes")?;
    let v = package::verify(&path)?;
    let prompt = format!(
        "Remove prepared package {} ({}) at {display}?",
        console::terminal::field(id),
        console::terminal::field(row["version"].as_str().unwrap_or("unknown version"))
    );
    if !dry_run && !yes && !acquire::yes(&prompt)? {
        println!("Removal cancelled.");
        return Ok(());
    }
    check_installed(&v)?;
    if dry_run {
        println!("Would remove prepared package {display}");
        return Ok(());
    }
    // Move the selected directory out of the inventory atomically. Keep its original
    // basename so verification also checks the release ID after the move.
    let scratch = tempfile::Builder::new()
        .prefix(".remove-")
        .tempdir_in(&releases)?;
    let staging = package::open_directory(scratch.path())?;
    renameat_with(&parent, id, &staging, id, RenameFlags::NOREPLACE)?;
    let scratch = scratch.keep();
    let retained = scratch.join(id);
    let moved = PathBuf::from(format!("/proc/self/fd/{}", staging.as_raw_fd())).join(id);
    let recheck = (|| -> Result<()> {
        let before = locked.metadata()?;
        let after = fs::symlink_metadata(&moved)?;
        ensure!(
            before.dev() == after.dev() && before.ino() == after.ino(),
            "The selected package directory changed"
        );
        package::verify(&moved)?;
        Ok(())
    })();
    if let Err(e) = recheck {
        renameat_with(&staging, id, &parent, id, RenameFlags::NOREPLACE).with_context(|| {
            format!(
                "Package retained at {} after verification failed: {e:#}",
                retained.display()
            )
        })?;
        fs::remove_dir(scratch)?;
        return Err(e);
    }
    fs::remove_dir_all(&moved)
        .with_context(|| format!("Could not finish removing {}", retained.display()))?;
    fs::remove_dir(scratch)?;
    println!("Removed prepared package {display}");
    Ok(())
}
