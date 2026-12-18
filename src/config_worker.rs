use std::{
    fs, io,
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

const CONFIG_FILE_NAME: &str = "faro.toml";

/// Reads the config at `path`. A missing file means all defaults and is not
/// created; keys absent from the file take their defaults.
pub fn load_config(path: &Path) -> anyhow::Result<Config> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(toml::from_str(&text)?),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Config::default()),
        Err(err) => Err(err.into()),
    }
}

/// Like `load_config`, but a file that cannot be read or parsed is logged and
/// replaced by defaults in memory. The file itself is never touched.
fn load_config_or_default(path: &Path) -> Config {
    load_config(path).unwrap_or_else(|err| {
        tracing::warn!("Error using config file {}: {}", path.display(), err);
        Config::default()
    })
}

/// Sets only the `style` key of the file at `path`, creating the file (and its
/// directory) if needed. Everything else the user wrote is kept as is. The
/// file is replaced atomically. When `path` is a symlink, the file it points
/// to is the one replaced, so the link stays, and the file keeps its
/// permissions.
pub fn save_style(path: &Path, style: Style) -> anyhow::Result<()> {
    let target = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let path = target.as_path();
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => String::new(),
        Err(err) => return Err(err.into()),
    };
    let mut doc = text
        .parse::<toml_edit::DocumentMut>()
        .context("config file is not valid TOML; not overwriting it")?;
    match doc.get_mut("style").and_then(toml_edit::Item::as_value_mut) {
        // Replacing the value in place keeps the spacing and any comment
        // after it on the line.
        Some(value) => {
            let decor = value.decor().clone();
            *value = style_name(style).into();
            *value.decor_mut() = decor;
        }
        None => doc["style"] = toml_edit::value(style_name(style)),
    }

    let dir = path.parent().context("config path has no parent directory")?;
    fs::create_dir_all(dir)?;
    let tmp = path.with_extension(format!("toml.tmp{}", std::process::id()));
    fs::write(&tmp, doc.to_string())?;
    if let Ok(metadata) = fs::metadata(path) {
        fs::set_permissions(&tmp, metadata.permissions())?;
    }
    if let Err(err) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(err.into());
    }
    Ok(())
}

impl ConfigHandle {
    fn get_config_file() -> Option<PathBuf> {
        crate::setup::config_home().map(|dir| dir.join("faro").join(CONFIG_FILE_NAME))
    }

    pub fn new() -> Self {
        let (event_tx, event_rx) = mpsc::unbounded_channel();

        let Some(config_path) = Self::get_config_file() else {
            tracing::warn!(
                "Config file location could not be determined (requires XDG_CONFIG_HOME or HOME)"
            );
            return ConfigHandle {
                config: Config::default(),
                path: None,
                event_rx,
            };
        };

        let config = load_config_or_default(&config_path);
        let path = Some(config_path.clone());

        tokio::spawn(async move {
            use notify::{Event, EventKind};

            let Some(config_dir) = config_path.parent().map(Path::to_path_buf) else {
                return;
            };
            // Watch the directory so a file created later is noticed too.
            if let Err(err) = fs::create_dir_all(&config_dir) {
                tracing::warn!("Failed to create config directory: {}", err);
                return;
            }

            let (tx, rx) = std::sync::mpsc::channel();

            let mut watcher = match notify::recommended_watcher(tx) {
                Ok(watcher) => watcher,
                Err(err) => {
                    tracing::warn!("Failed to watch config file! {}", err);
                    return;
                }
            };

            if let Err(err) = watcher.watch(&config_dir, notify::RecursiveMode::NonRecursive) {
                tracing::warn!("Failed to watch config directory: {}", err);
                return;
            };
            // A symlinked config file is edited where it points, so that
            // directory is watched too.
            let target = fs::canonicalize(&config_path).ok().filter(|t| *t != config_path);
            if let Some(target_dir) = target.as_deref().and_then(Path::parent)
                && let Err(err) = watcher.watch(target_dir, notify::RecursiveMode::NonRecursive)
            {
                tracing::warn!("Failed to watch {}: {}", target_dir.display(), err);
            }
            let names: Vec<_> = [Some(config_path.as_path()), target.as_deref()]
                .into_iter()
                .flatten()
                .filter_map(Path::file_name)
                .map(|name| name.to_os_string())
                .collect();

            let (async_tx, mut async_rx) = tokio::sync::mpsc::unbounded_channel();
            std::thread::spawn(move || {
                while let Ok(val) = rx.recv() {
                    if async_tx.send(val).is_err() {
                        break;
                    }
                }
            });

            // Keep the watcher alive for as long as events are consumed.
            let _watcher = watcher;
            loop {
                tokio::select! {
                    Some(event) = async_rx.recv() => {
                        if let Ok(Event { kind, paths, .. }) = event
                            && !matches!(kind, EventKind::Access(_))
                            && paths.iter().any(|p| p.file_name().is_some_and(|n| names.iter().any(|m| m == n)))
                            && event_tx.send(ConfigEvent::Updated).is_err()
                        {
                            break;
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
                    if let Some(path) = &self.path {
                        match load_config(path) {
                            Ok(new_config) => {
                                self.config = new_config;
                                return Some(event);
                            }
                            Err(err) => tracing::warn!("Failed to parse updated config: {}", err),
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
        if let Err(err) = save_style(path, style) {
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

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("faro-config-{}-{}", name, std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            TempDir(dir)
        }

        fn file(&self) -> PathBuf {
            self.0.join("faro.toml")
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn partial_file_uses_given_keys_and_defaults_for_the_rest() {
        let dir = TempDir::new("partial");
        fs::write(
            dir.file(),
            "style = \"fan\"\n[window]\npadding = 99\n[item]\nicon_size = 48\n",
        )
        .unwrap();

        let config = load_config(&dir.file()).unwrap();

        assert!(matches!(config.style, Style::Fan));
        assert_eq!(config.window.padding, 99);
        assert_eq!(config.window.max_width, 50);
        assert_eq!(config.item.icon_size, 48);
        assert_eq!(config.item.thumbnail_height, 130);
        assert!(matches!(config.render_backend, RenderBackend::Default));
    }

    #[test]
    fn missing_file_gives_defaults_and_creates_nothing() {
        let dir = TempDir::new("missing");

        let config = load_config_or_default(&dir.file());

        assert_eq!(config.window.padding, 18);
        assert!(matches!(config.render_backend, RenderBackend::Default));
        assert!(!dir.file().exists());
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 0);
    }

    #[test]
    fn set_style_on_missing_file_writes_only_the_style_key() {
        let dir = TempDir::new("set-missing");

        save_style(&dir.file(), Style::Carousel).unwrap();

        let table: toml::Table = fs::read_to_string(dir.file()).unwrap().parse().unwrap();
        assert_eq!(table.len(), 1);
        assert_eq!(table["style"].as_str(), Some("carousel"));
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 1, "temp file left behind");
    }

    #[test]
    fn set_style_keeps_comments_and_other_keys() {
        let dir = TempDir::new("set-existing");
        let original = "# my faro setup\nstyle = \"grid\"\n\n[window]\n# roomy\npadding = 30\n";
        fs::write(dir.file(), original).unwrap();

        save_style(&dir.file(), Style::List).unwrap();

        let text = fs::read_to_string(dir.file()).unwrap();
        assert!(text.contains("# my faro setup"));
        assert!(text.contains("# roomy"));
        let config = load_config(&dir.file()).unwrap();
        assert!(matches!(config.style, Style::List));
        assert_eq!(config.window.padding, 30);
        assert!(text.find("# my faro setup").unwrap() < text.find("style").unwrap());
    }

    #[test]
    fn set_style_adds_the_key_when_absent() {
        let dir = TempDir::new("set-add");
        fs::write(dir.file(), "[window]\npadding = 30\n").unwrap();

        save_style(&dir.file(), Style::Strip).unwrap();

        let config = load_config(&dir.file()).unwrap();
        assert!(matches!(config.style, Style::Strip));
        assert_eq!(config.window.padding, 30);
        assert_eq!(config.window.max_width, 50);
    }

    #[test]
    fn malformed_file_gives_defaults_and_is_left_untouched() {
        let dir = TempDir::new("malformed");
        let garbage = "style = = [oops\n";
        fs::write(dir.file(), garbage).unwrap();

        let config = load_config_or_default(&dir.file());
        assert_eq!(config.window.padding, 18);
        assert!(save_style(&dir.file(), Style::Fan).is_err());

        assert_eq!(fs::read_to_string(dir.file()).unwrap(), garbage);
    }

    #[test]
    fn saving_through_a_symlink_keeps_the_link_and_permissions() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let dir = TempDir::new("symlink");
        let real = dir.0.join("dotfiles.toml");
        fs::write(&real, "# mine\n").unwrap();
        fs::set_permissions(&real, fs::Permissions::from_mode(0o600)).unwrap();
        symlink(&real, dir.file()).unwrap();

        save_style(&dir.file(), Style::Fan).unwrap();

        assert!(fs::symlink_metadata(dir.file()).unwrap().file_type().is_symlink());
        let text = fs::read_to_string(&real).unwrap();
        assert!(text.contains("# mine") && text.contains("style = \"fan\""), "{text}");
        assert_eq!(fs::metadata(&real).unwrap().permissions().mode() & 0o777, 0o600);
    }

    #[test]
    fn set_style_keeps_a_comment_on_the_style_line() {
        let dir = TempDir::new("trailing");
        fs::write(dir.file(), "style = \"grid\"  # my pick\n").unwrap();
        save_style(&dir.file(), Style::Strip).unwrap();
        assert_eq!(fs::read_to_string(dir.file()).unwrap(), "style = \"strip\"  # my pick\n");
    }
}
