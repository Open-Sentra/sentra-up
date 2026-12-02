use crate::{acquire, catalog::Engine, console, host, monitor, package};
use anyhow::{ensure, Context, Result};
use rustix::fs::{renameat_with, RenameFlags};
use std::{
    fs::{self, File},
    io,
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
    let all = requested == Some("all");
    if rows.is_empty() && (all || requested.is_none()) {
        println!(
            "No prepared packages in {}.",
            console::terminal::field(releases.display())
        );
        return Ok(());
    }
    let selected = if let Some(id) = requested {
        if all {
            rows.as_slice()
        } else {
            let row = rows
                .iter()
                .find(|r| r["id"].as_str() == Some(id))
                .context("Choose an exact release ID from 'packages' or use 'all'")?;
            std::slice::from_ref(row)
        }
    } else {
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
        let row = index
            .and_then(|n| rows.get(n))
            .context("Select a listed package number")?;
        std::slice::from_ref(row)
    };

    let parent = package::open_directory(&releases)?;
    let root = fd_path(&parent);
    let display_root = console::terminal::field(releases.display());
    let mut packages = Vec::with_capacity(selected.len());
    for row in selected {
        let id = row["id"].as_str().context("Missing package ID")?;
        ensure!(
            row.get("error").is_none(),
            "Unreadable package record for {}",
            console::terminal::field(id)
        );
        let path = root.join(id);
        let lock = package::open_directory(&path)?;
        let label = console::terminal::field(id);
        lock.try_lock().with_context(|| {
            format!("Package is in use: {label}. Retry after the operation completes")
        })?;
        let verified =
            package::verify(&path).with_context(|| format!("Could not verify {label}"))?;
        packages.push((verified, lock));
    }

    let prompt = if all {
        println!("Prepared packages in {display_root}:");
        for row in selected {
            println!(
                "  {}  {}",
                console::terminal::field(row["id"].as_str().unwrap_or_default()),
                console::terminal::field(row["version"].as_str().unwrap_or("unknown version"))
            );
        }
        format!(
            "Remove all {} listed workspace packages, including copies of installed releases?",
            packages.len()
        )
    } else {
        let id = console::terminal::field(&packages[0].0.id);
        format!(
            "Remove prepared package {id} ({}) at {display_root}/{id}?",
            console::terminal::field(selected[0]["version"].as_str().unwrap_or("unknown version"))
        )
    };
    if !dry_run && !yes && !acquire::yes(&prompt)? {
        println!("Removal cancelled.");
        return Ok(());
    }
    if !all {
        check_installed(&packages[0].0)?;
    }
    if dry_run {
        for (v, _) in &packages {
            println!(
                "Would remove prepared package {display_root}/{}",
                console::terminal::field(&v.id)
            );
        }
        return Ok(());
    }
    remove_verified(&releases, &parent, &packages)?;
    for (v, _) in &packages {
        println!(
            "Removed prepared package {display_root}/{}",
            console::terminal::field(&v.id)
        );
    }
    Ok(())
}

fn fd_path(dir: &File) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd()))
}

fn remove_verified(
    releases: &Path,
    parent: &File,
    packages: &[(package::Verified, File)],
) -> Result<()> {
    // Stage the reviewed set before unlinking anything. A concurrent build can publish
    // a new release without adding it to this operation.
    let scratch = tempfile::Builder::new()
        .prefix(".remove-")
        .tempdir_in(fd_path(parent))?;
    let staging = package::open_directory(scratch.path())?;
    let retained = releases.join(
        scratch
            .path()
            .file_name()
            .context("Missing staging directory name")?,
    );
    let scratch = scratch.keep();
    let staged = fd_path(&staging);
    let mut moved = 0;
    let review = (|| -> Result<()> {
        for (v, lock) in packages {
            let id = v.id.as_str();
            renameat_with(parent, id, &staging, id, RenameFlags::NOREPLACE)?;
            moved += 1;
            let path = staged.join(id);
            let before = lock.metadata()?;
            let after = fs::symlink_metadata(&path)?;
            ensure!(
                before.dev() == after.dev() && before.ino() == after.ino(),
                "The selected package directory changed: {id}"
            );
            package::verify(&path)?;
        }
        Ok(())
    })();
    if let Err(e) = review {
        let mut conflicts = Vec::new();
        for (v, _) in packages[..moved].iter().rev() {
            let id = v.id.as_str();
            if let Err(err) = renameat_with(&staging, id, parent, id, RenameFlags::NOREPLACE) {
                conflicts.push(format!("{id} ({err})"));
            }
        }
        ensure!(
            conflicts.is_empty(),
            "Packages retained in {} after staging failed: {e:#}. Could not restore {}",
            retained.display(),
            conflicts.join(", ")
        );
        fs::remove_dir(scratch)?;
        return Err(e);
    }
    for (v, _) in packages {
        fs::remove_dir_all(staged.join(&v.id)).with_context(|| {
            format!(
                "Could not finish removal. Remaining workspace packages are in {}",
                retained.display()
            )
        })?;
    }
    fs::remove_dir(scratch)?;
    Ok(())
}
