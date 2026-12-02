use super::terminal::{clip, Role, Terminal};
use crate::acquire::Source;
use anyhow::Result;
use rustix::{
    event::{poll, PollFd, PollFlags, Timespec},
    termios::{self, OptionalActions, Termios},
};
use std::io::{self, Write};

struct Raw(Termios);
impl Raw {
    fn enter() -> io::Result<Self> {
        let saved = termios::tcgetattr(io::stdin())?;
        let mut raw = saved.clone();
        raw.make_raw();
        raw.output_modes = saved.output_modes;
        termios::tcsetattr(io::stdin(), OptionalActions::Now, &raw)?;
        Ok(Self(saved))
    }
}
impl Drop for Raw {
    fn drop(&mut self) {
        let _ = termios::tcsetattr(io::stdin(), OptionalActions::Now, &self.0);
    }
}

fn key(timeout_ms: i64) -> io::Result<Option<u8>> {
    let input = io::stdin();
    let mut fds = [PollFd::new(&input, PollFlags::IN)];
    let timeout = Timespec {
        tv_sec: 0,
        tv_nsec: timeout_ms * 1_000_000,
    };
    match poll(&mut fds, Some(&timeout)) {
        Ok(0) | Err(rustix::io::Errno::INTR) => Ok(None),
        Err(e) => Err(e.into()),
        Ok(_) => {
            let mut byte = [0];
            let count = rustix::io::read(&input, &mut byte)?;
            Ok(Some(if count == 0 { 4 } else { byte[0] }))
        }
    }
}
pub(super) fn choose(t: Terminal) -> Result<Option<Source>> {
    let choices = [
        (
            "[1] Download a GitHub release",
            "Download the published package for your Linux architecture.",
        ),
        (
            "[2] Build from source",
            "Use a local repository or clone the missing source.",
        ),
        (
            "Return to console",
            "Return to the prompt without acquiring an engine.",
        ),
    ];
    let mut selected = 2;
    let raw = Raw::enter()?;
    println!("GET ENGINES");
    let mut last = None;
    let mut out = io::stdout().lock();
    let result = loop {
        let width = super::terminal::columns();
        if last != Some((selected, width)) {
            // Redraw only the five lines owned by this menu. Keep each line
            // shorter than the right margin to avoid automatic extra wraps.
            if last.is_some() {
                write!(out, "\r\x1b[4A")?;
            }
            let limit = width.saturating_sub(1);
            for (i, (label, _)) in choices.iter().enumerate() {
                let marker = if selected == i { "> " } else { "  " };
                let role = if selected == i {
                    Role::Accent
                } else {
                    Role::Secondary
                };
                writeln!(
                    out,
                    "\r\x1b[2K{}",
                    t.color
                        .paint(role, &clip(&format!("{marker}{label}"), limit))
                )?;
            }
            writeln!(out, "\r\x1b[2K{}", clip(choices[selected].1, limit))?;
            let keys = if t.unicode {
                "↑↓: navigate   Enter: select   Esc: cancel"
            } else {
                "Arrows: navigate   Enter: select   Esc: cancel"
            };
            write!(out, "\r\x1b[2K{}", clip(keys, limit))?;
            out.flush()?;
            last = Some((selected, width));
        }
        match key(150)? {
            Some(27) => {
                if !matches!(key(100)?, Some(b'[' | b'O')) {
                    break None;
                }
                match key(100)? {
                    Some(b'A') => selected = (selected + 2) % 3,
                    Some(b'B') => selected = (selected + 1) % 3,
                    _ => break None,
                }
            }
            Some(b'1') => break Some(Source::Release),
            Some(b'2') => break Some(Source::Source),
            Some(b'\r' | b'\n') => {
                break [Some(Source::Release), Some(Source::Source), None][selected]
            }
            Some(3 | 4) => break None,
            _ => {}
        }
    };
    writeln!(out)?;
    out.flush()?;
    drop(raw);
    Ok(result)
}
