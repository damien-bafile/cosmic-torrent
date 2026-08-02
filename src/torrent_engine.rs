//! BitTorrent engine backed by [`librqbit`].
//!
//! [`TorrentEngine`] owns a dedicated multi-threaded Tokio runtime on which the
//! librqbit [`Session`] and all of its background work run. The libcosmic UI is
//! single-threaded and synchronous, so mutating operations (add/pause/resume/
//! remove) are dispatched to that runtime as fire-and-forget tasks, while the UI
//! polls [`TorrentEngine::snapshot`] once per tick to render current state.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use anyhow::Context as _;
use librqbit::api::TorrentIdOrHash;
use librqbit::{AddTorrent, ManagedTorrent, Session, SessionOptions, TorrentStatsState};

/// librqbit's opaque per-session torrent identifier (a plain `usize`).
type TorrentId = usize;
use tokio::runtime::Runtime;

use crate::config::AppConfig;

/// A cheap, cloneable handle to a librqbit-managed torrent.
type Handle = Arc<ManagedTorrent>;

/// The lifecycle state of a torrent, as surfaced to the UI.
#[derive(Clone, Debug, PartialEq)]
pub enum TorrentState {
    /// Metadata is being resolved / files are being checked.
    Initializing,
    /// Actively downloading from peers.
    Downloading,
    /// Download finished; uploading to peers.
    Seeding,
    /// Paused by the user.
    Paused,
    /// The torrent is in an error state.
    Error(String),
}

/// An immutable snapshot of a torrent's state for a single UI frame.
#[derive(Clone, Debug)]
pub struct TorrentView {
    /// Hex-encoded info hash; the stable identity used by the UI.
    pub info_hash: String,
    /// Display name.
    pub name: String,
    /// Total size in bytes (0 until metadata is known).
    pub size: u64,
    /// Bytes downloaded and verified.
    pub downloaded: u64,
    /// Bytes uploaded to peers.
    pub uploaded: u64,
    /// Current download rate in bytes per second.
    pub download_rate: u64,
    /// Current upload rate in bytes per second.
    pub upload_rate: u64,
    /// Download progress in the range `0.0..=1.0`.
    pub progress: f32,
    /// Number of currently connected peers.
    pub peers: u32,
    /// Current lifecycle state.
    pub state: TorrentState,
}

/// A torrent tracked by the engine.
struct Entry {
    id: TorrentId,
    info_hash: String,
    name: String,
    handle: Handle,
}

/// Manages a librqbit [`Session`] and the set of torrents added to it.
pub struct TorrentEngine {
    /// Owns the async world; dropped last so background tasks stay alive.
    runtime: Runtime,
    session: Arc<Session>,
    entries: Arc<Mutex<Vec<Entry>>>,
}

impl TorrentEngine {
    /// Create a new engine, building a librqbit session from `config`.
    ///
    /// This blocks the calling thread until the session is initialized, but does
    /// so via a plain channel rather than `block_on`, so it is safe to call from
    /// within another async runtime (such as the one driving the UI).
    pub fn new(config: &AppConfig) -> anyhow::Result<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .context("failed to build tokio runtime")?;

        let opts = SessionOptions {
            disable_dht: !config.enable_dht,
            enable_upnp_port_forwarding: config.enable_upnp,
            listen_port_range: Some(config.listen_port..config.listen_port.saturating_add(100)),
            ..Default::default()
        };

        let download_dir = config.download_directory.clone();

        // Ensure the download directory exists before handing it to librqbit.
        if let Err(err) = std::fs::create_dir_all(&download_dir) {
            tracing::warn!("could not create download directory {download_dir:?}: {err}");
        }

        // Initialize the session on the owned runtime and hand the result back
        // over a std channel. This avoids nesting `block_on` inside whatever
        // runtime happens to be driving the caller.
        let (tx, rx) = std::sync::mpsc::channel();
        runtime.spawn(async move {
            let _ = tx.send(Session::new_with_opts(download_dir, opts).await);
        });
        let session = rx
            .recv()
            .context("session initialization task did not report a result")??;

        Ok(Self {
            runtime,
            session,
            entries: Arc::new(Mutex::new(Vec::new())),
        })
    }

    /// Add a torrent from a magnet URL or a path to a `.torrent` file.
    ///
    /// Runs asynchronously; the torrent appears in [`Self::snapshot`] once
    /// librqbit has accepted it.
    pub fn add(&self, input: String) {
        let session = self.session.clone();
        let entries = self.entries.clone();

        self.runtime.spawn(async move {
            let add = if is_magnet_or_hash(&input) {
                AddTorrent::from_url(input)
            } else {
                match AddTorrent::from_local_filename(&input) {
                    Ok(add) => add,
                    Err(err) => {
                        tracing::error!("failed to read torrent file {input:?}: {err:#}");
                        return;
                    }
                }
            };

            match session.add_torrent(add, None).await {
                Ok(response) => {
                    if let Some(handle) = response.into_handle() {
                        let id = handle.id();
                        let info_hash = handle.info_hash().as_string();
                        let name = handle
                            .name()
                            .unwrap_or_else(|| info_hash.clone());

                        let mut entries = entries.lock().unwrap();
                        if !entries.iter().any(|e| e.id == id) {
                            entries.push(Entry {
                                id,
                                info_hash,
                                name,
                                handle,
                            });
                        }
                    }
                }
                Err(err) => tracing::error!("failed to add torrent: {err:#}"),
            }
        });
    }

    /// Pause a torrent by its info hash.
    pub fn pause(&self, info_hash: &str) {
        if let Some(handle) = self.handle_for(info_hash) {
            let session = self.session.clone();
            self.runtime.spawn(async move {
                if let Err(err) = session.pause(&handle).await {
                    tracing::warn!("failed to pause torrent: {err:#}");
                }
            });
        }
    }

    /// Resume a paused torrent by its info hash.
    pub fn resume(&self, info_hash: &str) {
        if let Some(handle) = self.handle_for(info_hash) {
            let session = self.session.clone();
            self.runtime.spawn(async move {
                if let Err(err) = session.unpause(&handle).await {
                    tracing::warn!("failed to resume torrent: {err:#}");
                }
            });
        }
    }

    /// Remove a torrent by its info hash. Downloaded files are left on disk.
    pub fn remove(&self, info_hash: &str) {
        let id = {
            let mut entries = self.entries.lock().unwrap();
            match entries.iter().position(|e| e.info_hash == info_hash) {
                Some(pos) => entries.remove(pos).id,
                None => return,
            }
        };

        let session = self.session.clone();
        self.runtime.spawn(async move {
            if let Err(err) = session.delete(TorrentIdOrHash::from(id), false).await {
                tracing::warn!("failed to remove torrent: {err:#}");
            }
        });
    }

    /// Return a snapshot of every tracked torrent for rendering.
    pub fn snapshot(&self) -> Vec<TorrentView> {
        let entries = self.entries.lock().unwrap();
        entries
            .iter()
            .map(|entry| {
                let stats = entry.handle.stats();

                let progress = if stats.total_bytes > 0 {
                    (stats.progress_bytes as f32 / stats.total_bytes as f32).clamp(0.0, 1.0)
                } else {
                    0.0
                };

                let (download_rate, upload_rate, peers) = match &stats.live {
                    Some(live) => (
                        mibps_to_bytes(live.download_speed.mbps),
                        mibps_to_bytes(live.upload_speed.mbps),
                        live.snapshot.peer_stats.live as u32,
                    ),
                    None => (0, 0, 0),
                };

                let state = match stats.state {
                    TorrentStatsState::Initializing => TorrentState::Initializing,
                    TorrentStatsState::Paused => TorrentState::Paused,
                    TorrentStatsState::Error => {
                        TorrentState::Error(stats.error.clone().unwrap_or_default())
                    }
                    TorrentStatsState::Live => {
                        if stats.finished {
                            TorrentState::Seeding
                        } else {
                            TorrentState::Downloading
                        }
                    }
                };

                TorrentView {
                    info_hash: entry.info_hash.clone(),
                    name: entry.name.clone(),
                    size: stats.total_bytes,
                    downloaded: stats.progress_bytes,
                    uploaded: stats.uploaded_bytes,
                    download_rate,
                    upload_rate,
                    progress,
                    peers,
                    state,
                }
            })
            .collect()
    }

    /// Look up a torrent handle by info hash.
    fn handle_for(&self, info_hash: &str) -> Option<Handle> {
        let entries = self.entries.lock().unwrap();
        entries
            .iter()
            .find(|e| e.info_hash == info_hash)
            .map(|e| e.handle.clone())
    }
}

/// Returns true if `input` looks like a magnet link or a bare 40-char info hash.
fn is_magnet_or_hash(input: &str) -> bool {
    input.starts_with("magnet:") || (input.len() == 40 && input.chars().all(|c| c.is_ascii_hexdigit()))
}

/// Convert librqbit's mebibytes-per-second speed into bytes per second.
fn mibps_to_bytes(mibps: f64) -> u64 {
    (mibps * 1024.0 * 1024.0).max(0.0) as u64
}

/// The default download directory, mirroring [`AppConfig`]'s default.
#[allow(dead_code)]
pub fn default_download_dir() -> PathBuf {
    AppConfig::default().download_directory
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_magnet_links() {
        assert!(is_magnet_or_hash(
            "magnet:?xt=urn:btih:cab507494d02ebb1178b38f2e9d7be299c86b862"
        ));
    }

    #[test]
    fn recognizes_bare_info_hash() {
        // A 40-character hex string is a valid v1 info hash.
        assert!(is_magnet_or_hash("cab507494d02ebb1178b38f2e9d7be299c86b862"));
    }

    #[test]
    fn rejects_plain_file_paths() {
        assert!(!is_magnet_or_hash("/home/user/ubuntu.torrent"));
        assert!(!is_magnet_or_hash("relative/path.torrent"));
        // Right length but not hex.
        assert!(!is_magnet_or_hash("zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz"));
    }

    #[test]
    fn converts_speed_to_bytes() {
        // 1 MiB/s -> 1024 * 1024 bytes/s.
        assert_eq!(mibps_to_bytes(1.0), 1024 * 1024);
        assert_eq!(mibps_to_bytes(0.0), 0);
        // Negative (shouldn't happen) is clamped to zero rather than wrapping.
        assert_eq!(mibps_to_bytes(-5.0), 0);
    }
}
