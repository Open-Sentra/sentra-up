use std::{
    env,
    fs::{self, OpenOptions},
    io::{self, Read, Seek, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

// Each pair spells Sentra and Up. Stack the words when the terminal is narrow.
const LOGOS: [(&str, &str); 5] = [
    (
        r"  ____             _
 / ___|  ___ _ __ | |_ _ __ __ _
 \___ \ / _ \ '_ \| __| '__/ _` |
  ___) |  __/ | | | |_| | | (_| |
 |____/ \___|_| |_|\__|_|  \__,_|",
        r" _   _
| | | |_ __
| | | | '_ \
| |_| | |_) |
 \___/| .__/
      |_|",
    ),
    (
        r" #### ##### #   # ##### ####   ###
#     #     ##  #   #   #   # #   #
 ###  ####  # # #   #   ####  #####
    # #     #  ##   #   #  #  #   #
####  ##### #   #   #   #   # #   #",
        r"#   # ####
#   # #   #
#   # ####
#   # #
 ###  #",
    ),
    (
        r" __   __       ___  __    /\
|__  |__  |\ |  |  |__)  /__\
 __| |__  | \|  |  | \  /    \",
        r"      __
|  | |__)
|__| |",
    ),
    (
        r".---. .---. .   . .---. .--.    .
|     |     |\  |   |   |   )  / \
'---. |--   | \ |   |   |--'  /---\
    | |     |  \|   |   |  \  |   |
'---' '---' '   '  _|_  '   ' '   '",
        r".   . .--.
|   | |   )
|   | |--'
|   | |
'---' '",
    ),
    (
        r" ooo            o
o     oo  o o  ooo o oo  oo
 oo  o  o oo o  o  oo      o
   o ooo  o  o  o  o     ooo
ooo   oo  o  o   o o    o oo",
        r"o   o
o   o ooo
o   o o  o
o   o ooo
 ooo  o
      o",
    ),
];

fn cache_root() -> Option<PathBuf> {
    env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|p| p.join(".cache"))
        })
}

fn next_in_cycle(root: &Path) -> io::Result<usize> {
    let dir = root.join("sentra-up");
    fs::create_dir_all(&dir)?;
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(dir.join("wordmark-cycle"))?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.nlink() != 1 || meta.uid() != unsafe { libc::geteuid() } {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    file.lock()?;
    let mut seen = Vec::new();
    (&file)
        .take(LOGOS.len() as u64 + 1)
        .read_to_end(&mut seen)?;
    if seen.len() > LOGOS.len() || seen.iter().any(|&n| usize::from(n) >= LOGOS.len()) {
        seen.clear();
    }
    let new_cycle = seen.len() == LOGOS.len();
    let excluded = if new_cycle {
        &seen[seen.len() - 1..]
    } else {
        &seen
    };
    let choices: Vec<_> = (0..LOGOS.len() as u8)
        .filter(|n| !excluded.contains(n))
        .collect();
    let next = choices[fastrand::usize(..choices.len())];
    if new_cycle {
        seen.clear();
    }
    seen.push(next);
    file.rewind()?;
    file.write_all(&seen)?;
    file.set_len(seen.len() as u64)?;
    Ok(usize::from(next))
}

pub(super) fn next(width: usize) -> String {
    if width < 70 || env::var("SENTRAUP_BANNER").as_deref() == Ok("compact") {
        return "SentraUp".into();
    }
    let index = if env::var("SENTRAUP_BANNER").as_deref() == Ok("rotate") {
        cache_root()
            .and_then(|root| next_in_cycle(&root).ok())
            .unwrap_or_else(|| fastrand::usize(..LOGOS.len()))
    } else {
        0
    };
    let (name, up) = LOGOS[index];
    let name_width = name.lines().map(str::len).max().unwrap_or(0);
    let up_width = up.lines().map(str::len).max().unwrap_or(0);
    if name_width + 1 + up_width > width {
        return format!("{name}\n{up}");
    }
    let mut name_rows = name.lines();
    up.lines()
        .map(|right| {
            format!(
                "{:<name_width$} {right}",
                name_rows.next().unwrap_or_default()
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}
