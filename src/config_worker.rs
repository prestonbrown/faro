use std::{
    env, fs,
    path::{Path, PathBuf},
};

use anyhow::Context;
use notify::Watcher;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc::{self, UnboundedReceiver};
use wgpu::Backends;

use crate::ipc::Style;

/// Colors come from the COSMIC theme (accent, light/dark); these are sizes.
#[derive(Debug, Serialize, Deserialize, Clone, Copy)]
#[serde(default)]
pub struct WindowConfig {
    pub padding: u32,
    pub border_radius: f32,
    pub gap: [u32; 2],
    /// If 1-100, the maximum width as a percentage of the monitor's width.
    /// If > 100, an absolute maximum in px.
    pub max_width: u32,
    /// Blur what is behind the switcher (needs compositor support).
    pub blur: bool,
}

impl Default for WindowConfig {
    fn default() -> Self {
        Self {
            padding: 18,
            border_radius: 14.0,
            gap: [14, 14],
            max_width: 50,
            blur: true,
        }
    }
}

#[derive(Debug, Serialize, Deserialize, Clone, Copy)]
#[serde(default)]
pub struct ItemConfig {
    pub padding: u32,
    pub border_radius: f32,
    pub border_width: u32,
    pub icon_size: u32,
    pub thumbnail_height: u32,
}

impl Default for ItemConfig {
    fn default() -> Self {
        Self {
            padding: 8,
            border_radius: 10.0,
            border_width: 2,
            icon_size: 20,
            thumbnail_height: 130,
        }
    }
}

#[derive(Debug, Serialize, Deserialize, Clone, Copy)]
pub enum RenderBackend {
    Default,
    Vulkan,
    Gl,
    Software,
}

impl Default for RenderBackend {
    fn default() -> Self {
        RenderBackend::Default
    }
}

impl Into<Backends> for RenderBackend {
    fn into(self) -> Backends {
        match self {
            RenderBackend::Gl => Backends::GL,
            RenderBackend::Vulkan => Backends::VULKAN,
            _ => Backends::default(),
        }
    }
}

/// ```text
/// +----------------------------------------------------+
/// | Window                                             |
/// |   +--------------------+  +--------------------+   |
/// |   |Item                |  |Item                |   |
/// |   |+------------------+|  |+------------------+|   |
/// |   ||Preview           ||  ||Preview           ||   |
/// |   ||                  ||  ||                  ||   |
/// |   ||                  ||  ||                  ||   |
/// |   |+------------------+|  |+------------------+|   |
/// |   +--------------------+  +--------------------+   |
/// +----------------------------------------------------+
/// ```
#[derive(Default, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// `Default` uses the GPU (Vulkan, else GL) and falls back to `Software`
    /// when no GPU is usable; `Vulkan`, `Gl` or `Software` force one.
    pub render_backend: RenderBackend,
    /// grid, icons, strip, list, carousel or fan
    pub style: Style,
    pub window: WindowConfig,
    pub item: ItemConfig,
    /// App ids shown in the "Pinned" section of the grid, icons and list
    /// layouts, in this order.
    pub pinned: Vec<String>,
}

pub enum ConfigEvent {
    Updated,
}

pub struct ConfigHandle {
    config: Config,
    path: Option<PathBuf>,
    event_rx: UnboundedReceiver<ConfigEvent>,
}

impl ConfigHandle {
    fn get_config_dir() -> Option<PathBuf> {
        if let Ok(config_path) = env::var("XDG_CONFIG_HOME") {
            PathBuf::from(format!("{}/faro", config_path)).into()
        } else if let Ok(home_path) = env::var("HOME") {
            PathBuf::from(format!("{}/.config/faro", home_path)).into()
        } else {
            return None;
        }
    }

    fn get_existing_config() -> anyhow::Result<(Config, PathBuf)> {
        let config_dir = Self::get_config_dir().context("Config file location could not be determined (requires XDG_CONFIG_HOME or HOME env variable to be set)")?;

        let config_file = Path::new(&config_dir).join("faro.toml");

        if !config_file.exists() {
            let _ = fs::create_dir_all(config_dir);
            let config = Config::default();
            let serialized_config = toml::to_string_pretty(&config).unwrap();

            fs::write(&config_file, serialized_config)?;

            return Ok((config, config_file));
        }

        let config_str = fs::read_to_string(&config_file)?;

        Ok((toml::from_str(&config_str)?, config_file))
    }

    pub fn new() -> Self {
        let (event_tx, event_rx) = mpsc::unbounded_channel();

        let (config, config_path) = match Self::get_existing_config() {
            Ok(result) => result,
            Err(err) => {
                tracing::warn!("Error using config file: {}", err);
                return ConfigHandle {
                    config: Config::default(),
                    path: None,
                    event_rx,
                };
            }
        };

        let path = Some(config_path.clone());

        tokio::spawn(async move {
            use notify::{Event, EventKind, event::ModifyKind};

            let (tx, rx) = std::sync::mpsc::channel();

            let mut watcher = match notify::recommended_watcher(tx) {
                Ok(watcher) => watcher,
                Err(err) => {
                    tracing::warn!("Failed to watch config file! {}", err);
                    return;
                }
            };

            if watcher
                .watch(&config_path, notify::RecursiveMode::NonRecursive)
                .is_err()
            {
                return;
            };

            let (async_tx, mut async_rx) = tokio::sync::mpsc::unbounded_channel();
            std::thread::spawn(move || {
                while let Ok(val) = rx.recv() {
                    if async_tx.send(val).is_err() {
                        break;
                    }
                }
            });

            loop {
                tokio::select! {
                    Some(event) = async_rx.recv() => {
                        if let Ok(Event {
                            kind: EventKind::Modify(ModifyKind::Data(_)),
                            ..
                        }) = event
                        {
                            if event_tx.send(ConfigEvent::Updated).is_err() {
                                break;
                            }
                        }
                    }
                    _ = event_tx.closed() => break
                }
            }
        });

        Self {
            config,
            event_rx,
            path,
        }
    }

    pub fn get_config(&self) -> &Config {
        &self.config
    }

    pub async fn recv(&mut self) -> Option<ConfigEvent> {
        while let Some(event) = self.event_rx.recv().await {
            match event {
                ConfigEvent::Updated => {
                    if let Some(path) = &self.path
                        && let Ok(config_str) = fs::read_to_string(&path)
                    {
                        match toml::from_str::<Config>(&config_str) {
                            Ok(new_config) => {
                                self.config = new_config;
                                return Some(event);
                            }
                            Err(err) => tracing::warn!("Failed to parsed updated config: {}", err),
                        }
                    }
                }
            }
        }
        None
    }

    /// Saves a new default style, as chosen from the switcher's toolbar.
    pub fn set_style(&mut self, style: Style) {
        self.config.style = style;
        let Some(path) = &self.path else { return };
        let saved = fs::read_to_string(path)
            .ok()
            .and_then(|text| text.parse::<toml::Table>().ok())
            .unwrap_or_default();
        let mut table = saved;
        table.insert("style".to_owned(), toml::Value::String(style_name(style).to_owned()));
        if let Err(err) = fs::write(path, toml::to_string_pretty(&table).unwrap_or_default()) {
            tracing::warn!("Failed to save style: {}", err);
        }
    }

    pub fn requires_monitor_width(&self) -> bool {
        self.config.window.max_width <= 100
    }
}

fn style_name(style: Style) -> &'static str {
    match style {
        Style::Grid => "grid",
        Style::Icons => "icons",
        Style::Strip => "strip",
        Style::List => "list",
        Style::Carousel => "carousel",
        Style::Fan => "fan",
    }
}
