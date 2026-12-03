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
//! - **One owner per folder**: an advisory lock on `<session dir>/lock`. A
//!   second client started in the same folder restores the canvas but does not
//!   save it, and gets a link of its own, so two sessions cannot overwrite each
//!   other's file or take each other's link.
//!
//! The owner also keeps the session's link in `link.json` (mode 0600: it holds
//! the encryption key), so a restarted client comes back under the same URL.
//! The folder gets a `.gitignore` of `*`, so neither file is committed by
//! accident when sshx runs at the root of a repository.

use std::fs::{self, File};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tracing::{debug, info, warn};

/// Filename for the session state JSON.
pub const SESSION_FILE: &str = "session.json";

/// Filename for the session's link (name, token, key), kept so that a restarted
/// client comes back under the same URL. Deleting it (`sshx --new-link`) gives a
/// new one.
pub const LINK_FILE: &str = "link.json";

/// Lock file making one client the owner of the folder.
const LOCK_FILE: &str = "lock";

/// What a client needs to come back under the same link: the session name and
/// the token the server signed for it, and the key in the URL fragment, which
/// the server never sees.
#[derive(Serialize, Deserialize)]
pub struct SavedLink {
    /// Server the session lives on: a link is not reused on another one.
    pub server: String,
    /// Session name, the last part of the URL path.
    pub name: String,
    /// HMAC of the name signed by the server, proof of ownership.
    pub token: String,
    /// Encryption key, the URL fragment.
    pub key: String,
    /// Write password, with `--enable-readers`.
    #[serde(default)]
    pub write_password: Option<String>,
}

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
        ignore_in_git(&dir);
        let lock = match File::create(dir.join(LOCK_FILE)) {
            Ok(file) => match file.try_lock() {
                Ok(()) => Some(file),
                Err(fs::TryLockError::WouldBlock) => {
                    warn!(
                        "another sshx is already running in {}: this session gets a link \
                         of its own and restores the canvas, but will not save it there",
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

    /// Whether this client owns the folder: it saves the canvas and the link.
    pub fn is_owner(&self) -> bool {
        self.lock.is_some()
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
        if let Err(e) = write_atomic(&self.path(1), &data, false) {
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
            move || write_atomic(&path, &data, false)
        })
        .await;
        match result {
            Ok(Ok(())) => debug!("saved session snapshot to {}", path.display()),
            Ok(Err(e)) => warn!("failed to write session file: {e}"),
            Err(e) => warn!("failed to write session file: {e}"),
        }
    }

    /// The saved link, if this client owns the folder and the link fits this run:
    /// same server, same `--slug` if one was given, and the same read-only mode
    /// (a write password is part of the link).
    pub fn load_link(
        &self,
        origin: &str,
        enable_readers: bool,
        slug: Option<&str>,
    ) -> Option<SavedLink> {
        if !self.is_owner() {
            return None;
        }
        let path = self.dir.join(LINK_FILE);
        let data = fs::read(&path).ok()?;
        let link: SavedLink = match serde_json::from_slice(&data) {
            Ok(link) => link,
            Err(e) => {
                warn!("ignoring {}: {e}", path.display());
                return None;
            }
        };
        if link.server != origin
            || slug.is_some_and(|slug| slug != link.name)
            || enable_readers != link.write_password.is_some()
            || link.key.is_empty()
        {
            info!("not reusing the saved link: it was made for another server or other options");
            return None;
        }
        Some(link)
    }

    /// Keep the link for the next start (mode 0600: the key opens the session).
    pub async fn save_link(&self, link: SavedLink) {
        if !self.is_owner() {
            return;
        }
        let path = self.dir.join(LINK_FILE);
        let result = tokio::task::spawn_blocking(move || -> std::io::Result<()> {
            write_atomic(&path, &serde_json::to_vec(&link)?, true)
        })
        .await;
        match result {
            Ok(Ok(())) => {}
            Ok(Err(e)) => warn!("failed to save the session link: {e}"),
            Err(e) => warn!("failed to save the session link: {e}"),
        }
    }
}

/// Forget the saved link, so the next session starts under a new one
/// (`--new-link`). Refused while another sshx owns the folder — the sshx
/// service, when run by hand next to it: that one would go on using it.
pub fn forget_link(dir: &Path) -> anyhow::Result<()> {
    let link = dir.join(LINK_FILE);
    if !link.exists() {
        return Ok(());
    }
    let lock = File::create(dir.join(LOCK_FILE))?;
    if let Err(fs::TryLockError::WouldBlock) = lock.try_lock() {
        anyhow::bail!(
            "another sshx running in {} owns the saved link (the sshx service?): stop it, \
             or run this one elsewhere",
            std::path::absolute(dir).unwrap_or_else(|_| dir.to_owned()).display()
        );
    }
    match fs::remove_file(link) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

/// Write `<dir>/.gitignore` = `*` if the folder has none, so the key in
/// `link.json` and the canvas are never committed with the project.
fn ignore_in_git(dir: &Path) {
    let path = dir.join(".gitignore");
    if !path.exists() {
        if let Err(e) = fs::write(&path, "# Written by sshx: session state, link and key\n*\n") {
            debug!("could not write {}: {e}", path.display());
        }
    }
}

/// Write `data` to a temporary file next to `path`, flush it, then rename it
/// over `path`, so readers see either the old or the new file, never a mix.
/// `private` files are readable by their owner only.
fn write_atomic(path: &Path, data: &[u8], private: bool) -> std::io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    {
        use std::io::Write;
        // A leftover temporary file would keep its old mode.
        let _ = fs::remove_file(&tmp);
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        if private {
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        }
        #[cfg(not(unix))]
        let _ = private;
        let mut file = options.open(&tmp)?;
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
    async fn link_is_private_ignored_by_git_and_owner_only() {
        let tmp = tempfile::tempdir().unwrap();
        let link = || SavedLink {
            server: "http://s".into(),
            name: "abc".into(),
            token: "t".into(),
            key: "k".into(),
            write_password: None,
        };
        let first = store(tmp.path());
        first.save_link(link()).await;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(tmp.path().join(LINK_FILE)).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        assert!(fs::read_to_string(tmp.path().join(".gitignore")).unwrap().contains('*'));
        assert_eq!(first.load_link("http://s", false, None).unwrap().name, "abc");
        assert!(first.load_link("http://other", false, None).is_none());
        assert!(first.load_link("http://s", true, None).is_none());
        assert!(first.load_link("http://s", false, Some("xyz")).is_none());

        // A second client neither reads nor forgets the link.
        let second = store(tmp.path());
        assert!(second.load_link("http://s", false, None).is_none());
        assert!(forget_link(tmp.path()).is_err());
        drop(second);
        drop(first);
        forget_link(tmp.path()).unwrap();
        assert!(!tmp.path().join(LINK_FILE).exists());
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
