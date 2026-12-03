mod banner;
mod menu;
pub(crate) mod progress;
mod prompt;
mod registry;
mod renderer;
pub(crate) use renderer::section;
pub(crate) mod service_view;
pub(crate) mod terminal;

use crate::{acquire, catalog, checked, dispatch, github::ORG_URL, web, Cli, Cmd};
use anyhow::{ensure, Context, Result};
use clap::Parser;
use prompt::Syntax;
use registry::Registry;
use rustyline::{error::ReadlineError, history::DefaultHistory, Editor};
use std::{
    env,
    ffi::OsString,
    io::{self, IsTerminal, Write},
    path::Path,
    process::Command,
};
use terminal::{Role, Terminal};

pub fn github(url_only: bool) -> Result<()> {
    println!("{ORG_URL}");
    if !url_only
        && !Command::new("xdg-open")
            .arg(ORG_URL)
            .status()
            .is_ok_and(|s| s.success())
    {
        eprintln!("Could not open the browser. Use the address above to visit the organization.");
    }
    Ok(())
}
pub fn license(full: bool) {
    if full {
        print!("{}", include_str!("../LICENSE"));
    } else {
        println!(
            "Sentra Up · GNU General Public License v3.0 (GPL-3.0-only)\nFull text: license --full"
        );
    }
}
pub(crate) fn native(args: &[OsString], admin: bool) -> Result<()> {
    let mut command = native_command(admin, web::jobs::is_web_get())?;
    crate::activity::attach(&mut command);
    checked(command.args(args))
}
pub(crate) fn native_command(admin: bool, graphical: bool) -> Result<Command> {
    if !admin || unsafe { libc::geteuid() } == 0 {
        return Ok(Command::new(env::current_exe()?));
    }
    let installed = Path::new("/usr/local/bin/sentra-up");
    ensure!(
        installed.is_file(),
        "Install first: sudo ./target/release/sentra-up setup"
    );
    Ok(admin_program(installed, graphical))
}

pub(crate) fn admin_program(program: &Path, graphical: bool) -> Command {
    let desktop = env::var_os("DISPLAY").is_some() || env::var_os("WAYLAND_DISPLAY").is_some();
    let mut command = if graphical && desktop && Path::new("/usr/bin/pkexec").is_file() {
        let mut c = Command::new("/usr/bin/pkexec");
        c.arg("--disable-internal-agent");
        c
    } else {
        let mut c = Command::new("/usr/bin/sudo");
        if graphical {
            c.arg("-n");
        }
        c.arg("--");
        c
    };
    command.arg(program);
    command
}
pub(crate) fn elevated(cmd: &Cmd) -> bool {
    let root = match cmd {
        Cmd::Start { component } if component == "all" => return false,
        Cmd::Start { .. }
        | Cmd::Stop { .. }
        | Cmd::Status { .. }
        | Cmd::Enable { .. }
        | Cmd::Disable { .. } => return true,
        Cmd::Install {
            root, prefix: None, ..
        }
        | Cmd::InstallPolicy { root, .. }
        | Cmd::Setup { root, .. } => root,
        _ => return false,
    };
    root.canonicalize().is_ok_and(|p| p == Path::new("/"))
}
fn relaunch(exe: &Path) -> Result<()> {
    use std::os::unix::process::CommandExt;
    Err(Command::new(exe).args(env::args_os().skip(1)).exec())
        .context("Could not restart the updated console")
}

enum Action {
    Continue,
    Restart,
    Exit,
}

fn eval(
    parent: &Cli,
    line: &str,
    term: Terminal,
    registry: &Registry,
    available: &mut Option<crate::update::Release>,
) -> Result<Action> {
    let args = shell_words::split(line).context("Unclosed quote or invalid escape")?;
    let Some(first) = args.first() else {
        return Ok(Action::Continue);
    };
    if let [verb, topic] = args.as_slice() {
        match (verb.as_str(), topic.as_str()) {
            ("open", "web") => {
                web::open(parent)?;
                return Ok(Action::Continue);
            }
            ("close", "web") => {
                web::close_panel()?;
                return Ok(Action::Continue);
            }
            _ => (),
        }
    }
    if first == "help" && args.len() > 1 {
        if let Some(detail) = registry.local_help(&args[1..]) {
            println!("{detail}");
            return Ok(Action::Continue);
        }
    }
    if args.len() == 1 {
        match first.as_str() {
            "workspace" => {
                renderer::workspace(term, &acquire::source_dir(parent)?, true);
                return Ok(Action::Continue);
            }
            "links" => {
                renderer::links(term, true);
                return Ok(Action::Continue);
            }
            "menu" => return eval(parent, "get", term, registry, available),
            "clear" => return Ok(Action::Restart),
            "exit" | "quit" => return Ok(Action::Exit),
            "version" => {
                println!(
                    "sentra-up {}",
                    crate::update::display(available.as_ref()).trim_start_matches('v')
                );
                return Ok(Action::Continue);
            }
            "help" => {
                renderer::help(term, registry);
                return Ok(Action::Continue);
            }
            _ => (),
        }
    }
    let mut child = match Cli::try_parse_from(
        std::iter::once("sentraup").chain(args.iter().map(String::as_str)),
    ) {
        Ok(child) => child,
        Err(err) => {
            let rendered = err.render().to_string();
            let text = terminal::safe_lines(&rendered);
            if err.use_stderr() {
                eprint!("{text}");
            } else {
                print!("{text}");
            }
            return Ok(Action::Continue);
        }
    };
    if let Some(Cmd::Update {
        action,
        expected_version,
    }) = &child.cmd
    {
        if matches!(action, crate::update::Action::Check) {
            *available = crate::update::check()?;
            crate::update::report(available.as_ref());
        } else if let Some(exe) = crate::update::run(*action, expected_version.as_deref())? {
            relaunch(&exe)?;
        }
        return Ok(Action::Continue);
    }
    if child.source_root.is_none() {
        child.source_root = parent.source_root.clone();
    }
    if child.output_root.is_none() {
        child.output_root = parent.output_root.clone();
    }
    if let Some(Cmd::Get {
        from, component, ..
    }) = &mut child.cmd
    {
        if from.is_none()
            && term.controls
            && term.color != terminal::Color::Plain
            && cfg!(target_os = "linux")
        {
            catalog::selection(component)?;
            *from = menu::choose(term)?;
            if from.is_none() {
                return Ok(Action::Continue);
            }
        }
    }
    let label = match &child.cmd {
        Some(Cmd::Install { .. }) => Some("Package installation".to_owned()),
        Some(Cmd::Build { component, .. }) => Some(format!("Build · {component}")),
        Some(Cmd::Verify { .. }) => Some("Package integrity".to_owned()),
        Some(
            Cmd::Start { component }
            | Cmd::Stop { component }
            | Cmd::Enable { component }
            | Cmd::Disable { component }
            | Cmd::Status { component },
        ) => {
            catalog::selection(component)?;
            Some(format!("Service · {first} {component}"))
        }
        _ => None,
    };
    let execute = || -> Result<()> {
        match &child.cmd {
            Some(Cmd::Console | Cmd::Serve | Cmd::WebWorker) | None => {
                println!("The console is already open. Type help to list commands.")
            }
            Some(cmd) if elevated(cmd) || matches!(cmd, Cmd::Run { .. }) => {
                cmd.check_host()?;
                crate::activity::tracked(&child, || {
                    native(
                        &args.iter().map(OsString::from).collect::<Vec<_>>(),
                        elevated(cmd),
                    )
                })?;
            }
            _ => dispatch(&child)?,
        }
        Ok(())
    };
    if let Some(label) = label {
        progress::event(progress::State::Run, &label);
        execute().with_context(|| label.clone())?;
        progress::event(progress::State::Ok, &label);
    } else {
        execute()?;
    }
    Ok(Action::Continue)
}

fn remember_line(
    editor: &mut Editor<Syntax, DefaultHistory>,
    history: Option<&crate::activity::Journal>,
    line: &str,
) -> Result<()> {
    if line.is_empty()
        || line.len() > 4096
        || line.starts_with(char::is_whitespace)
        || matches!(line.trim(), "quit" | "exit" | "clear")
        || terminal::clean(line) != line
    {
        return Ok(());
    }
    if editor.helper().is_some_and(|h| h.remember(line)) {
        editor.add_history_entry(line)?;
        if let Some(journal) = history {
            if let Err(e) = journal.remember_command(line) {
                eprintln!(
                    "Could not save command history: {}",
                    terminal::diagnostic(&e.to_string())
                );
            }
        }
    } else if let Ok(words) = shell_words::split(line) {
        // Path-bearing commands are editable in this session. Never retain raw
        // engine arguments or answers to prompts (including web credentials).
        if let Ok(cli) = Cli::try_parse_from(std::iter::once("sentraup".to_owned()).chain(words)) {
            if cli.cmd.is_some()
                && !matches!(cli.cmd, Some(Cmd::Run { .. } | Cmd::Serve | Cmd::WebWorker))
            {
                editor.add_history_entry(line)?;
            }
        }
    }
    Ok(())
}

pub fn open(cli: &Cli) -> Result<()> {
    let term = Terminal::detect();
    let registry = std::rc::Rc::new(Registry::new());
    let mut history = None;
    let mut editor = if term.controls {
        let config = rustyline::Config::builder()
            .completion_type(rustyline::CompletionType::List)
            .build();
        let mut editor = Editor::<Syntax, DefaultHistory>::with_config(config)?;
        editor.set_helper(Some(Syntax {
            color: term.color,
            registry: registry.clone(),
        }));
        let saved = (|| -> Result<_> {
            let journal = crate::activity::Journal::open()?;
            for line in journal.console_history()? {
                if editor.helper().is_some_and(|h| h.remember(&line)) {
                    editor.add_history_entry(line)?;
                }
            }
            Ok(journal)
        })();
        match saved {
            Ok(journal) => history = Some(journal),
            Err(e) => eprintln!(
                "Command history is available for this session only: {}",
                terminal::diagnostic(&e.to_string())
            ),
        }
        Some(editor)
    } else {
        None
    };
    let auto_check = crate::update::BINARY_UPDATES_SUPPORTED
        && io::stdin().is_terminal()
        && io::stdout().is_terminal()
        && env::var_os("SENTRAUP_NO_UPDATE_CHECK").is_none();
    let mut available = if auto_check {
        crate::update::check().ok().flatten()
    } else {
        None
    };
    let mut first_open = true;
    loop {
        let term = Terminal::detect();
        renderer::opening(term, &acquire::source_dir(cli)?, available.as_ref());
        if std::mem::take(&mut first_open) {
            if let Some(release) = &available {
                let question = format!(
                    "Update to v{} now? Press Enter to keep v{} [y/N]: ",
                    release.version,
                    crate::update::CURRENT
                );
                // Read one whole line with the same editor as the main prompt, including typeahead.
                let answer = if let Some(edit) = editor.as_mut() {
                    match edit.readline(&question) {
                        Ok(line) => line,
                        Err(ReadlineError::Interrupted) => String::new(),
                        Err(ReadlineError::Eof) => return Ok(()),
                        Err(e) => return Err(e.into()),
                    }
                } else {
                    print!("{question}");
                    io::stdout().flush()?;
                    let mut line = String::new();
                    io::stdin().read_line(&mut line)?;
                    line
                };
                if matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
                    match crate::update::install(release) {
                        Ok(exe) => relaunch(&exe)?,
                        Err(e) => {
                            eprintln!("Update failed: {}", terminal::clean(&format!("{e:#}")))
                        }
                    }
                }
            }
        }
        let mut welcome = true;
        loop {
            let term = Terminal::detect();
            let line = if let Some(edit) = editor.as_mut() {
                if let Some(helper) = edit.helper_mut() {
                    helper.color = term.color;
                }
                match edit.readline(term.prompt()) {
                    Ok(line) => {
                        remember_line(edit, history.as_ref(), &line)?;
                        line
                    }
                    Err(ReadlineError::Interrupted) => continue,
                    Err(ReadlineError::Eof) => return Ok(()),
                    Err(e) => return Err(e.into()),
                }
            } else {
                if io::stdin().is_terminal() && io::stdout().is_terminal() {
                    print!("{}", term.prompt());
                    io::stdout().flush()?;
                }
                let mut line = String::new();
                if io::stdin().read_line(&mut line)? == 0 {
                    return Ok(());
                }
                line
            };
            let input = if std::mem::take(&mut welcome) {
                match line.trim() {
                    "1" => "get --from release",
                    "2" if cfg!(target_os = "linux") => "get --from source",
                    _ => &line,
                }
            } else {
                &line
            };
            match progress::observe(term, || eval(cli, input, term, &registry, &mut available)) {
                Ok(Action::Continue) => (),
                Ok(Action::Exit) => return Ok(()),
                Ok(Action::Restart) => {
                    if let Some(edit) = editor.as_mut() {
                        edit.clear_history()?;
                        if let Some(journal) = &history {
                            journal.clear_console_history()?;
                        }
                    }
                    if term.controls {
                        terminal::clear_screen()?;
                    }
                    break;
                }
                Err(e) => eprintln!(
                    "{} {}",
                    if io::stderr().is_terminal() {
                        term.color.paint(Role::Error, "[FAIL]")
                    } else {
                        "sentra-up:".into()
                    },
                    terminal::error_detail(&format!("{e:#}"))
                ),
            }
        }
    }
}
