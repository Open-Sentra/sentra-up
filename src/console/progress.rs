//! REPL stage events and compact progress for source acquisition.
use super::terminal::{clean, BuildOutput, Color, Role, Terminal};
use anyhow::{Context, Result};
use std::{
    cell::Cell,
    io::{self, IsTerminal, Write},
    time::{Duration, Instant},
};

thread_local! { static CURRENT: Cell<Option<Terminal>> = const { Cell::new(None) }; }
pub(super) fn observe<T>(term: Terminal, work: impl FnOnce() -> T) -> T {
    struct Reset(Option<Terminal>);
    impl Drop for Reset {
        fn drop(&mut self) {
            CURRENT.set(self.0);
        }
    }
    let _guard = Reset(CURRENT.replace(Some(term)));
    work()
}
pub(crate) fn in_console() -> bool {
    CURRENT.get().is_some()
}
fn display() -> Option<Terminal> {
    CURRENT
        .get()
        .filter(|t| t.controls && io::stderr().is_terminal())
}
pub(crate) enum State {
    Wait,
    Run,
    Ok,
    Warn,
    Fail,
    Skip,
}
pub(crate) fn event(state: State, label: &str) {
    if let Some(t) = display() {
        let (tag, role) = match state {
            State::Wait => ("[WAIT]", Role::Secondary),
            State::Run => ("[RUN ]", Role::Accent),
            State::Ok => ("[ OK ]", Role::Good),
            State::Warn => ("[WARN]", Role::Warn),
            State::Fail => ("[FAIL]", Role::Error),
            State::Skip => ("[SKIP]", Role::Secondary),
        };
        eprintln!("{} {}", t.color.paint(role, tag), clean(label));
    }
}
pub(crate) fn stage<T>(label: &str, work: impl FnOnce() -> Result<T>) -> Result<T> {
    event(State::Run, label);
    let result = work();
    event(
        if result.is_ok() {
            State::Ok
        } else {
            State::Fail
        },
        label,
    );
    result
}
fn source_terminal() -> Option<Terminal> {
    let term = CURRENT
        .get()
        .unwrap_or_else(|| Terminal::for_output(io::stderr()));
    (term.controls && io::stderr().is_terminal()).then_some(term)
}

fn heading(label: &str, term: Option<Terminal>) -> String {
    let color = term.map_or(Color::Plain, |t| t.color);
    format!("{} {}", color.paint(Role::Accent, "==>"), clean(label))
}

pub(crate) fn source_status(label: &str, active: bool) -> Result<()> {
    if crate::web::jobs::is_web_get() {
        return crate::web::jobs::source_progress(label, active);
    }
    eprintln!("{}", heading(label, source_terminal()));
    Ok(())
}

// A travelling segment shows liveness without inventing a build percentage.
fn pulse(width: usize, tick: usize, term: Terminal) -> String {
    let travel = width - 3;
    let offset = travel.abs_diff(tick % (2 * travel));
    if !term.unicode {
        return format!("[{}###{}]", " ".repeat(offset), " ".repeat(travel - offset));
    }
    format!(
        "{}{}{}",
        term.color.paint(Role::Border, &"─".repeat(offset)),
        term.color.paint(Role::Accent, "━━━"),
        term.color.paint(Role::Border, &"─".repeat(travel - offset))
    )
}

fn with_bar<T>(label: &str, work: impl FnOnce() -> T) -> T {
    let term = source_terminal();
    let title = heading(label, term);
    let width = term.map_or(0, |t| t.width.saturating_sub(label.len() + 9).min(22));
    let Some(term) = term.filter(|_| width >= 6) else {
        eprintln!("{title}");
        return work();
    };
    std::thread::scope(|scope| {
        let (stop, clock) = std::sync::mpsc::channel::<()>();
        eprint!("{title}  {}", pulse(width, 0, term));
        scope.spawn(move || {
            let mut tick = 0;
            while matches!(
                clock.recv_timeout(Duration::from_millis(110)),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout)
            ) {
                tick += 1;
                eprint!("\r{title}  {}", pulse(width, tick, term));
            }
            eprint!("\r\x1b[2K");
        });
        let result = work();
        drop(stop);
        result
    })
}

pub(crate) fn build_work<T>(
    label: &str,
    work: impl FnOnce(BuildOutput<'_>) -> Result<T>,
) -> Result<T> {
    if crate::web::jobs::is_web_get() || source_terminal().is_some() {
        source_work(label, work)
    } else {
        work(BuildOutput::Stream)
    }
}

pub(crate) fn source_work<T>(
    label: &str,
    work: impl FnOnce(BuildOutput<'_>) -> Result<T>,
) -> Result<T> {
    if crate::web::jobs::is_web_get() {
        crate::web::jobs::source_progress(label, true)?;
        return work(BuildOutput::Stream); // The web job already owns a bounded log.
    }
    let log = tempfile::Builder::new()
        .prefix("sentra-up-")
        .suffix(".log")
        .tempfile()?;
    let result = with_bar(label, || work(BuildOutput::Log(log.as_file())));
    match result {
        Err(err) if log.as_file().metadata().is_ok_and(|m| m.len() != 0) => match log.keep() {
            Ok((_, path)) => Err(err.context(format!("{label} failed. Log: {}", path.display()))),
            Err(keep) => Err(err.context(format!("{label} failed (could not keep log: {keep})"))),
        },
        result => result.with_context(|| label.to_owned()),
    }
}

pub(crate) struct Transfer<'a, W> {
    writer: &'a mut W,
    total: Option<u64>,
    done: u64,
    last: Instant,
    reported: u64,
}
impl<'a, W> Transfer<'a, W> {
    pub fn new(writer: &'a mut W, total: Option<u64>) -> Self {
        Self {
            writer,
            total,
            done: 0,
            last: Instant::now(),
            reported: 0,
        }
    }
    fn report(&mut self) {
        if self.done != self.reported && display().is_some() {
            event(State::Run, &measurement(self.done, self.total));
            self.reported = self.done;
            self.last = Instant::now();
        }
    }
    pub fn finish(&mut self) {
        self.report();
    }
}
fn measurement(done: u64, total: Option<u64>) -> String {
    match total.filter(|n| *n != 0 && done <= *n) {
        Some(n) => {
            let percent = u128::from(done) * 100 / u128::from(n);
            if display().is_some_and(|t| t.width >= 70) {
                let cells = (percent / 5) as usize;
                format!(
                    "Download  [{}{}] {percent}%  {done}/{n} bytes",
                    "=".repeat(cells),
                    "-".repeat(20 - cells)
                )
            } else {
                format!("Download  {percent}%  ({done}/{n} bytes)")
            }
        }
        None => format!("Download  {done} bytes received"),
    }
}
impl<W: Write> Write for Transfer<'_, W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.writer.write(buf)?;
        self.done = self.done.saturating_add(n as u64);
        if self.last.elapsed() >= Duration::from_millis(500) {
            self.report();
        }
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.writer.flush()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn real_measurements() {
        assert!(measurement(1, Some(2)).contains("50%"));
        for t in [None, Some(0), Some(1)] {
            assert!(!measurement(2, t).contains('%'));
        }
        assert!(measurement(u64::MAX, Some(u64::MAX)).contains("100%"));
    }
}
