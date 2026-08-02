mod config;
mod torrent_engine;

use cosmic::app::context_drawer::{context_drawer, ContextDrawer};
use cosmic::app::{Core, Settings, Task};
use cosmic::dialog::file_chooser;
use cosmic::iced::time::every;
use cosmic::iced::{Alignment, Length, Subscription};
use cosmic::widget::{
    button, column, container, progress_bar, row, scrollable, settings, text, text_input, toggler,
};
use cosmic::{executor, Application, ApplicationExt, Element};
use std::path::PathBuf;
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
    /// The persisted application configuration.
    config: AppConfig,
    /// Whether the settings context drawer is open.
    settings_open: bool,
    /// Editable buffer for the download directory (applied on save).
    form_download_dir: String,
    /// Editable buffer for the listen port (applied on save).
    form_port: String,
    /// Editable buffer for the upload limit in KB/s (empty = unlimited).
    form_upload_limit: String,
    /// Editable buffer for the download limit in KB/s (empty = unlimited).
    form_download_limit: String,
    /// Editable buffer for the seed-ratio limit (empty = no limit).
    form_seed_ratio: String,
}

/// Messages that represent user actions or events in the application.
#[derive(Clone, Debug)]
enum Message {
    /// Triggered to add a new torrent from the text input.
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
    /// Open the file chooser to add a `.torrent` file.
    OpenFileDialog,
    /// A file was chosen in the file dialog (its local path).
    FileSelected(String),
    /// The file dialog was cancelled or failed; nothing to do.
    DialogClosed,
    /// Toggle the settings context drawer.
    ToggleSettings,
    /// Close the settings context drawer.
    CloseSettings,
    /// The download-directory field changed.
    ConfigDownloadDirChanged(String),
    /// The listen-port field changed.
    ConfigPortChanged(String),
    /// The DHT toggle changed.
    ConfigDhtToggled(bool),
    /// The UPnP toggle changed.
    ConfigUpnpToggled(bool),
    /// The upload-limit field changed.
    ConfigUploadLimitChanged(String),
    /// The download-limit field changed.
    ConfigDownloadLimitChanged(String),
    /// The seed-ratio field changed.
    ConfigSeedRatioChanged(String),
    /// Persist the edited settings to disk.
    SaveSettings,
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
            form_download_dir: config.download_directory.display().to_string(),
            form_port: config.listen_port.to_string(),
            form_upload_limit: config.upload_limit.map(|v| v.to_string()).unwrap_or_default(),
            form_download_limit: config
                .download_limit
                .map(|v| v.to_string())
                .unwrap_or_default(),
            form_seed_ratio: config
                .seed_ratio_limit
                .map(|v| v.to_string())
                .unwrap_or_default(),
            config,
            settings_open: false,
        };

        (app, Task::none())
    }

    /// Event sources the application listens to. Drives periodic stat updates.
    fn subscription(&self) -> Subscription<Self::Message> {
        every(Duration::from_secs(1)).map(|_| Message::Tick)
    }

    /// Elements shown at the end of the header bar.
    fn header_end(&self) -> Vec<Element<'_, Self::Message>> {
        vec![
            button::standard("Add file")
                .on_press(Message::OpenFileDialog)
                .into(),
            button::standard("Settings")
                .on_press(Message::ToggleSettings)
                .into(),
        ]
    }

    /// The settings panel, shown as a context drawer when open.
    fn context_drawer(&self) -> Option<ContextDrawer<'_, Self::Message>> {
        if !self.settings_open {
            return None;
        }
        Some(context_drawer(self.settings_view(), Message::CloseSettings).title("Settings"))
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
                self.engine.enforce_seed_ratio();
            }
            Message::OpenFileDialog => {
                return cosmic::task::future(async move {
                    let dialog = file_chooser::open::Dialog::new().title("Add a .torrent file");
                    match dialog.open_file().await {
                        Ok(response) => match response.url().to_file_path() {
                            Ok(path) => Message::FileSelected(path.display().to_string()),
                            Err(()) => Message::DialogClosed,
                        },
                        Err(file_chooser::Error::Cancelled) => Message::DialogClosed,
                        Err(err) => {
                            tracing::warn!("file dialog failed: {err}");
                            Message::DialogClosed
                        }
                    }
                });
            }
            Message::FileSelected(path) => {
                self.engine.add(path);
            }
            Message::DialogClosed => {}
            Message::ToggleSettings => {
                self.settings_open = !self.settings_open;
                if self.settings_open {
                    // Refresh the editable buffers from the live config.
                    self.form_download_dir = self.config.download_directory.display().to_string();
                    self.form_port = self.config.listen_port.to_string();
                    self.form_upload_limit =
                        self.config.upload_limit.map(|v| v.to_string()).unwrap_or_default();
                    self.form_download_limit =
                        self.config.download_limit.map(|v| v.to_string()).unwrap_or_default();
                    self.form_seed_ratio =
                        self.config.seed_ratio_limit.map(|v| v.to_string()).unwrap_or_default();
                }
                self.set_show_context(self.settings_open);
            }
            Message::CloseSettings => {
                self.settings_open = false;
                self.set_show_context(false);
            }
            Message::ConfigDownloadDirChanged(value) => {
                self.form_download_dir = value;
            }
            Message::ConfigPortChanged(value) => {
                // Keep only digits so the field always parses.
                self.form_port = value.chars().filter(char::is_ascii_digit).collect();
            }
            Message::ConfigDhtToggled(value) => {
                self.config.enable_dht = value;
            }
            Message::ConfigUpnpToggled(value) => {
                self.config.enable_upnp = value;
            }
            Message::ConfigUploadLimitChanged(value) => {
                self.form_upload_limit = value.chars().filter(char::is_ascii_digit).collect();
            }
            Message::ConfigDownloadLimitChanged(value) => {
                self.form_download_limit = value.chars().filter(char::is_ascii_digit).collect();
            }
            Message::ConfigSeedRatioChanged(value) => {
                // Allow digits and a single decimal point.
                self.form_seed_ratio = value
                    .chars()
                    .filter(|c| c.is_ascii_digit() || *c == '.')
                    .collect();
            }
            Message::SaveSettings => {
                self.config.download_directory = PathBuf::from(self.form_download_dir.trim());
                if let Ok(port) = self.form_port.parse::<u16>() {
                    self.config.listen_port = port;
                }
                self.config.upload_limit = parse_optional(&self.form_upload_limit);
                self.config.download_limit = parse_optional(&self.form_download_limit);
                self.config.seed_ratio_limit = parse_optional(&self.form_seed_ratio);

                if let Err(err) = self.config.save() {
                    tracing::error!("failed to save settings: {err}");
                }
                // Bandwidth limits and the seed-ratio limit apply immediately.
                self.engine.apply_config(&self.config);

                self.settings_open = false;
                self.set_show_context(false);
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

        let body: Element<'_, Message> = if self.torrents.is_empty() {
            container(
                text("No torrents yet. Paste a magnet link above, or use “Add file”.").size(14),
            )
            .center_x(Length::Fill)
            .padding(40)
            .into()
        } else {
            let mut torrent_list = column().spacing(10);
            for torrent in &self.torrents {
                torrent_list = torrent_list.push(view_torrent(torrent));
            }
            scrollable(torrent_list).height(Length::Fill).into()
        };

        let content = column()
            .push(add_section)
            .push(body)
            .spacing(20)
            .padding(20);

        container(content)
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }
}

impl CosmicTorrent {
    /// Build the settings panel shown in the context drawer.
    fn settings_view(&self) -> Element<'_, Message> {
        let network = settings::section()
            .title("Network")
            .add(
                settings::item("Enable DHT", toggler(self.config.enable_dht).on_toggle(Message::ConfigDhtToggled)),
            )
            .add(settings::item(
                "Enable UPnP port forwarding",
                toggler(self.config.enable_upnp).on_toggle(Message::ConfigUpnpToggled),
            ))
            .add(settings::item(
                "Listen port",
                text_input("6881", &self.form_port)
                    .on_input(Message::ConfigPortChanged)
                    .width(Length::Fixed(120.0)),
            ));

        let storage = settings::section().title("Storage").add(settings::item(
            "Download directory",
            text_input("~/Downloads/CosmicTorrent", &self.form_download_dir)
                .on_input(Message::ConfigDownloadDirChanged)
                .width(Length::Fixed(260.0)),
        ));

        let limits = settings::section()
            .title("Limits")
            .add(settings::item(
                "Upload limit (KB/s, blank = unlimited)",
                text_input("unlimited", &self.form_upload_limit)
                    .on_input(Message::ConfigUploadLimitChanged)
                    .width(Length::Fixed(120.0)),
            ))
            .add(settings::item(
                "Download limit (KB/s, blank = unlimited)",
                text_input("unlimited", &self.form_download_limit)
                    .on_input(Message::ConfigDownloadLimitChanged)
                    .width(Length::Fixed(120.0)),
            ))
            .add(settings::item(
                "Seed-ratio limit (blank = none)",
                text_input("2.0", &self.form_seed_ratio)
                    .on_input(Message::ConfigSeedRatioChanged)
                    .width(Length::Fixed(120.0)),
            ));

        settings::view_column(vec![
            storage.into(),
            network.into(),
            limits.into(),
            text("Bandwidth and seed-ratio limits apply immediately. The download directory and network settings take effect the next time the app starts.")
                .size(12)
                .into(),
            button::suggested("Save").on_press(Message::SaveSettings).into(),
        ])
        .into()
    }
}

/// Parse a trimmed numeric string into `Some(T)`, or `None` when blank/invalid.
fn parse_optional<T: std::str::FromStr>(value: &str) -> Option<T> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        trimmed.parse().ok()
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
