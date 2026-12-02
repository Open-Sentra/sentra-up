use super::*;

pub(super) type Inventory = BTreeMap<String, (u32, String)>;

pub(super) struct Publication {
    pub files: Inventory,
    writes: Vec<(Entry, Option<(u32, String)>)>,
}

impl Publication {
    /// Check the complete set before publishing any file. Only a recorded
    /// predecessor authorizes replacing a different destination.
    pub fn prepare(root: &Path, entries: Vec<Entry>, previous: &Inventory) -> Result<Self> {
        let mut files = Inventory::new();
        let mut writes = Vec::new();
        for e in entries {
            let dst = destination(root, &e.dest)?;
            let target = (e.mode, e.digest()?);
            let exists = dst.try_exists()?;
            let mut replace = None;
            if exists {
                let meta = fs::symlink_metadata(&dst)?;
                ensure!(
                    meta.is_file() && meta.nlink() == 1,
                    "existing file conflicts: {}",
                    dst.display()
                );
                let current = (meta.mode() & 0o7777, hash(&dst)?);
                if current != target {
                    ensure!(
                        previous.get(&e.dest) == Some(&current),
                        "existing file conflicts: {}",
                        dst.display()
                    );
                    replace = Some(current);
                }
            }
            files.insert(e.dest.clone(), target);
            if !exists || replace.is_some() {
                writes.push((e, replace));
            }
        }
        Ok(Self { files, writes })
    }

    pub fn commit(&self, root: &Path) -> Result<()> {
        for (entry, replace) in &self.writes {
            let dst = destination(root, &entry.dest)?;
            let parent = dst.parent().context("Missing destination directory")?;
            directories(parent, 0o755)?;
            let mut tmp = NamedTempFile::new_in(parent)?;
            match &entry.data {
                Payload::File(src) => {
                    io::copy(&mut File::open(src)?, &mut tmp)?;
                }
                Payload::Text(data) => tmp.write_all(data)?,
            }
            tmp.as_file()
                .set_permissions(fs::Permissions::from_mode(entry.mode))?;
            tmp.as_file().sync_all()?;
            if let Some((mode, digest)) = replace {
                fingerprint(root, &dst, *mode, digest)?;
                tmp.persist(&dst)?;
            } else {
                tmp.persist_noclobber(&dst)?;
            }
            File::open(parent)?.sync_all()?;
        }
        Ok(())
    }
}

pub(super) fn publish(root: &Path, entries: Vec<Entry>) -> Result<()> {
    Publication::prepare(root, entries, &Inventory::new())?.commit(root)
}
