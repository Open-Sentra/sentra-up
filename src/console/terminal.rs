use std::{
    borrow::Cow,
    env,
    io::{self, IsTerminal, Write},
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Color {
    Plain,
    Basic,
    Indexed,
    True,
}
#[derive(Clone, Copy)]
pub(crate) struct Terminal {
    pub color: Color,
    pub controls: bool,
    pub links: bool,
    pub unicode: bool,
    pub width: usize,
}

pub(super) fn columns() -> usize {
    output_columns(io::stdout())
}
fn output_columns(output: impl std::os::fd::AsFd) -> usize {
    rustix::termios::tcgetwinsize(output)
        .ok()
        .map(|w| usize::from(w.ws_col))
        .filter(|w| *w > 0)
        .unwrap_or(80)
}
impl Terminal {
    pub fn interactive() -> Option<Self> {
        let term = Self::detect();
        term.controls.then_some(term)
    }
    pub fn detect() -> Self {
        Self::for_output(io::stdout())
    }
    pub fn for_output(output: impl std::os::fd::AsFd + IsTerminal) -> Self {
        let term = env::var("TERM").unwrap_or_default();
        let controls = io::stdin().is_terminal() && output.is_terminal() && term != "dumb";
        let mode = |key: &str| env::var(key).unwrap_or_default().to_ascii_lowercase();
        let width = output_columns(output);
        let locale = ["LC_ALL", "LC_CTYPE", "LANG"]
            .iter()
            .map(|key| mode(key))
            .find(|v| !v.is_empty())
            .unwrap_or_default();
        let unicode = match mode("SENTRAUP_UNICODE").as_str() {
            "always" => true,
            "never" => false,
            _ => locale.contains("utf-8") || locale.contains("utf8"),
        };
        let light = mode("COLORFGBG")
            .rsplit(';')
            .next()
            .and_then(|n| n.parse::<u8>().ok())
            .is_some_and(|n| (7..=15).contains(&n) && n != 8);
        let color = if !controls
            || width < 40
            || env::var_os("NO_COLOR").is_some()
            || mode("SENTRAUP_COLOR") == "never"
        {
            Color::Plain
        } else if light {
            Color::Basic
        } else if matches!(mode("COLORTERM").as_str(), "truecolor" | "24bit")
            || term.ends_with("-direct")
        {
            Color::True
        } else if term.contains("256color") {
            Color::Indexed
        } else if !term.is_empty() || mode("SENTRAUP_COLOR") == "always" {
            Color::Basic
        } else {
            Color::Plain
        };
        let remote = ["SSH_TTY", "SSH_CONNECTION", "TMUX", "STY"]
            .iter()
            .any(|k| env::var_os(k).is_some())
            || term.starts_with("tmux")
            || term.starts_with("screen");
        let known = matches!(
            mode("TERM_PROGRAM").as_str(),
            "iterm.app" | "wezterm" | "vscode" | "ghostty"
        ) || term == "xterm-kitty"
            || mode("VTE_VERSION").parse::<u32>().is_ok_and(|v| v >= 5000);
        let links = color != Color::Plain
            && match mode("SENTRAUP_HYPERLINKS").as_str() {
                "always" => true,
                "never" => false,
                _ => known && !remote,
            };
        Self {
            color,
            controls,
            links,
            unicode,
            width,
        }
    }
    pub fn prompt(self) -> &'static str {
        if self.unicode && self.width >= 40 {
            "sentraup › "
        } else {
            "sentraup > "
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Role {
    Brand,
    Accent,
    Secondary,
    Border,
    Good,
    Warn,
    Error,
}
impl Color {
    pub fn paint(self, role: Role, text: &str) -> String {
        let (rgb, index, basic) = match role {
            Role::Brand => ("204;213;223", 252, "1"),
            Role::Accent => ("140;169;205", 110, "34"),
            Role::Secondary => ("142;154;168", 247, "39"),
            Role::Border => ("52;61;71", 239, "90"),
            Role::Good => ("133;184;155", 108, "32"),
            Role::Warn => ("201;171;114", 179, "33"),
            Role::Error => ("206;123;123", 174, "31"),
        };
        let sgr = match self {
            Color::Plain => return text.to_owned(),
            Color::Basic => basic.to_owned(),
            Color::Indexed => format!("38;5;{index}"),
            Color::True => format!("38;2;{rgb}"),
        };
        format!("\x1b[{sgr}m{text}\x1b[0m")
    }
}

fn unsafe_char(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

pub(crate) fn clean(text: &str) -> Cow<'_, str> {
    if !text.chars().any(unsafe_char) {
        return Cow::Borrowed(text);
    }
    let mut safe = String::new();
    for c in text.chars() {
        if unsafe_char(c) {
            safe.extend(c.escape_default());
        } else {
            safe.push(c);
        }
    }
    Cow::Owned(safe)
}

// Keep exact output for scripts and escape untrusted fields on a terminal.
pub(crate) fn field(value: impl std::fmt::Display) -> String {
    let text = value.to_string();
    if io::stdout().is_terminal() || super::progress::in_console() {
        clean(&text).into_owned()
    } else {
        text
    }
}
// Preserve JSON layout and represent terminal-active Unicode as JSON escapes.
pub(crate) fn document(text: &str) -> Cow<'_, str> {
    if (!io::stdout().is_terminal() && !super::progress::in_console())
        || !text
            .chars()
            .any(|c| c != '\n' && c != '\t' && unsafe_char(c))
    {
        return Cow::Borrowed(text);
    }
    let mut out = String::new();
    for c in text.chars() {
        if c != '\n' && c != '\t' && unsafe_char(c) {
            use std::fmt::Write;
            let _ = write!(out, "\\u{:04x}", c as u32);
        } else {
            out.push(c);
        }
    }
    Cow::Owned(out)
}
pub(crate) fn safe_lines(text: &str) -> String {
    text.split('\n')
        .map(|s| clean(s))
        .collect::<Vec<_>>()
        .join("\n")
}
pub(super) fn clip(s: &str, width: usize) -> String {
    if s.width() <= width {
        return s.to_owned();
    }
    let mut used = 0;
    let mut out: String = s
        .chars()
        .take_while(|c| {
            used += c.width().unwrap_or(0);
            used < width
        })
        .collect();
    if width > 0 {
        out.push('~');
    }
    out
}
pub(super) fn clear_screen() -> io::Result<()> {
    let mut out = io::stdout().lock();
    out.write_all(b"\x1b[2J\x1b[3J\x1b[H")?;
    out.flush()
}

pub(crate) fn diagnostic(text: &str) -> String {
    if io::stderr().is_terminal() || super::progress::in_console() {
        clean(text).into_owned()
    } else {
        text.to_owned()
    }
}

pub(crate) fn error_detail(text: &str) -> String {
    if io::stderr().is_terminal() || super::progress::in_console() {
        safe_lines(text).replace('\n', "\n  ")
    } else {
        text.to_owned()
    }
}

// Git, Cargo and HTTP transport diagnostics can contain paths or remote text.
// Forward bounded chunks without interpreting control sequences. Never use
// this adapter for sudo, password input or an explicitly launched engine.
pub(crate) fn tool_log(reader: impl io::Read, mut output: impl Write) -> io::Result<()> {
    use io::{BufRead, BufReader, Read};
    let mut input = BufReader::new(reader);
    let mut bytes = Vec::new();
    loop {
        bytes.clear();
        if (&mut input).take(8192).read_until(b'\n', &mut bytes)? == 0 {
            return Ok(());
        }
        let newline = bytes.last() == Some(&b'\n');
        if newline {
            bytes.pop();
        }
        let safe = clean(&String::from_utf8_lossy(&bytes)).into_owned();
        output.write_all(safe.as_bytes())?;
        if newline {
            output.write_all(b"\n")?;
        }
    }
}
/// Interactive builds capture both streams in one private diagnostic file.
#[derive(Clone, Copy)]
pub(crate) enum BuildOutput<'a> {
    Stream,
    Log(&'a std::fs::File),
}
impl BuildOutput<'_> {
    pub fn note(self, message: std::fmt::Arguments<'_>, stderr: bool) -> io::Result<()> {
        match self {
            Self::Log(mut file) => writeln!(file, "{message}"),
            Self::Stream if stderr => writeln!(io::stderr(), "{message}"),
            Self::Stream => writeln!(io::stdout(), "{message}"),
        }
    }
    pub fn run(
        self,
        cmd: &mut std::process::Command,
        stdout_to_stderr: bool,
    ) -> anyhow::Result<()> {
        match self {
            Self::Log(file) => {
                crate::checked(cmd.stdout(file.try_clone()?).stderr(file.try_clone()?))
            }
            Self::Stream => build_tool(cmd, stdout_to_stderr),
        }
    }
}
pub(crate) fn build_tool(
    cmd: &mut std::process::Command,
    stdout_to_stderr: bool,
) -> anyhow::Result<()> {
    use std::process::Stdio;
    let console = super::progress::in_console();
    let protect_err = console || io::stderr().is_terminal();
    let protect_out = if stdout_to_stderr {
        protect_err
    } else {
        console || io::stdout().is_terminal()
    };
    if !protect_out && !protect_err {
        return crate::checked(cmd);
    }
    if protect_out {
        cmd.stdout(Stdio::piped());
    }
    if protect_err {
        cmd.stderr(Stdio::piped());
    }
    let mut child = cmd.spawn()?;
    std::thread::scope(|scope| -> anyhow::Result<()> {
        let other = child
            .stderr
            .take()
            .map(|pipe| scope.spawn(move || tool_log(pipe, io::stderr())));
        let result = child.stdout.take().map(|pipe| {
            if stdout_to_stderr {
                tool_log(pipe, io::stderr())
            } else {
                tool_log(pipe, io::stdout())
            }
        });
        let status = child.wait()?;
        if let Some(other) = other {
            other
                .join()
                .map_err(|_| anyhow::anyhow!("Could not read process output"))??;
        }
        result.transpose()?;
        anyhow::ensure!(status.success(), "{:?}: {status}", cmd.get_program());
        Ok(())
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn safe_spans_and_cells() {
        assert_eq!(Color::Plain.paint(Role::Warn, "warning"), "warning");
        assert!(Color::True.paint(Role::Good, "OK").ends_with("\x1b[0m"));
        assert_eq!(clip("📦📦📦", 4), "📦~");
        assert!(!clean("a\x1b]8;;test\x07\u{9b}\n")
            .chars()
            .any(char::is_control));
    }
}
