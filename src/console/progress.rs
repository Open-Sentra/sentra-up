//! Presentation observer scoped to an interactive REPL dispatch. Ordinary CLI,
//! Web jobs, child prompts and machine-readable stdout keep their own streams.
use super::terminal::{clean, Role, Terminal};
use anyhow::Result;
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
