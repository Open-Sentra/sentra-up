use crate::{Cli, Cmd};
use anyhow::{ensure, Context, Result};
use rusqlite::{params, Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    cell::RefCell,
    env,
    ffi::OsString,
    fs,
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}
#[derive(Clone)]
pub struct Journal(Arc<Mutex<Connection>>);
#[derive(Clone)]
pub struct Operation {
    pub id: i64,
    journal: Journal,
    owner: bool,
}
#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub struct Filter {
    pub actor: String,
    pub before: Option<i64>,
    pub operation: Option<i64>,
}
#[derive(Serialize)]
pub struct Event {
    pub id: i64,
    pub operation_id: i64,
    pub time: i64,
    pub actor: String,
    pub channel: String,
    pub user: String,
    pub operation: String,
    pub target: String,
    pub kind: String,
    pub detail: String,
}
#[derive(Serialize)]
pub struct Summary {
    pub id: i64,
    pub started: i64,
    pub ended: Option<i64>,
    pub channel: String,
    pub user: String,
    pub operation: String,
    pub target: String,
    pub status: String,
    pub inputs: Value,
}

#[cfg(not(target_os = "macos"))]
fn process_key(pid: u32) -> Option<String> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let start = stat.rsplit_once(") ")?.1.split_whitespace().nth(19)?;
    Some(format!(
        "{}:{start}",
        fs::read_to_string("/proc/sys/kernel/random/boot_id")
            .ok()?
            .trim()
    ))
}
#[cfg(target_os = "macos")]
fn process_key(pid: u32) -> Option<String> {
    let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::uninit();
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as i32;
    // libproc initializes the structure only on a full-length return.
    let n = unsafe {
        libc::proc_pidinfo(
            pid.try_into().ok()?,
            libc::PROC_PIDTBSDINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    if n != size {
        return None;
    }
    let info = unsafe { info.assume_init() };
    Some(format!(
        "{}:{}",
        info.pbi_start_tvsec, info.pbi_start_tvusec
    ))
}

fn owner_gone(pid: u32, recorded: Option<&str>) -> bool {
    let Ok(native_pid) = i32::try_from(pid) else {
        return true;
    };
    if native_pid <= 0 {
        return true;
    }
    if let (Some(recorded), Some(current)) = (recorded, process_key(pid)) {
        return recorded != current;
    }
    // Old journals may lack a start time. Only reap those rows if the PID
    // is gone. A running process can also be inaccessible to the caller.
    unsafe {
        libc::kill(native_pid, 0) == -1
            && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
    }
}
fn state_root(uid: libc::uid_t, var: impl Fn(&'static str) -> Option<OsString>) -> Result<PathBuf> {
    // Privileged invocations must never follow an operator-controlled state path.
    if uid == 0 {
        return Ok(PathBuf::from(if cfg!(target_os = "macos") {
            "/private/var/root/Library/Application Support"
        } else {
            "/root/.local/state"
        }));
    }
    let absolute = |key| var(key).map(PathBuf::from).filter(|p| p.is_absolute());
    absolute("XDG_STATE_HOME")
        .or_else(|| absolute("HOME").map(|p| p.join(".local/state")))
        .context("Could not locate the user state directory for history.")
}
pub(crate) fn state_directory() -> Result<PathBuf> {
    let uid = unsafe { libc::geteuid() };
    let root = state_root(uid, env::var_os)?;
    if cfg!(target_os = "macos") && uid == 0 {
        for ancestor in root.ancestors() {
            crate::host::trusted(Path::new("/"), ancestor)?;
        }
    }
    let dir = root.join("sentra-up");
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    let meta = fs::symlink_metadata(&dir)?;
    ensure!(
        meta.is_dir() && meta.uid() == uid && meta.mode() & 0o077 == 0,
        "Only the current user may access the history directory: {}",
        dir.display()
    );
    Ok(dir)
}
impl Journal {
    pub fn open() -> Result<Self> {
        let dir = state_directory()?;
        let db = Connection::open_with_flags(
            dir.join("activity.sqlite3"),
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        db.busy_timeout(Duration::from_secs(5))?;
        db.execute_batch("PRAGMA foreign_keys=ON;
          CREATE TABLE IF NOT EXISTS operations(id INTEGER PRIMARY KEY, started INTEGER NOT NULL, ended INTEGER, channel TEXT NOT NULL,user TEXT NOT NULL,operation TEXT NOT NULL,target TEXT NOT NULL,status TEXT NOT NULL,inputs TEXT NOT NULL,pid INTEGER NOT NULL,process_key TEXT);
          CREATE TABLE IF NOT EXISTS events(id INTEGER PRIMARY KEY,op INTEGER NOT NULL REFERENCES operations(id),time INTEGER NOT NULL,actor TEXT NOT NULL,kind TEXT NOT NULL,detail TEXT NOT NULL);
          CREATE TABLE IF NOT EXISTS console_history(id INTEGER PRIMARY KEY, line TEXT NOT NULL);
          CREATE INDEX IF NOT EXISTS event_op ON events(op,id);
          CREATE INDEX IF NOT EXISTS operation_status ON operations(status);")?;
        let journal = Self(Arc::new(Mutex::new(db)));
        journal.recover()?;
        Ok(journal)
    }
    pub fn console_history(&self) -> Result<Vec<String>> {
        let db = self.0.lock().unwrap();
        let mut stmt = db.prepare("SELECT line FROM console_history ORDER BY id")?;
        let lines = stmt.query_map([], |r| r.get(0))?;
        Ok(lines.collect::<rusqlite::Result<_>>()?)
    }

    pub fn remember_command(&self, line: &str) -> Result<()> {
        let mut db = self.0.lock().unwrap();
        let tx = db.transaction()?;
        tx.execute(
            "INSERT INTO console_history(line) SELECT ?1 WHERE ?1 IS NOT
            (SELECT line FROM console_history ORDER BY id DESC LIMIT 1)",
            [line],
        )?;
        tx.execute(
            "DELETE FROM console_history WHERE id <=
            (SELECT id FROM console_history ORDER BY id DESC LIMIT 1 OFFSET 100)",
            [],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn clear_console_history(&self) -> Result<()> {
        self.0
            .lock()
            .unwrap()
            .execute("DELETE FROM console_history", [])?;
        Ok(())
    }
    fn recover(&self) -> Result<()> {
        let mut db = self.0.lock().unwrap();
        let stale = {
            let mut stmt = db.prepare(
                "SELECT id,pid,process_key FROM operations
                 WHERE status='running'",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, u32>(1)?,
                    r.get::<_, Option<String>>(2)?,
                ))
            })?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        for (id, pid, key) in stale {
            if owner_gone(pid, key.as_deref()) {
                // Re-check inside the transaction before recording an interrupted owner.
                let tx = db.transaction()?;
                let updated=tx.execute(
                    "UPDATE operations SET status='interrupted',ended=? WHERE id=? AND status='running'",
                    params![now(),id],
                )?;
                if updated == 1 {
                    insert_event(
                        &tx,
                        id,
                        "system",
                        "interrupted",
                        "The process tracking the operation has exited.",
                    )?;
                }
                tx.commit()?;
            }
        }
        Ok(())
    }
    pub fn begin(&self, channel: &str, user: &str, cmd: &Cmd) -> Result<Operation> {
        let value = serde_json::to_value(cmd)?;
        let (name, inputs) = value
            .as_object()
            .and_then(|o| o.iter().next())
            .context("Operation details are unavailable.")?;
        let target = inputs
            .get("component")
            .or_else(|| inputs.get("package"))
            .or_else(|| inputs.get("root"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let pid = std::process::id();
        let mut db = self.0.lock().unwrap();
        let tx = db.transaction()?;
        tx.execute("INSERT INTO operations(started,channel,user,operation,target,status,inputs,pid,process_key) VALUES(?,?,?,?,?,'running',?,?,?)",
            params![now(),channel,user,name,target,inputs.to_string(),pid,process_key(pid)])?;
        let id = tx.last_insert_rowid();
        insert_event(&tx, id, "user", "request", &inputs.to_string())?;
        insert_event(&tx, id, "system", "started", "Operation in progress.")?;
        tx.commit()?;
        Ok(Operation {
            id,
            journal: self.clone(),
            owner: true,
        })
    }
    pub fn operations(&self, id: Option<i64>, before: Option<i64>) -> Result<Vec<Summary>> {
        self.recover()?;
        let db = self.0.lock().unwrap();
        let mut s = db.prepare(
            "SELECT id,started,ended,channel,user,operation,target,status,inputs
           FROM operations WHERE (?1 IS NULL OR id=?1) AND (?2 IS NULL OR id<?2)
           ORDER BY id DESC LIMIT 50",
        )?;
        let rows = s.query_map(params![id, before], |r| {
            Ok(Summary {
                id: r.get(0)?,
                started: r.get(1)?,
                ended: r.get(2)?,
                channel: r.get(3)?,
                user: r.get(4)?,
                operation: r.get(5)?,
                target: r.get(6)?,
                status: r.get(7)?,
                inputs: serde_json::from_str(&r.get::<_, String>(8)?).unwrap_or(Value::Null),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
    pub fn events(&self, f: &Filter, all: bool) -> Result<Vec<Event>> {
        ensure!(
            matches!(f.actor.as_str(), "" | "user" | "system"),
            "Source must be user or system."
        );
        let db = self.0.lock().unwrap();
        let mut s = db.prepare(
            "SELECT e.id,o.id,e.time,e.actor,o.channel,o.user,o.operation,o.target,e.kind,e.detail
            FROM events e JOIN operations o ON e.op=o.id
            WHERE (?1='' OR e.actor=?1) AND (?2 IS NULL OR o.id=?2) AND (?3 IS NULL OR e.id<?3)
            ORDER BY e.id DESC LIMIT ?4",
        )?;
        let rows = s.query_map(
            params![f.actor, f.operation, f.before, if all { -1 } else { 100 }],
            |r| {
                Ok(Event {
                    id: r.get(0)?,
                    operation_id: r.get(1)?,
                    time: r.get(2)?,
                    actor: r.get(3)?,
                    channel: r.get(4)?,
                    user: r.get(5)?,
                    operation: r.get(6)?,
                    target: r.get(7)?,
                    kind: r.get(8)?,
                    detail: r.get(9)?,
                })
            },
        )?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}
fn insert_event(db: &Connection, id: i64, actor: &str, kind: &str, detail: &str) -> Result<()> {
    db.execute(
        "INSERT INTO events(op,time,actor,kind,detail) VALUES(?,?,?,?,?)",
        params![id, now(), actor, kind, detail],
    )?;
    Ok(())
}
impl Operation {
    pub fn event(&self, actor: &str, kind: &str, detail: &str) {
        if let Err(e) = insert_event(
            &self.journal.0.lock().unwrap(),
            self.id,
            actor,
            kind,
            detail,
        ) {
            eprintln!("Activity log: {e}");
        }
    }
    pub fn finish(&self, status: &str) {
        let result = (|| -> Result<()> {
            let mut db = self.journal.0.lock().unwrap();
            let tx = db.transaction()?;
            tx.execute(
                "UPDATE operations SET ended=?,status=? WHERE id=?",
                params![now(), status, self.id],
            )?;
            insert_event(&tx, self.id, "system", status, "")?;
            tx.commit()?;
            Ok(())
        })();
        if let Err(e) = result {
            eprintln!("Activity log: {e}");
        }
    }
    pub fn attach(&self, command: &mut Command) {
        command.env(
            "_SENTRA_UP_OPERATION",
            format!("{}:{}", unsafe { libc::geteuid() }, self.id),
        );
    }
}
thread_local! { static CURRENT:RefCell<Option<Operation>>=const{RefCell::new(None)}; }
pub fn step(detail: &str) {
    CURRENT.with_borrow(|op| {
        if let Some(op) = op {
            op.event("system", "step", detail)
        }
    })
}
pub fn prompt(actor: &str, kind: &str, detail: &str) {
    CURRENT.with_borrow(|op| {
        if let Some(op) = op {
            op.event(actor, kind, detail)
        }
    })
}
pub fn attach(command: &mut Command) {
    CURRENT.with_borrow(|op| {
        if let Some(op) = op {
            op.attach(command)
        }
    })
}
pub fn delegated() {
    CURRENT.with_borrow(|op| {
        if let Some(op) = op.as_ref().filter(|o| o.owner) {
            op.finish("delegated")
        }
    })
}
pub fn tracked(cli: &Cli, f: impl FnOnce() -> Result<()>) -> Result<()> {
    let Some(cmd) = &cli.cmd else { return f() };
    if !cmd.tracked() {
        return f();
    }
    let operation = (|| -> Result<_> {
        let journal = Journal::open()?;
        if let Some((uid, id)) = env::var("_SENTRA_UP_OPERATION").ok().and_then(|x| {
            let (a, b) = x.split_once(':')?;
            Some((a.parse::<u32>().ok()?, b.parse::<i64>().ok()?))
        }) {
            if uid == unsafe { libc::geteuid() }
                && journal
                    .operations(Some(id), None)?
                    .first()
                    .is_some_and(|r| r.status == "running")
            {
                return Ok(Operation {
                    id,
                    journal,
                    owner: false,
                });
            }
        }
        journal.begin(
            if crate::vscode::client() {
                "vscode"
            } else if env::var_os("SENTRAUP_CLIENT").as_deref() == Some(std::ffi::OsStr::new("zed"))
            {
                "zed"
            } else {
                "cli"
            },
            &env::var("USER").unwrap_or_else(|_| unsafe { libc::getuid() }.to_string()),
            cmd,
        )
    })();
    let op = match operation {
        Ok(op) => op,
        Err(e) => {
            eprintln!("Could not save history: {e}");
            return f();
        }
    };
    let old = CURRENT.replace(Some(op.clone()));
    let result = f();
    CURRENT.replace(old);
    if op.owner {
        op.finish(if result.is_ok() { "done" } else { "failed" });
    }
    result
}
pub fn export(rows: &[Event], format: &str) -> Result<String> {
    if format == "json" {
        return Ok(serde_json::to_string_pretty(rows)?);
    }
    ensure!(format == "csv", "Format must be csv or json.");
    let mut out = String::from(
        "event_id,operation_id,time_unix_ms,actor,channel,user,operation,target,event,detail\r\n",
    );
    for r in rows {
        let values = [
            r.id.to_string(),
            r.operation_id.to_string(),
            r.time.to_string(),
            r.actor.clone(),
            r.channel.clone(),
            r.user.clone(),
            r.operation.clone(),
            r.target.clone(),
            r.kind.clone(),
            r.detail.clone(),
        ];
        let cells = values
            .iter()
            .map(|v| {
                let prefix = if v.trim_start().starts_with(['=', '+', '-', '@'])
                    || v.starts_with(['\r', '\n', '\t'])
                {
                    "'"
                } else {
                    ""
                };
                format!("\"{prefix}{}\"", v.replace('"', "\"\""))
            })
            .collect::<Vec<_>>();
        out.push_str(&cells.join(","));
        out.push_str("\r\n");
    }
    Ok(out)
}
pub fn write_export(data: &str, path: Option<&Path>) -> Result<()> {
    use std::io::Write;
    if let Some(path) = path {
        let dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        tmp.write_all(data.as_bytes())?;
        tmp.persist_noclobber(path)?;
    } else {
        println!("{}", crate::console::terminal::document(data));
    }
    Ok(())
}
pub fn detail(db: &Journal, id: i64) -> Result<Value> {
    let op = db
        .operations(Some(id), None)?
        .pop()
        .context("Operation not found.")?;
    Ok(
        json!({"operation":op,"events":db.events(&Filter{operation:Some(id),..Default::default()},true)?}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_history_ignores_environment() {
        let root = state_root(0, |key| panic!("root must not read {key}")).unwrap();
        #[cfg(target_os = "macos")]
        assert_eq!(
            root,
            Path::new("/private/var/root/Library/Application Support")
        );
        #[cfg(not(target_os = "macos"))]
        assert_eq!(root, Path::new("/root/.local/state"));
    }

    #[test]
    fn user_history_keeps_existing_paths() {
        let resolve = |xdg: &str, home: &str| {
            state_root(501, |key| match key {
                "XDG_STATE_HOME" => Some(xdg.into()),
                "HOME" => Some(home.into()),
                _ => None,
            })
        };
        assert_eq!(
            resolve("/state", "/home/user").unwrap(),
            Path::new("/state")
        );
        assert_eq!(
            resolve("relative", "/home/user").unwrap(),
            Path::new("/home/user/.local/state")
        );
        assert!(resolve("relative", "relative").is_err());
    }
}
