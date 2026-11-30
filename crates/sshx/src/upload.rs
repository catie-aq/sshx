//! Receive files uploaded from the browser (drag-and-drop onto the canvas).
//!
//! The browser splits each file into chunks, encrypts them with the session
//! key and sends them over the WebSocket; the server relays them unchanged as
//! [`FileChunk`] messages. A single background task reassembles the chunks
//! into `<upload dir>/<name>` and reports progress back with
//! [`FileUploadStatus`] messages, which the browser uses both as a progress
//! indicator and for flow control.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{bail, ensure, Context, Result};
use sshx_core::proto::{client_update::ClientMessage, FileChunk, FileUploadStatus};
use tokio::fs::{self, File};
use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc;
use tokio::time::{self, Duration, Instant};
use tracing::{info, warn};

use crate::encrypt::Encrypt;

/// Encryption stream number for uploaded file contents.
///
/// Terminal output uses `0x100000000 | sid` and terminal input `0x200000000`,
/// so this keeps upload keystreams disjoint from both.
pub const UPLOAD_STREAM: u64 = 0x300000000;

/// Uploads that receive no chunk for this long are abandoned and deleted.
const STALE_AFTER: Duration = Duration::from_secs(10 * 60);

/// Maximum length of a saved filename, in bytes.
const MAX_NAME_BYTES: usize = 200;

/// Name of the subdirectory holding partially received files.
const PARTIAL_DIR: &str = ".partial";

/// An upload in progress.
struct Pending {
    file: File,
    tmp_path: PathBuf,
    name: String,
    size: u64,
    received: u64,
    enc_base: u64,
    last_chunk: Instant,
}

/// Spawn the task that writes uploaded files into `dir`.
///
/// Returns the channel on which the controller forwards [`FileChunk`]s.
pub fn spawn_upload_task(
    dir: PathBuf,
    encrypt: Encrypt,
    output_tx: mpsc::Sender<ClientMessage>,
) -> mpsc::Sender<FileChunk> {
    let (tx, rx) = mpsc::channel(16);
    tokio::spawn(run_uploads(dir, encrypt, rx, output_tx));
    tx
}

async fn run_uploads(
    dir: PathBuf,
    encrypt: Encrypt,
    mut rx: mpsc::Receiver<FileChunk>,
    output_tx: mpsc::Sender<ClientMessage>,
) {
    let mut uploads: HashMap<u32, Pending> = HashMap::new();
    let mut sweep = time::interval(Duration::from_secs(60));
    loop {
        tokio::select! {
            chunk = rx.recv() => {
                let Some(chunk) = chunk else { break };
                let id = chunk.id;
                let status = match handle_chunk(&dir, &encrypt, &mut uploads, chunk).await {
                    Ok(status) => status,
                    Err(err) => {
                        warn!(%id, "upload failed: {err:#}");
                        if let Some(pending) = uploads.remove(&id) {
                            discard(pending).await;
                        }
                        FileUploadStatus {
                            id,
                            error: format!("{err:#}"),
                            ..Default::default()
                        }
                    }
                };
                output_tx.send(ClientMessage::FileUploadStatus(status)).await.ok();
            }
            _ = sweep.tick() => {
                let stale: Vec<u32> = uploads
                    .iter()
                    .filter(|(_, p)| p.last_chunk.elapsed() > STALE_AFTER)
                    .map(|(id, _)| *id)
                    .collect();
                for id in stale {
                    if let Some(pending) = uploads.remove(&id) {
                        warn!(%id, name = %pending.name, "abandoning stalled upload");
                        discard(pending).await;
                    }
                }
            }
        }
    }
    for (_, pending) in uploads.drain() {
        discard(pending).await;
    }
}

/// Close and delete the partial file of an aborted upload.
async fn discard(pending: Pending) {
    drop(pending.file);
    fs::remove_file(&pending.tmp_path).await.ok();
}

async fn handle_chunk(
    dir: &Path,
    encrypt: &Encrypt,
    uploads: &mut HashMap<u32, Pending>,
    chunk: FileChunk,
) -> Result<FileUploadStatus> {
    let id = chunk.id;
    if !uploads.contains_key(&id) {
        ensure!(chunk.pos == 0, "unknown upload (it may have expired)");
        let name = sanitize_filename(&chunk.name).context("invalid file name")?;
        let partial_dir = dir.join(PARTIAL_DIR);
        fs::create_dir_all(&partial_dir)
            .await
            .with_context(|| format!("cannot create {}", partial_dir.display()))?;
        let tmp_path = partial_dir.join(format!("{id:08x}"));
        let file = File::create(&tmp_path)
            .await
            .with_context(|| format!("cannot create {}", tmp_path.display()))?;
        uploads.insert(
            id,
            Pending {
                file,
                tmp_path,
                name,
                size: chunk.size,
                received: 0,
                enc_base: chunk.enc_base,
                last_chunk: Instant::now(),
            },
        );
    }

    let pending = uploads.get_mut(&id).expect("upload was just inserted");
    ensure!(
        chunk.pos == pending.received,
        "chunk out of order (expected byte {}, got {})",
        pending.received,
        chunk.pos
    );
    ensure!(chunk.size == pending.size, "file size changed during upload");
    let end = pending
        .received
        .checked_add(chunk.data.len() as u64)
        .filter(|&end| end <= pending.size)
        .context("received more data than the announced file size")?;
    let Some(offset) = pending.enc_base.checked_add(chunk.pos) else {
        bail!("invalid encryption offset");
    };

    let plaintext = encrypt.segment(UPLOAD_STREAM, offset, &chunk.data);
    pending.file.write_all(&plaintext).await.context("write failed")?;
    pending.received = end;
    pending.last_chunk = Instant::now();

    if end < pending.size {
        return Ok(FileUploadStatus {
            id,
            received: end,
            ..Default::default()
        });
    }

    // Upload complete: flush and move the file into place.
    let mut pending = uploads.remove(&id).expect("upload exists");
    pending.file.flush().await.context("write failed")?;
    pending.file.sync_all().await.ok();
    let final_path = unique_path(dir, &pending.name).await;
    if let Err(err) = fs::rename(&pending.tmp_path, &final_path).await {
        discard(pending).await;
        return Err(err).context("cannot move the file into place");
    }
    drop(pending.file);
    info!("file uploaded → {}", final_path.display());
    Ok(FileUploadStatus {
        id,
        received: end,
        path: final_path.to_string_lossy().into_owned(),
        error: String::new(),
    })
}

/// Reduce a browser-provided filename to a safe basename.
///
/// Keeps Unicode letters and spaces (people upload "Rapport final.pdf"), but
/// drops path separators, control characters and characters that are invalid
/// on Windows, and refuses names made only of dots.
pub fn sanitize_filename(name: &str) -> Option<String> {
    // Browsers only send basenames, but never trust that.
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let mut cleaned: String = base
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
        .collect();
    cleaned = cleaned.trim().to_string();
    if cleaned.len() > MAX_NAME_BYTES {
        // Truncate the stem, keeping the extension when it is reasonably short.
        let (stem, ext) = match cleaned.rfind('.') {
            Some(i) if i > 0 && cleaned.len() - i <= 16 => cleaned.split_at(i),
            _ => (cleaned.as_str(), ""),
        };
        let mut cut = MAX_NAME_BYTES - ext.len();
        while !stem.is_char_boundary(cut) {
            cut -= 1;
        }
        cleaned = format!("{}{}", &stem[..cut], ext);
    }
    if cleaned.is_empty() || cleaned.chars().all(|c| c == '.') {
        None
    } else {
        Some(cleaned)
    }
}

/// Pick a path in `dir` for `name` that does not exist yet: `name`,
/// then `stem-1.ext`, `stem-2.ext`, …
async fn unique_path(dir: &Path, name: &str) -> PathBuf {
    let candidate = dir.join(name);
    if !exists(&candidate).await {
        return candidate;
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => name.split_at(i),
        _ => (name, ""),
    };
    for n in 1.. {
        let candidate = dir.join(format!("{stem}-{n}{ext}"));
        if !exists(&candidate).await {
            return candidate;
        }
    }
    unreachable!()
}

async fn exists(path: &Path) -> bool {
    fs::try_exists(path).await.unwrap_or(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize() {
        assert_eq!(sanitize_filename("report.pdf").as_deref(), Some("report.pdf"));
        assert_eq!(
            sanitize_filename("Rapport final é.pdf").as_deref(),
            Some("Rapport final é.pdf")
        );
        assert_eq!(sanitize_filename("../../etc/passwd").as_deref(), Some("passwd"));
        assert_eq!(sanitize_filename("C:\\Users\\x\\a.txt").as_deref(), Some("a.txt"));
        assert_eq!(sanitize_filename("a\nb\0c?.txt").as_deref(), Some("abc.txt"));
        assert_eq!(sanitize_filename(".env").as_deref(), Some(".env"));
        assert_eq!(sanitize_filename("  spaced  ").as_deref(), Some("spaced"));
        assert_eq!(sanitize_filename(".."), None);
        assert_eq!(sanitize_filename("dir/"), None);
        assert_eq!(sanitize_filename(""), None);

        let long = format!("{}.tar.gz", "x".repeat(300));
        let cut = sanitize_filename(&long).unwrap();
        assert_eq!(cut.len(), MAX_NAME_BYTES);
        assert!(cut.ends_with(".gz"));

        let long_unicode = "é".repeat(150);
        let cut = sanitize_filename(&long_unicode).unwrap();
        assert!(cut.len() <= MAX_NAME_BYTES);
    }

    async fn send(
        dir: &Path,
        encrypt: &Encrypt,
        uploads: &mut HashMap<u32, Pending>,
        id: u32,
        name: &str,
        content: &[u8],
        chunk_size: usize,
    ) -> Result<FileUploadStatus> {
        let enc_base = 1 << 40;
        let size = content.len() as u64;
        let mut last = None;
        let mut pos = 0;
        loop {
            let end = (pos + chunk_size).min(content.len());
            let data = encrypt.segment(UPLOAD_STREAM, enc_base + pos as u64, &content[pos..end]);
            let chunk = FileChunk {
                id,
                name: name.into(),
                size,
                pos: pos as u64,
                enc_base,
                data: data.into(),
            };
            last = Some(handle_chunk(dir, encrypt, uploads, chunk).await?);
            pos = end;
            if pos >= content.len() {
                break;
            }
        }
        Ok(last.unwrap())
    }

    #[tokio::test]
    async fn reassembles_chunks() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let encrypt = Encrypt::new("upload test key");
        let mut uploads = HashMap::new();
        let content: Vec<u8> = (0..10_000u32).map(|i| (i * 7) as u8).collect();

        let status = send(tmp.path(), &encrypt, &mut uploads, 1, "data.bin", &content, 999).await?;
        assert_eq!(status.received, content.len() as u64);
        assert!(status.error.is_empty());
        let path = PathBuf::from(&status.path);
        assert_eq!(path, tmp.path().join("data.bin"));
        assert_eq!(fs::read(&path).await?, content);
        assert!(uploads.is_empty());

        // Same name again: saved next to it, not overwritten.
        let status = send(tmp.path(), &encrypt, &mut uploads, 2, "data.bin", b"v2", 999).await?;
        assert_eq!(PathBuf::from(&status.path), tmp.path().join("data-1.bin"));
        assert_eq!(fs::read(tmp.path().join("data.bin")).await?, content);

        // Empty file.
        let status = send(tmp.path(), &encrypt, &mut uploads, 3, "empty", b"", 999).await?;
        assert_eq!(fs::read(&status.path).await?, b"");

        // No partial files left behind.
        let mut partial = fs::read_dir(tmp.path().join(PARTIAL_DIR)).await?;
        assert!(partial.next_entry().await?.is_none());
        Ok(())
    }

    #[tokio::test]
    async fn rejects_bad_chunks() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let encrypt = Encrypt::new("upload test key");
        let mut uploads = HashMap::new();
        let chunk = |pos: u64, data: &[u8]| FileChunk {
            id: 9,
            name: "x.txt".into(),
            size: 4,
            pos,
            enc_base: 0,
            data: data.to_vec().into(),
        };

        // Continuation of an unknown upload.
        assert!(handle_chunk(tmp.path(), &encrypt, &mut uploads, chunk(2, b"ab")).await.is_err());
        // Out of order.
        handle_chunk(tmp.path(), &encrypt, &mut uploads, chunk(0, b"ab")).await?;
        assert!(handle_chunk(tmp.path(), &encrypt, &mut uploads, chunk(3, b"c")).await.is_err());
        // Too much data.
        assert!(handle_chunk(tmp.path(), &encrypt, &mut uploads, chunk(2, b"cde")).await.is_err());
        Ok(())
    }
}
