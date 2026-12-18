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
#[derive(Debug, Serialize, Deserialize, Clone, Copy, PartialEq)]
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
    /// Milliseconds an Alt+Tab waits before the switcher appears; a quicker
    /// tap switches without showing it. 0 shows it at once.
    pub show_delay: u32,
}

/// The switcher's maximum width, read from `window.max_width`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaxWidth {
    /// 0 to 100: a percentage of the monitor's width.
    Percent(u32),
    /// Above 100: an absolute width in pixels.
    Pixels(u32),
}

impl MaxWidth {
    /// The width in pixels, or `None` while a percentage has no monitor width to apply to.
    pub fn resolve(self, monitor_width: u32) -> Option<u32> {
        match self {
            MaxWidth::Pixels(px) => Some(px),
            MaxWidth::Percent(percent) => Some(monitor_width * percent / 100).filter(|&px| px > 0),
        }
    }
}

impl WindowConfig {
    pub fn max_width(&self) -> MaxWidth {
        if self.max_width <= 100 {
            MaxWidth::Percent(self.max_width)
        } else {
            MaxWidth::Pixels(self.max_width)
        }
    }
}

impl Default for WindowConfig {
    fn default() -> Self {
        Self {
            padding: 18,
            border_radius: 14.0,
            gap: [14, 14],
            max_width: 50,
            blur: true,
            show_delay: 150,
        }
    }
}

#[derive(Debug, Serialize, Deserialize, Clone, Copy, PartialEq)]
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

#[derive(Debug, Default, Serialize, Deserialize, Clone, Copy, PartialEq)]
pub enum RenderBackend {
    #[default]
    Default,
    Vulkan,
    Gl,
    Software,
}

impl From<RenderBackend> for Backends {
    fn from(val: RenderBackend) -> Self {
        match val {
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
#[derive(Default, Debug, Serialize, Deserialize, Clone, PartialEq)]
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
    /// COSMIC's accent color or light/dark mode changed.
    ThemeChanged,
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

/// Sets the style, as chosen from the switcher's toolbar; see `set_config_value`.
pub fn save_style(path: &Path, style: Style) -> anyhow::Result<()> {
    set_config_value(path, &["style"], serialized_name(&style).into()).map(drop)
}

/// Sets the value at `keys` (e.g. `["window", "padding"]`) in the file at
/// `path`, creating the file, its directory and any missing tables. Everything
/// else the user wrote is kept as is. The file is replaced atomically, and a
/// file that is not valid TOML is left alone. When `path` is a symlink, the
/// file it points to is the one replaced, so the link stays, and the file
/// keeps its permissions. Returns the metadata of the file as written, so
/// the caller can tell its own write from a later one.
pub fn set_config_value(path: &Path, keys: &[&str], new: toml_edit::Value) -> anyhow::Result<fs::Metadata> {
    let (last, parents) = keys.split_last().context("no key to set")?;
    edit_config(path, |doc| {
        // `TableLike` covers inline tables (`window = { padding = 30 }`) too.
        let mut table: &mut dyn toml_edit::TableLike = doc.as_table_mut();
        for key in parents {
            if table.get(key).is_none() {
                table.insert(key, toml_edit::Item::Table(toml_edit::Table::new()));
            }
            table = table
                .get_mut(key)
                .and_then(toml_edit::Item::as_table_like_mut)
                .with_context(|| format!("`{key}` in the config file is not a table"))?;
        }
        match table.get_mut(last).and_then(toml_edit::Item::as_value_mut) {
            // Replacing the value in place keeps the spacing and any comment
            // after it on the line.
            Some(value) => {
                let decor = value.decor().clone();
                *value = new;
                *value.decor_mut() = decor;
            }
            None => {
                table.insert(last, toml_edit::Item::Value(new));
            }
        }
        Ok(())
    })
}

/// The top-level keys Faro reads; the rest of a config file is the user's.
const OWNED_KEYS: [&str; 5] = ["render_backend", "style", "window", "item", "pinned"];

/// Removes every key Faro owns from the file, so each takes its default.
/// Keys Faro does not know and their comments stay; a comment written
/// directly above a removed key goes with it. A missing file stays missing.
pub fn reset_config(path: &Path) -> anyhow::Result<()> {
    if !path.exists() {
        return Ok(());
    }
    edit_config(path, |doc| {
        for key in OWNED_KEYS {
            doc.remove(key);
        }
        Ok(())
    })
    .map(drop)
}

/// Parses the file (empty when missing), applies `edit`, and writes the
/// result back as `set_config_value` describes.
fn edit_config(
    path: &Path,
    edit: impl FnOnce(&mut toml_edit::DocumentMut) -> anyhow::Result<()>,
) -> anyhow::Result<fs::Metadata> {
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
    edit(&mut doc)?;

    crate::fs_util::replace_atomically(path, doc.to_string().as_bytes())
}

/// The config file's path for the current user (`$XDG_CONFIG_HOME/faro/faro.toml`).
pub fn config_file_path() -> Option<PathBuf> {
    crate::paths::config_home().map(|dir| dir.join("faro").join(CONFIG_FILE_NAME))
}

impl Default for ConfigHandle {
    fn default() -> Self {
        Self::new()
    }
}

impl ConfigHandle {
    pub fn new() -> Self {
        let (event_tx, event_rx) = mpsc::unbounded_channel();

        let Some(config_path) = config_file_path() else {
            tracing::warn!("Config file location could not be determined (requires XDG_CONFIG_HOME or HOME)");
            return ConfigHandle {
                config: Config::default(),
                path: None,
                event_rx,
            };
        };

        let config = load_config_or_default(&config_path);
        let path = Some(config_path.clone());

        tokio::spawn(async move {
            use notify::Event;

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
            // COSMIC's theme files live under the desktop's config directory.
            if let Some(cosmic_dir) = crate::theme::cosmic_config_dir()
                && cosmic_dir.is_dir()
                && let Err(err) = watcher.watch(&cosmic_dir, notify::RecursiveMode::Recursive)
            {
                tracing::warn!("Failed to watch {}: {}", cosmic_dir.display(), err);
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
                        let Ok(Event { kind, paths, .. }) = event else { continue };
                        let change = if is_config_change(&kind, &paths, &names) {
                            ConfigEvent::Updated
                        } else if crate::theme::is_theme_change(&kind, &paths) {
                            ConfigEvent::ThemeChanged
                        } else {
                            continue;
                        };
                        if event_tx.send(change).is_err() {
                            break;
                        }
                    }
                    _ = event_tx.closed() => break
                }
            }
        });

        Self { config, event_rx, path }
    }

    pub fn get_config(&self) -> &Config {
        &self.config
    }

    pub async fn recv(&mut self) -> Option<ConfigEvent> {
        while let Some(event) = self.event_rx.recv().await {
            match event {
                ConfigEvent::ThemeChanged => return Some(event),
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
        matches!(self.config.window.max_width(), MaxWidth::Percent(_))
    }
}

/// How serde writes a unit enum value in the config file (`Style::Fan` is `"fan"`).
pub fn serialized_name<T: Serialize>(value: &T) -> String {
    match toml::Value::try_from(value) {
        Ok(toml::Value::String(name)) => name,
        other => panic!("not a unit enum value: {other:?}"),
    }
}

/// Whether a file-system event touches the config file: anything but a plain
/// read, on a path whose file name is one of the watched `names`.
fn is_config_change(kind: &notify::EventKind, paths: &[std::path::PathBuf], names: &[std::ffi::OsString]) -> bool {
    !matches!(kind, notify::EventKind::Access(_))
        && paths
            .iter()
            .any(|p| p.file_name().is_some_and(|n| names.iter().any(|m| m == n)))
}

#[cfg(test)]
mod tests {
    use notify::{
        EventKind,
        event::{AccessKind, CreateKind, ModifyKind, RemoveKind},
    };
    use std::{ffi::OsString, path::PathBuf};

    fn names() -> Vec<OsString> {
        vec![OsString::from("faro.toml")]
    }

    #[test]
    fn writes_creates_and_removals_of_the_config_file_count_as_changes() {
        let paths = [PathBuf::from("/cfg/faro/faro.toml")];
        for kind in [
            EventKind::Modify(ModifyKind::Any),
            EventKind::Create(CreateKind::File),
            EventKind::Remove(RemoveKind::File),
        ] {
            assert!(super::is_config_change(&kind, &paths, &names()), "{kind:?}");
        }
    }

    #[test]
    fn reading_the_config_file_is_not_a_change() {
        let paths = [PathBuf::from("/cfg/faro/faro.toml")];
        assert!(!super::is_config_change(
            &EventKind::Access(AccessKind::Any),
            &paths,
            &names()
        ));
    }

    #[test]
    fn events_on_other_files_in_the_directory_are_not_changes() {
        let paths = [PathBuf::from("/cfg/faro/other.toml"), PathBuf::from("/cfg/faro")];
        assert!(!super::is_config_change(
            &EventKind::Modify(ModifyKind::Any),
            &paths,
            &names()
        ));
    }

    #[test]
    fn one_matching_path_among_several_is_enough() {
        let paths = [
            PathBuf::from("/cfg/faro/faro.toml.tmp"),
            PathBuf::from("/other/faro.toml"),
        ];
        assert!(super::is_config_change(
            &EventKind::Modify(ModifyKind::Any),
            &paths,
            &names()
        ));
    }

    #[test]
    fn faro_owns_exactly_the_top_level_keys_of_its_config() {
        let table = toml::Value::try_from(Config::default()).unwrap();
        let mut keys: Vec<&str> = table.as_table().unwrap().keys().map(String::as_str).collect();
        let mut owned = OWNED_KEYS.to_vec();
        keys.sort();
        owned.sort();
        assert_eq!(keys, owned);
    }

    #[test]
    fn enum_values_are_written_under_their_serde_names() {
        assert_eq!(serialized_name(&Style::Carousel), "carousel");
        assert_eq!(serialized_name(&RenderBackend::Gl), "Gl");
    }

    #[test]
    fn max_width_is_a_percentage_up_to_100_and_pixels_above() {
        let width = |max_width| {
            WindowConfig {
                max_width,
                ..WindowConfig::default()
            }
            .max_width()
        };
        assert_eq!(width(0), MaxWidth::Percent(0));
        assert_eq!(width(100), MaxWidth::Percent(100));
        assert_eq!(width(101), MaxWidth::Pixels(101));
        assert_eq!(width(1920), MaxWidth::Pixels(1920));
    }

    #[test]
    fn max_width_resolves_against_the_monitor() {
        assert_eq!(MaxWidth::Percent(50).resolve(2000), Some(1000));
        assert_eq!(MaxWidth::Percent(50).resolve(0), None);
        assert_eq!(MaxWidth::Percent(0).resolve(2000), None);
        assert_eq!(MaxWidth::Pixels(700).resolve(0), Some(700));
    }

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
        assert_eq!(
            fs::read_to_string(dir.file()).unwrap(),
            "style = \"strip\"  # my pick\n"
        );
    }

    #[test]
    fn nested_key_is_added_to_an_existing_table_keeping_neighbors() {
        let dir = TempDir::new("nested");
        fs::write(dir.file(), "[window]\n# roomy\npadding = 30\n").unwrap();

        set_config_value(&dir.file(), &["window", "border_radius"], 6.0.into()).unwrap();

        let text = fs::read_to_string(dir.file()).unwrap();
        assert!(text.contains("# roomy"), "{text}");
        let config = load_config(&dir.file()).unwrap();
        assert_eq!(config.window.padding, 30);
        assert_eq!(config.window.border_radius, 6.0);
    }

    #[test]
    fn nested_key_creates_its_table_in_a_missing_file() {
        let dir = TempDir::new("nested-new");

        set_config_value(&dir.file(), &["item", "icon_size"], 40.into()).unwrap();

        let config = load_config(&dir.file()).unwrap();
        assert_eq!(config.item.icon_size, 40);
        assert_eq!(config.item.padding, 8);
    }

    #[test]
    fn nested_key_replaced_in_place_keeps_its_trailing_comment() {
        let dir = TempDir::new("nested-replace");
        fs::write(dir.file(), "[window]\npadding = 30  # tight\n").unwrap();

        set_config_value(&dir.file(), &["window", "padding"], 12.into()).unwrap();

        assert_eq!(
            fs::read_to_string(dir.file()).unwrap(),
            "[window]\npadding = 12  # tight\n"
        );
    }

    #[test]
    fn arrays_are_written_as_toml_arrays() {
        let dir = TempDir::new("arrays");
        let mut gap = toml_edit::Array::new();
        gap.push(20);
        gap.push(8);
        let mut pinned = toml_edit::Array::new();
        pinned.push("firefox");
        pinned.push("org.gnome.Nautilus");

        set_config_value(&dir.file(), &["window", "gap"], gap.into()).unwrap();
        set_config_value(&dir.file(), &["pinned"], pinned.into()).unwrap();

        let config = load_config(&dir.file()).unwrap();
        assert_eq!(config.window.gap, [20, 8]);
        assert_eq!(config.pinned, ["firefox", "org.gnome.Nautilus"]);
    }

    #[test]
    fn a_key_path_through_a_non_table_is_an_error_and_the_file_is_untouched() {
        let dir = TempDir::new("not-table");
        fs::write(dir.file(), "window = 3\n").unwrap();

        assert!(set_config_value(&dir.file(), &["window", "padding"], 1.into()).is_err());

        assert_eq!(fs::read_to_string(dir.file()).unwrap(), "window = 3\n");
    }

    #[test]
    fn nested_write_refuses_a_malformed_file() {
        let dir = TempDir::new("nested-malformed");
        fs::write(dir.file(), "[window\npadding = \n").unwrap();

        assert!(set_config_value(&dir.file(), &["window", "padding"], 1.into()).is_err());

        assert_eq!(fs::read_to_string(dir.file()).unwrap(), "[window\npadding = \n");
    }

    #[test]
    fn a_write_returns_the_metadata_of_the_file_it_wrote() {
        use std::os::unix::fs::MetadataExt;
        let dir = TempDir::new("returned-metadata");
        fs::write(dir.file(), "style = \"grid\"\n").unwrap();
        let before = fs::metadata(dir.file()).unwrap();

        let written = set_config_value(&dir.file(), &["style"], "fan".into()).unwrap();

        let now = fs::metadata(dir.file()).unwrap();
        assert_eq!((written.ino(), written.len()), (now.ino(), now.len()));
        assert_ne!(
            written.ino(),
            before.ino(),
            "the file is replaced, not rewritten in place"
        );
    }

    #[test]
    fn a_key_in_an_inline_table_is_edited_in_place() {
        let dir = TempDir::new("inline");
        fs::write(dir.file(), "window = { padding = 30, max_width = 70 }\n").unwrap();

        set_config_value(&dir.file(), &["window", "padding"], 12.into()).unwrap();
        set_config_value(&dir.file(), &["window", "blur"], false.into()).unwrap();

        let config = load_config(&dir.file()).unwrap();
        assert_eq!(config.window.padding, 12);
        assert_eq!(config.window.max_width, 70);
        assert!(!config.window.blur);
    }

    #[test]
    fn show_delay_defaults_to_150_ms_and_is_read_from_the_file() {
        assert_eq!(Config::default().window.show_delay, 150);
        let dir = TempDir::new("show-delay");
        fs::write(dir.file(), "[window]\nshow_delay = 0\n").unwrap();
        assert_eq!(load_config(&dir.file()).unwrap().window.show_delay, 0);
        fs::write(dir.file(), "[window]\nshow_delay = 400\n").unwrap();
        assert_eq!(load_config(&dir.file()).unwrap().window.show_delay, 400);
        fs::write(dir.file(), "[window]\npadding = 3\n").unwrap();
        assert_eq!(load_config(&dir.file()).unwrap().window.show_delay, 150);
    }

    #[test]
    fn reset_removes_faro_keys_and_keeps_comments_and_foreign_keys() {
        let dir = TempDir::new("reset");
        fs::write(
            dir.file(),
            "# my setup\nextra = 1\nstyle = \"fan\"\npinned = [\"a\"]\nrender_backend = \"Gl\"\n\n[window]\npadding = 40\n\n[item]\nicon_size = 64\n",
        )
        .unwrap();

        reset_config(&dir.file()).unwrap();

        let text = fs::read_to_string(dir.file()).unwrap();
        assert!(text.contains("# my setup") && text.contains("extra = 1"), "{text}");
        let config = load_config(&dir.file()).unwrap();
        assert_eq!(config, Config::default());
    }

    #[test]
    fn reset_does_not_create_a_missing_file() {
        let dir = TempDir::new("reset-missing");
        reset_config(&dir.file()).unwrap();
        assert!(!dir.file().exists());
    }
}
