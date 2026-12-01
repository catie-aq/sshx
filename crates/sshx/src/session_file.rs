//! Crash-safe storage of the canvas in `<session dir>/session.json`.
//!
//! The server sends a snapshot every 30 seconds and the client overwrites the
//! file each time, so a bad write or a client that starts with an empty canvas
//! would destroy the saved notes within seconds. This module guards against
//! that:
//!
//! - **Atomic writes**: the snapshot goes to `session.json.tmp`, is flushed,
//!   then renamed over `session.json`. A client killed mid-write (during an
//!   update, for instance) leaves the previous file intact.
//! - **Backups per launch**: before the first write, a non-empty
//!   `session.json` is copied to `session.json.1` (older ones shift to `.2` and
//!   `.3`), so each of the last launches can be restored by hand.
//! - **Fallback on load**: an empty, truncated or unreadable `session.json` is
//!   skipped in favour of the newest valid backup, with a warning, instead of
//!   starting a blank canvas that would then overwrite everything.
//! - **One writer per folder**: an advisory lock on `<session dir>/lock`. A
//!   second client started in the same folder restores the canvas but does not
//!   save it, so two sessions cannot overwrite each other's file.

use std::fs::{self, File};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use tracing::{debug, info, warn};

/// Filename for the session state JSON.
pub const SESSION_FILE: &str = "session.json";

/// Number of `session.json.N` backups kept.
const BACKUPS: usize = 3;

/// Owns the session file of one folder for the lifetime of a client.
pub struct SessionFile {
    dir: PathBuf,
    /// Lock on `<dir>/lock`; `None` when another client holds it (read-only).
    lock: Option<File>,
}

impl SessionFile {
    /// Open the session folder, creating it, and try to become its writer.
    pub fn open(dir: PathBuf) -> Self {
        if let Err(e) = fs::create_dir_all(&dir) {
            warn!("failed to create session dir {}: {e}", dir.display());
            return Self { dir, lock: None };
        }
        let lock = match File::create(dir.join("lock")) {
            Ok(file) => match file.try_lock() {
                Ok(()) => Some(file),
                Err(fs::TryLockError::WouldBlock) => {
                    warn!(
                        "another sshx is already saving its canvas in {}: this session \
                         restores it but will not save its own changes there",
                        dir.display()
                    );
                    None
                }
                Err(fs::TryLockError::Error(e)) => {
                    // Filesystems without locking support: keep saving.
                    warn!("could not lock {}: {e}", dir.display());
                    Some(file)
                }
            },
            Err(e) => {
                warn!("could not create lock file in {}: {e}", dir.display());
                None
            }
        };
        let store = Self { dir, lock };
        if store.lock.is_some() {
            store.rotate_backups();
        }
        store
    }

    fn path(&self, backup: usize) -> PathBuf {
        if backup == 0 {
            self.dir.join(SESSION_FILE)
        } else {
            self.dir.join(format!("{SESSION_FILE}.{backup}"))
        }
    }

    /// Read the newest valid snapshot: `session.json`, else its backups.
    pub fn load(&self) -> Option<Vec<u8>> {
        let main = self.path(0);
        let main_exists = main.exists();
        for i in 0..=BACKUPS {
            let path = self.path(i);
            let Some(data) = read_valid(&path) else {
                continue;
            };
            if i == 0 {
                info!("restoring session from {}", path.display());
            } else if main_exists {
                warn!(
                    "{} is empty or damaged; restoring the backup {} instead",
                    main.display(),
                    path.display()
                );
            } else {
                warn!("{} is missing; restoring {}", main.display(), path.display());
            }
            return Some(data);
        }
        if main_exists {
            warn!("{} is empty or damaged and no backup is valid", main.display());
        }
        None
    }

    /// Copy a non-empty `session.json` to `session.json.1`, shifting older
    /// backups. Skipped when the newest backup already holds the same content.
    fn rotate_backups(&self) {
        let main = self.path(0);
        let Some(data) = read_valid(&main) else {
            return;
        };
        if !has_content(&data) {
            return;
        }
        if fs::read(self.path(1)).is_ok_and(|prev| prev == data) {
            return;
        }
        for i in (1..BACKUPS).rev() {
            let from = self.path(i);
            if from.exists() {
                if let Err(e) = fs::rename(&from, self.path(i + 1)) {
                    warn!("failed to rotate {}: {e}", from.display());
                }
            }
        }
        if let Err(e) = write_atomic(&self.path(1), &data) {
            warn!("failed to back up {}: {e}", main.display());
        } else {
            debug!("backed up {} to {}", main.display(), self.path(1).display());
        }
    }

    /// Save a snapshot received from the server.
    pub async fn save(&self, data: Vec<u8>) {
        if self.lock.is_none() {
            return; // Another client owns this folder.
        }
        let path = self.path(0);
        let result = tokio::task::spawn_blocking({
            let path = path.clone();
            move || write_atomic(&path, &data)
        })
        .await;
        match result {
            Ok(Ok(())) => debug!("saved session snapshot to {}", path.display()),
            Ok(Err(e)) => warn!("failed to write session file: {e}"),
            Err(e) => warn!("failed to write session file: {e}"),
        }
    }
}

/// Write `data` to a temporary file next to `path`, flush it, then rename it
/// over `path`, so readers see either the old or the new file, never a mix.
fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    {
        use std::io::Write;
        let mut file = File::create(&tmp)?;
        file.write_all(data)?;
        file.sync_all()?;
    }
    fs::rename(&tmp, path)?;
    if let Some(dir) = path.parent() {
        // Persist the rename itself; not supported everywhere, so best effort.
        if let Ok(dir) = File::open(dir) {
            dir.sync_all().ok();
        }
    }
    Ok(())
}

/// Read a snapshot file if it is a JSON object.
fn read_valid(path: &Path) -> Option<Vec<u8>> {
    let data = match fs::read(path) {
        Ok(data) => data,
        Err(e) if e.kind() == ErrorKind::NotFound => return None,
        Err(e) => {
            warn!("failed to read {}: {e}", path.display());
            return None;
        }
    };
    serde_json::from_slice::<serde_json::Map<String, serde_json::Value>>(&data).ok()?;
    Some(data)
}

/// Whether a snapshot holds any note, widget or terminal.
fn has_content(data: &[u8]) -> bool {
    let Ok(map) = serde_json::from_slice::<serde_json::Map<String, serde_json::Value>>(data) else {
        return false;
    };
    ["notes", "widgets", "shells"].iter().any(|key| {
        map.get(*key)
            .and_then(|v| v.as_object())
            .is_some_and(|o| !o.is_empty())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: &[u8] = br#"{"notes":{"1":{"text":"hi"}},"widgets":{},"shells":{}}"#;
    const FULL2: &[u8] = br#"{"notes":{"2":{"text":"bye"}},"widgets":{},"shells":{}}"#;
    const EMPTY: &[u8] = br#"{"notes":{},"widgets":{},"shells":{}}"#;

    fn store(dir: &Path) -> SessionFile {
        SessionFile::open(dir.to_path_buf())
    }

    #[tokio::test]
    async fn save_then_load() {
        let tmp = tempfile::tempdir().unwrap();
        let s = store(tmp.path());
        assert_eq!(s.load(), None);
        s.save(FULL.to_vec()).await;
        assert_eq!(s.load().as_deref(), Some(FULL));
        assert!(!tmp.path().join("session.json.tmp").exists());
    }

    #[test]
    fn damaged_file_falls_back_to_backup() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join(SESSION_FILE), FULL).unwrap();
        drop(store(tmp.path())); // Launch 1: backs up FULL.
        fs::write(tmp.path().join(SESSION_FILE), b"").unwrap(); // Killed mid-write.
        let s = store(tmp.path());
        assert_eq!(s.load().as_deref(), Some(FULL));
        fs::write(tmp.path().join(SESSION_FILE), b"{\"notes\":{\"1").unwrap();
        assert_eq!(s.load().as_deref(), Some(FULL));
    }

    #[test]
    fn backups_rotate_per_launch_and_skip_duplicates() {
        let tmp = tempfile::tempdir().unwrap();
        let main = tmp.path().join(SESSION_FILE);
        fs::write(&main, FULL).unwrap();
        drop(store(tmp.path()));
        drop(store(tmp.path())); // Same content: no new backup.
        assert!(!tmp.path().join("session.json.2").exists());
        fs::write(&main, FULL2).unwrap();
        drop(store(tmp.path()));
        assert_eq!(fs::read(tmp.path().join("session.json.1")).unwrap(), FULL2);
        assert_eq!(fs::read(tmp.path().join("session.json.2")).unwrap(), FULL);
        // An empty canvas never pushes good backups out.
        fs::write(&main, EMPTY).unwrap();
        drop(store(tmp.path()));
        assert_eq!(fs::read(tmp.path().join("session.json.1")).unwrap(), FULL2);
    }

    #[tokio::test]
    async fn second_client_does_not_write() {
        let tmp = tempfile::tempdir().unwrap();
        let first = store(tmp.path());
        first.save(FULL.to_vec()).await;
        let second = store(tmp.path());
        assert_eq!(second.load().as_deref(), Some(FULL));
        second.save(EMPTY.to_vec()).await;
        assert_eq!(first.load().as_deref(), Some(FULL));
        drop(first);
        let third = store(tmp.path());
        third.save(EMPTY.to_vec()).await;
        assert_eq!(third.load().as_deref(), Some(EMPTY));
    }
}
