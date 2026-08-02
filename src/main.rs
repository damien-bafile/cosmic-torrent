mod config;
mod torrent_engine;

use cosmic::app::{Core, Settings, Task};
use cosmic::iced::time::every;
use cosmic::iced::{Alignment, Length, Subscription};
use cosmic::widget::{button, column, container, progress_bar, row, scrollable, text, text_input};
use cosmic::{executor, Application, Element};
use std::time::Duration;

use config::AppConfig;
use torrent_engine::{TorrentEngine, TorrentState, TorrentView};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let _ = tracing_subscriber::fmt::try_init();

    let settings = Settings::default().size(cosmic::iced::Size::new(800.0, 600.0));
    cosmic::app::run::<CosmicTorrent>(settings, ())?;
    Ok(())
}

/// The main application state for Cosmic Torrent.
struct CosmicTorrent {
    /// Libcosmic application core.
    core: Core,
    /// The BitTorrent engine backing the UI.
    engine: TorrentEngine,
    /// The most recent snapshot of tracked torrents, refreshed each tick.
    torrents: Vec<TorrentView>,
    /// The current input value for adding a new torrent.
    add_torrent_input: String,
}

/// Messages that represent user actions or events in the application.
#[derive(Clone, Debug)]
enum Message {
    /// Triggered to add a new torrent.
    AddTorrent,
    /// Triggered when the add torrent input changes.
    AddTorrentInputChanged(String),
    /// Triggered to pause the torrent with the given info hash.
    PauseTorrent(String),
    /// Triggered to resume the torrent with the given info hash.
    ResumeTorrent(String),
    /// Triggered to remove the torrent with the given info hash.
    RemoveTorrent(String),
    /// Triggered on a periodic timer tick to refresh torrent state.
    Tick,
}

impl Application for CosmicTorrent {
    type Executor = executor::Default;
    type Flags = ();
    type Message = Message;

    const APP_ID: &'static str = "com.system76.CosmicTorrent";

    fn core(&self) -> &Core {
        &self.core
    }

    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }

    /// Creates a new instance of the application state and an initial task.
    fn init(core: Core, _flags: Self::Flags) -> (Self, Task<Self::Message>) {
        let config = AppConfig::load().unwrap_or_default();
        let engine = TorrentEngine::new(&config)
            .expect("failed to initialize the BitTorrent engine");

        let app = CosmicTorrent {
            core,
            engine,
            torrents: Vec::new(),
            add_torrent_input: String::new(),
        };

        (app, Task::none())
    }

    /// Event sources the application listens to. Drives periodic stat updates.
    fn subscription(&self) -> Subscription<Self::Message> {
        every(Duration::from_secs(1)).map(|_| Message::Tick)
    }

    /// Handles updates to the application state in response to messages.
    fn update(&mut self, message: Self::Message) -> Task<Self::Message> {
        match message {
            Message::AddTorrent => {
                let input = self.add_torrent_input.trim().to_string();
                if !input.is_empty() {
                    self.engine.add(input);
                    self.add_torrent_input.clear();
                }
            }
            Message::AddTorrentInputChanged(input) => {
                self.add_torrent_input = input;
            }
            Message::PauseTorrent(info_hash) => {
                self.engine.pause(&info_hash);
            }
            Message::ResumeTorrent(info_hash) => {
                self.engine.resume(&info_hash);
            }
            Message::RemoveTorrent(info_hash) => {
                self.engine.remove(&info_hash);
            }
            Message::Tick => {
                self.torrents = self.engine.snapshot();
            }
        }

        Task::none()
    }

    /// Returns the UI representation of the application state.
    fn view(&self) -> Element<'_, Self::Message> {
        let add_section = row()
            .push(
                text_input(
                    "Enter magnet link or torrent file path",
                    &self.add_torrent_input,
                )
                .on_input(Message::AddTorrentInputChanged)
                .on_submit(|_| Message::AddTorrent)
                .width(Length::Fill),
            )
            .push(button::suggested("Add Torrent").on_press(Message::AddTorrent))
            .spacing(10)
            .align_y(Alignment::Center);

        let mut torrent_list = column().spacing(10);

        for torrent in &self.torrents {
            torrent_list = torrent_list.push(view_torrent(torrent));
        }

        let content = column()
            .push(add_section)
            .push(scrollable(torrent_list).height(Length::Fill))
            .spacing(20)
            .padding(20);

        container(content)
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }
}

/// Render a single torrent row.
fn view_torrent(torrent: &TorrentView) -> Element<'_, Message> {
    let status_text = match &torrent.state {
        TorrentState::Initializing => "Initializing…".to_string(),
        TorrentState::Downloading => format!("Downloading ({:.1}%)", torrent.progress * 100.0),
        TorrentState::Seeding => "Seeding".to_string(),
        TorrentState::Paused => "Paused".to_string(),
        TorrentState::Error(err) => format!("Error: {err}"),
    };

    let details = column()
        .push(text(torrent.name.clone()).size(16))
        .push(
            text(format!(
                "{} of {}  ·  {} uploaded  ·  {} peers",
                human_bytes(torrent.downloaded),
                human_bytes(torrent.size),
                human_bytes(torrent.uploaded),
                torrent.peers,
            ))
            .size(12),
        )
        .push(text(status_text).size(12))
        .push(progress_bar(0.0..=1.0, torrent.progress).height(Length::Fixed(8.0)))
        .push(
            text(format!(
                "↓ {}/s   ↑ {}/s",
                human_bytes(torrent.download_rate),
                human_bytes(torrent.upload_rate),
            ))
            .size(10),
        )
        .spacing(4)
        .width(Length::Fill);

    let controls = row()
        .push(
            button::standard("Pause").on_press(Message::PauseTorrent(torrent.info_hash.clone())),
        )
        .push(
            button::standard("Resume").on_press(Message::ResumeTorrent(torrent.info_hash.clone())),
        )
        .push(
            button::destructive("Remove")
                .on_press(Message::RemoveTorrent(torrent.info_hash.clone())),
        )
        .spacing(5);

    row()
        .push(details)
        .push(controls)
        .spacing(10)
        .align_y(Alignment::Center)
        .into()
}

/// Format a byte count into a human-readable string (e.g. `1.5 MiB`).
fn human_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} {}", UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

#[cfg(test)]
mod tests {
    use super::human_bytes;

    #[test]
    fn formats_bytes_without_decimals() {
        assert_eq!(human_bytes(0), "0 B");
        assert_eq!(human_bytes(512), "512 B");
    }

    #[test]
    fn formats_larger_units_with_one_decimal() {
        assert_eq!(human_bytes(1024), "1.0 KiB");
        assert_eq!(human_bytes(1024 * 1024), "1.0 MiB");
        assert_eq!(human_bytes(1024 * 1024 * 1024), "1.0 GiB");
        assert_eq!(human_bytes(1536), "1.5 KiB");
    }
}
