use std::{env, fs, io::Write, path::Path, process::Command};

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

// Fixed order, permissions and timestamp make the embedded VSIX architecture independent.
fn package_extension(version: &str) {
    let out = Path::new(&env::var_os("OUT_DIR").unwrap()).join("sentra-up.vsix");
    let mut archive = zip::ZipWriter::new(fs::File::create(out).unwrap());
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Stored)
        .last_modified_time(zip::DateTime::default())
        .unix_permissions(0o644);
    for name in [
        "[Content_Types].xml",
        "extension.vsixmanifest",
        "package.json",
        "activity.svg",
        "extension.js",
        "workspace.js",
        "README.md",
        "LICENSE",
    ] {
        let path = if name == "LICENSE" {
            name.to_owned()
        } else {
            format!("vscode/{name}")
        };
        println!("cargo:rerun-if-changed={path}");
        let mut body = fs::read_to_string(path).unwrap();
        let dest = match name {
            "extension.vsixmanifest" => {
                body = body.replace("@VERSION@", version);
                name.to_owned()
            }
            "[Content_Types].xml" => name.to_owned(),
            _ => {
                if name == "package.json" {
                    let mut manifest: serde_json::Value = serde_json::from_str(&body).unwrap();
                    manifest["version"] = version.into();
                    body = serde_json::to_string(&manifest).unwrap();
                }
                format!("extension/{name}")
            }
        };
        archive.start_file(dest, options).unwrap();
        archive.write_all(body.as_bytes()).unwrap();
    }
    archive.finish().unwrap();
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
    package_extension(&version);
    println!("cargo:rustc-env=SENTRAUP_VERSION={version}");
}
