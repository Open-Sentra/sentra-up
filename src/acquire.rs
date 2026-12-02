use crate::{
    catalog::{self, Engine},
    console::{
        self,
        progress::{self, State},
        terminal,
    },
    github::Github,
    package, Cli,
};
use anyhow::{ensure, Context, Result};
use clap::ValueEnum;
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, ValueEnum, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Release,
    Source,
}

pub fn ask(prompt: &str) -> Result<Option<String>> {
    if crate::web::jobs::is_web_get() {
        return crate::web::jobs::ask(prompt);
    }
    crate::activity::prompt("system", "prompt", prompt);
    print!("{prompt} ");
    io::stdout().flush()?;
    let mut answer = String::new();
    if io::stdin().read_line(&mut answer)? == 0 {
        return Ok(None);
    }
    crate::activity::prompt("user", "answer", answer.trim());
    Ok(Some(answer.trim().into()))
}
pub(crate) fn yes(prompt: &str) -> Result<bool> {
    loop {
        match ask(&format!("{prompt} [y/N]"))?
            .unwrap_or_default()
            .to_lowercase()
            .as_str()
        {
            "y" | "yes" => return Ok(true),
            "" | "n" | "no" => return Ok(false),
            _ => println!("Enter y for yes or n for no."),
        }
    }
}

pub fn source_dir(cli: &Cli) -> Result<PathBuf> {
    if let Some(p) = &cli.source_root {
        return Ok(std::path::absolute(p)?);
    }
    crate::workspace(cli)
}
pub fn prepare(cli: &Cli, engine: &Engine, from: Source, version: Option<&str>) -> Result<PathBuf> {
    let root = source_dir(cli)?;
    let out = std::path::absolute(
        cli.output_root
            .clone()
            .unwrap_or_else(|| root.join("sentra-up-output")),
    )?;
    let gh = Github::connect(true);
    match from {
        Source::Release => {
            ensure!(version.is_none(), "A release supplies its own version.");
            crate::activity::step("Downloading and verifying the release package.");
            gh.download(engine, &package::output_directory(&root, &out)?)
        }
        Source::Source => {
            let version = version.context("A source build requires --version.")?;
            catalog::valid_version(version)?;
            fs::create_dir_all(&root)?;
            let root = root.canonicalize()?;
            gh.clone_missing(&root, engine)?;
            package::build(&root, &out, engine, version, true)
        }
    }
}

fn sources(cli: &Cli, engines: &[&Engine], gh: &Github, out: &Path) -> Result<Vec<PathBuf>> {
    let root = source_dir(cli)?;
    fs::create_dir_all(&root)?;
    let root = root.canonicalize()?;
    for e in engines {
        crate::activity::step(&format!("Checking the {} source repository.", e.id));
        gh.clone_missing(&root, e)?;
    }
    if !yes("The source repositories are ready. Build now?")? {
        return Ok(vec![]);
    }
    let default = env!("SENTRAUP_VERSION");
    let Some(version) = ask(&format!("Package version [{default}]:"))? else {
        return Ok(vec![]);
    };
    let version = if version.is_empty() {
        default
    } else {
        &version
    };
    catalog::valid_version(version)?;
    let mut packages = Vec::new();
    for e in engines {
        let path = progress::stage(&format!("Build and verify the {} package", e.id), || {
            package::build(&root, out, e, version, true)
        })?;
        println!("Package: {}", terminal::field(path.display()));
        packages.push(path);
    }
    Ok(packages)
}
fn install(packages: &[PathBuf], root: &Path) -> Result<()> {
    if packages.is_empty() {
        return Ok(());
    }
    println!("Installation target: {}", terminal::field(root.display()));
    progress::event(State::Wait, "Waiting for installation approval");
    if !yes("Install the prepared packages?")? {
        progress::event(State::Skip, "Package installation skipped");
        return Ok(());
    }
    let live = root.canonicalize()? == Path::new("/");
    let mut selected = std::collections::BTreeMap::new();
    for pkg in packages {
        selected.insert(package::verify(pkg)?.engine.id, pkg);
    }
    for engine in catalog::ENGINES {
        let component = engine.id;
        let Some(pkg) = selected.get(component) else {
            continue;
        };
        let Some(config) = ask(&format!("{component} configuration file [Enter to use the existing configuration or provide it later]:"))? else { return Ok(()) };
        let mut args = vec![
            "install".into(),
            pkg.as_os_str().into(),
            "--root".into(),
            root.as_os_str().into(),
        ];
        if !config.is_empty() {
            let path = Path::new(&config);
            ensure!(path.is_file(), "Configuration file not found: {config}");
            args.extend(["--config".into(), path.as_os_str().into()]);
        }
        progress::stage(&format!("Install {component}"), || {
            console::native(&args, live)
        })?;
    }
    if let Some(manager) = selected.get("control-plane") {
        if yes("Also install the Control Plane loopback policy required by TAP and Physics?")? {
            console::native(
                &[
                    "install-policy".into(),
                    manager.as_os_str().into(),
                    "--root".into(),
                    root.as_os_str().into(),
                ],
                live,
            )?;
        }
    }
    Ok(())
}
pub fn describe(engines: &[&Engine], dir: &Path) {
    let missing: Vec<_> = engines
        .iter()
        .filter(|e| {
            !matches!(
                catalog::source_entry(dir, e).1,
                catalog::SourceState::Available
            )
        })
        .map(|e| e.project)
        .collect();
    if missing.is_empty() {
        println!(
            "Source repositories for the selected engines are available: {}",
            terminal::field(dir.display())
        );
    } else {
        println!(
            "Missing repositories: {}\nSource directory: {}",
            missing.join(", "),
            terminal::field(dir.display())
        );
    }
}
pub fn get(cli: &Cli, component: &str, from: Option<Source>, root: &Path) -> Result<()> {
    let engines = catalog::selection(component)?;
    let dir = source_dir(cli)?;
    describe(&engines, &dir);
    let mode = match from {
        Some(mode) => mode,
        None => loop {
            println!("  1  Download from GitHub Releases\n  2  Clone missing repositories and use local sources");
            match ask("Selection [Enter to return to the console]:")?
                .unwrap_or_default()
                .as_str()
            {
                "1" | "release" => break Source::Release,
                "2" | "source" => break Source::Source,
                "" | "0" => return Ok(()),
                _ => println!("Choose 1 or 2."),
            }
        },
    };
    let out = std::path::absolute(
        cli.output_root
            .clone()
            .unwrap_or_else(|| dir.join("sentra-up-output")),
    )?;
    let gh = Github::connect(false);
    let packages = match mode {
        Source::Source => sources(cli, &engines, &gh, &out)?,
        Source::Release => {
            let out = package::output_directory(&dir, &out)?;
            let mut packages = Vec::new();
            let mut missing = Vec::new();
            for e in engines {
                crate::activity::step(&format!("Fetching the {} release package.", e.id));
                match progress::stage(
                    &format!("Download and verify the {} release package", e.id),
                    || gh.download(e, &out),
                ) {
                    Ok(p) => {
                        println!("Verified: {}", terminal::field(p.display()));
                        packages.push(p);
                    }
                    Err(err) => {
                        eprintln!("{}: {}", e.id, terminal::diagnostic(&format!("{err:#}")));
                        progress::event(State::Warn, "A source build is available");
                        missing.push(e);
                    }
                }
            }
            if !missing.is_empty()
                && yes("Use source repositories for the engines that could not be downloaded?")?
            {
                packages.extend(sources(cli, &missing, &gh, &out)?);
            } else if packages.is_empty() {
                anyhow::bail!("No installable release was available.")
            }
            packages
        }
    };
    install(&packages, root).context("engine installation")
}
