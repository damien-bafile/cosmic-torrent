# Cosmic Torrent

A modern BitTorrent client built with libcosmic and Rust, designed for the COSMIC desktop environment.

## Features

- Modern, native UI using libcosmic
- Support for magnet links and .torrent files
- Real BitTorrent downloading and seeding powered by [`librqbit`](https://crates.io/crates/librqbit)
- DHT, peer discovery, and (optional) UPnP port forwarding
- Real-time download/upload statistics and per-torrent progress
- Torrent management (pause, resume, remove)
- Multi-torrent support
- Built with Rust for safety and performance

## Current Status

The application performs real torrent transfers via the `librqbit` engine. The
UI is functional for adding torrents (magnet links or `.torrent` file paths),
monitoring progress, and pausing/resuming/removing torrents. Configuration
(`AppConfig`) controls the download directory, listen port, DHT, and UPnP; a
settings UI to edit these values at runtime is still to come.

## Prerequisites

- Rust (latest stable)
- libcosmic development dependencies (e.g. `libxkbcommon-dev`, `libwayland-dev`,
  `libfontconfig1-dev` on Debian/Ubuntu)
- Linux (COSMIC desktop environment recommended)

## Building

```bash
cargo build --release
```

libcosmic is pulled from git and is a large dependency, so the first build takes
a while.

## Running

```bash
cargo run
```

Paste a magnet link or the path to a `.torrent` file into the input box and
press **Add Torrent** (or Enter). Downloads are saved to the configured download
directory (defaults to `~/Downloads/CosmicTorrent`).

## Architecture

The application is structured with:

- `main.rs` — the COSMIC `Application`: UI, message handling, and the once-per-
  second tick that refreshes torrent state.
- `torrent_engine.rs` — a thin wrapper around a `librqbit` `Session`. It owns a
  dedicated Tokio runtime, dispatches add/pause/resume/remove operations to it,
  and exposes a synchronous `snapshot()` the UI polls for rendering.
- `config.rs` — `AppConfig`, loaded from / saved to the platform config
  directory as TOML.

## Settings

Open **Settings** from the header bar to edit:

- Download directory and listen port (applied on next launch)
- DHT and UPnP toggles (applied on next launch)
- Upload / download bandwidth limits in KB/s (applied immediately)
- Seed-ratio limit — seeding torrents are paused once they reach it (applied immediately)

Settings are persisted to the platform config directory as TOML.

## Roadmap

- Per-file progress and priorities
- Choosing the download directory with a folder picker
- RSS feeds and scheduling

## Dependencies

Key dependencies include:
- `libcosmic` — UI framework
- `librqbit` — BitTorrent engine
- `tokio` — async runtime
- `serde` / `toml` — configuration
- `tracing` — logging

## Contributing

Contributions welcome for:
- UI improvements and the settings surface
- Advanced features (rate limiting, RSS, scheduling)
- Bug fixes

## License

GPL-3.0-or-later
