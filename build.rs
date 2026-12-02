use std::{env, path::Path, process::Command};

fn git(args: &[&str]) -> Option<String> {
    let result = Command::new("git").args(args).output().ok()?;
    result
        .status
        .success()
        .then(|| String::from_utf8_lossy(&result.stdout).trim().to_owned())
}

fn watch_git(path: &str) {
    if let Some(file) = git(&["rev-parse", "--git-path", path]) {
        println!("cargo:rerun-if-changed={file}");
    }
}

// A release line starts at its manifest version. Each later first-parent commit
// on the line increments the patch, independent of CI run order or retries.
fn commits_on_line() -> Option<u64> {
    if !Path::new(".git").exists() || git(&["rev-parse", "--is-shallow-repository"])? != "false" {
        return None;
    }
    watch_git("HEAD");
    if let Some(branch) = git(&["symbolic-ref", "-q", "HEAD"]) {
        watch_git(&branch);
    }
    let base = git(&[
        "log",
        "-1",
        "--first-parent",
        "--format=%H",
        "-G",
        r#"^version = ""#,
        "--",
        "Cargo.toml",
    ])?;
    if base.is_empty()
        || !git(&["diff", "HEAD", "-G", r#"^version = ""#, "--", "Cargo.toml"])?.is_empty()
    {
        return None;
    }
    git(&[
        "rev-list",
        "--first-parent",
        "--count",
        &format!("{base}..HEAD"),
    ])?
    .parse()
    .ok()
}

fn main() {
    println!("cargo:rerun-if-changed=Cargo.toml");
    println!("cargo:rerun-if-changed=release-ref");
    let base = env!("CARGO_PKG_VERSION");
    let version = if let Some(distance) = commits_on_line() {
        let patch = env!("CARGO_PKG_VERSION_PATCH").parse::<u64>().unwrap() + distance;
        format!(
            "{}.{}.{patch}",
            env!("CARGO_PKG_VERSION_MAJOR"),
            env!("CARGO_PKG_VERSION_MINOR")
        )
    } else {
        // git archive expands the tag decoration in a released source archive.
        include_str!("release-ref")
            .trim()
            .split(", ")
            .find_map(|r| {
                let v = r.strip_prefix("tag: v")?;
                let fields: Vec<_> = v.split('.').collect();
                (fields.len() == 3 && fields.iter().all(|s| s.parse::<u64>().is_ok())).then_some(v)
            })
            .unwrap_or(base)
            .to_owned()
    };
    println!("cargo:rustc-env=SENTRAUP_VERSION={version}");
}
