//! The settings window's state changes, free of any UI toolkit: what each
//! control edits, its limits, and how the pinned list and app picker behave.

use std::{
    fs, io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    time::SystemTime,
};

use faro::{
    config_worker::{self, Config, MaxWidth, RenderBackend, WindowConfig},
    fs_util,
    ipc::Style,
};

/// A numeric setting, edited with a spin button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NumField {
    MaxWidth,
    WindowPadding,
    WindowRadius,
    GapHorizontal,
    GapVertical,
    CardPadding,
    CardRadius,
    BorderWidth,
    IconSize,
    ThumbnailHeight,
    ShowDelay,
}

impl NumField {
    pub const APPEARANCE: [NumField; 9] = [
        NumField::WindowPadding,
        NumField::WindowRadius,
        NumField::GapHorizontal,
        NumField::GapVertical,
        NumField::CardPadding,
        NumField::CardRadius,
        NumField::BorderWidth,
        NumField::IconSize,
        NumField::ThumbnailHeight,
    ];

    pub fn label(self) -> &'static str {
        match self {
            NumField::MaxWidth => "Max width",
            NumField::WindowPadding => "Window padding",
            NumField::WindowRadius => "Window corner radius",
            NumField::GapHorizontal => "Horizontal gap",
            NumField::GapVertical => "Vertical gap",
            NumField::CardPadding => "Card padding",
            NumField::CardRadius => "Card corner radius",
            NumField::BorderWidth => "Border width",
            NumField::IconSize => "Icon size",
            NumField::ThumbnailHeight => "Thumbnail height",
            NumField::ShowDelay => "Show delay",
        }
    }

    /// Smallest and largest value the spin button allows; Max width's range
    /// follows its unit.
    pub fn range(self, config: &Config) -> (i32, i32) {
        match self {
            NumField::MaxWidth => match width_unit(config.window.max_width) {
                WidthUnit::Percent => (1, 100),
                WidthUnit::Pixels => (101, 10_000),
            },
            NumField::WindowPadding | NumField::CardPadding => (0, 100),
            NumField::WindowRadius | NumField::CardRadius => (0, 60),
            NumField::GapHorizontal | NumField::GapVertical => (0, 100),
            NumField::BorderWidth => (0, 12),
            NumField::IconSize => (8, 128),
            NumField::ThumbnailHeight => (40, 600),
            NumField::ShowDelay => (0, 1000),
        }
    }

    pub fn step(self, config: &Config) -> i32 {
        match self {
            NumField::MaxWidth => match width_unit(config.window.max_width) {
                WidthUnit::Percent => 5,
                WidthUnit::Pixels => 50,
            },
            NumField::ThumbnailHeight => 10,
            NumField::ShowDelay => 25,
            _ => 1,
        }
    }

    /// The value as the file has it, even when it lies outside `range`. A radius
    /// the file leaves out reads as the COSMIC theme's.
    pub fn get(self, config: &Config) -> i32 {
        let theme = faro::theme::Palette::load;
        let value = match self {
            NumField::MaxWidth => i64::from(config.window.max_width),
            NumField::WindowPadding => i64::from(config.window.padding),
            NumField::WindowRadius => config
                .window
                .border_radius
                .unwrap_or_else(|| theme().window_radius)
                .round() as i64,
            NumField::GapHorizontal => i64::from(config.window.gap[0]),
            NumField::GapVertical => i64::from(config.window.gap[1]),
            NumField::CardPadding => i64::from(config.item.padding),
            NumField::CardRadius => config.item.border_radius.unwrap_or_else(|| theme().item_radius).round() as i64,
            NumField::BorderWidth => i64::from(config.item.border_width),
            NumField::IconSize => i64::from(config.item.icon_size),
            NumField::ThumbnailHeight => i64::from(config.item.thumbnail_height),
            NumField::ShowDelay => i64::from(config.window.show_delay),
        };
        value.clamp(0, i64::from(i32::MAX)) as i32
    }

    /// Stores `value` in `config`, within `range` widened to include the
    /// value the file has now, so a custom value is stepped from, not snapped.
    pub fn set(self, config: &mut Config, value: i32) {
        let (min, max) = self.range(config);
        let current = self.get(config);
        let value = value.clamp(min.min(current), max.max(current)).max(0);
        match self {
            NumField::MaxWidth => config.window.max_width = value as u32,
            NumField::WindowPadding => config.window.padding = value as u32,
            NumField::WindowRadius => config.window.border_radius = Some(value as f32),
            NumField::GapHorizontal => config.window.gap[0] = value as u32,
            NumField::GapVertical => config.window.gap[1] = value as u32,
            NumField::CardPadding => config.item.padding = value as u32,
            NumField::CardRadius => config.item.border_radius = Some(value as f32),
            NumField::BorderWidth => config.item.border_width = value as u32,
            NumField::IconSize => config.item.icon_size = value as u32,
            NumField::ThumbnailHeight => config.item.thumbnail_height = value as u32,
            NumField::ShowDelay => config.window.show_delay = value as u32,
        }
    }

    /// The key and value to write to the file once `config` holds the new
    /// value. The two gaps share one array key, so it is written whole.
    pub fn edit(self, config: &Config) -> (&'static [&'static str], toml_edit::Value) {
        match self {
            NumField::MaxWidth => (&["window", "max_width"], i64::from(config.window.max_width).into()),
            NumField::WindowPadding => (&["window", "padding"], i64::from(config.window.padding).into()),
            NumField::WindowRadius => (
                &["window", "border_radius"],
                f64::from(config.window.border_radius.unwrap_or_default()).into(),
            ),
            NumField::GapHorizontal | NumField::GapVertical => {
                let gap: toml_edit::Array = config.window.gap.iter().map(|g| i64::from(*g)).collect();
                (&["window", "gap"], gap.into())
            }
            NumField::CardPadding => (&["item", "padding"], i64::from(config.item.padding).into()),
            NumField::CardRadius => (
                &["item", "border_radius"],
                f64::from(config.item.border_radius.unwrap_or_default()).into(),
            ),
            NumField::BorderWidth => (&["item", "border_width"], i64::from(config.item.border_width).into()),
            NumField::IconSize => (&["item", "icon_size"], i64::from(config.item.icon_size).into()),
            NumField::ThumbnailHeight => (
                &["item", "thumbnail_height"],
                i64::from(config.item.thumbnail_height).into(),
            ),
            NumField::ShowDelay => (&["window", "show_delay"], i64::from(config.window.show_delay).into()),
        }
    }
}

/// What `max_width` counts in: 1 to 100 is a percentage of the screen,
/// above 100 is pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WidthUnit {
    Percent,
    Pixels,
}

impl WidthUnit {
    pub const NAMES: [&str; 2] = ["% of screen", "Pixels"];
    /// Width chosen when the user switches to the unit.
    const DEFAULT_PERCENT: u32 = 50;
    const DEFAULT_PIXELS: u32 = 1200;

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn at(index: usize) -> Option<WidthUnit> {
        [WidthUnit::Percent, WidthUnit::Pixels].get(index).copied()
    }
}

pub fn width_unit(max_width: u32) -> WidthUnit {
    match (WindowConfig {
        max_width,
        ..WindowConfig::default()
    })
    .max_width()
    {
        MaxWidth::Percent(_) => WidthUnit::Percent,
        MaxWidth::Pixels(_) => WidthUnit::Pixels,
    }
}

pub const LAYOUT_NAMES: [&str; 6] = ["Grid", "Icons", "Strip", "List", "Carousel", "Fan"];

pub fn layout_index(style: Style) -> usize {
    Style::ALL.iter().position(|s| *s == style).unwrap_or(0)
}

pub fn layout_at(index: usize) -> Option<Style> {
    Style::ALL.get(index).copied()
}

/// The choices under "Graphics". OpenGL has no entry of its own: a file that names it reads as the graphics card.
pub const GRAPHICS_NAMES: [&str; 3] = ["Automatic", "Processor", "Graphics card"];

const GRAPHICS: [RenderBackend; 3] = [RenderBackend::Default, RenderBackend::Software, RenderBackend::Vulkan];

pub fn graphics_index(backend: RenderBackend) -> usize {
    match backend {
        RenderBackend::Default => 0,
        RenderBackend::Software => 1,
        RenderBackend::Vulkan | RenderBackend::Gl => 2,
    }
}

pub fn graphics_at(index: usize) -> Option<RenderBackend> {
    GRAPHICS.get(index).copied()
}

/// Swaps the entry at `index` with the one above it. False when it is
/// already first or out of range.
pub fn move_up(list: &mut [String], index: usize) -> bool {
    if index == 0 || index >= list.len() {
        return false;
    }
    list.swap(index, index - 1);
    true
}

/// Swaps the entry at `index` with the one below it. False when it is
/// already last or out of range.
pub fn move_down(list: &mut [String], index: usize) -> bool {
    if index + 1 >= list.len() {
        return false;
    }
    list.swap(index, index + 1);
    true
}

pub fn remove(list: &mut Vec<String>, index: usize) -> bool {
    if index >= list.len() {
        return false;
    }
    list.remove(index);
    true
}

/// Appends `app_id` unless it is empty or already pinned.
pub fn add(list: &mut Vec<String>, app_id: &str) -> bool {
    if app_id.is_empty() || list.iter().any(|id| id == app_id) {
        return false;
    }
    list.push(app_id.to_owned());
    true
}

/// Puts `app_id` at `index`, or at the end of a list that has become shorter.
pub fn insert(list: &mut Vec<String>, app_id: &str, index: usize) -> bool {
    if app_id.is_empty() || list.iter().any(|id| id == app_id) {
        return false;
    }
    list.insert(index.min(list.len()), app_id.to_owned());
    true
}

/// An installed app the picker offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppChoice {
    pub app_id: String,
    pub name: String,
    pub icon: Option<PathBuf>,
}

/// Sets the icon of each app in `apps` that `icons` has an entry for.
pub fn fill_icons(apps: &mut [AppChoice], icons: Vec<(String, Option<PathBuf>)>) {
    let mut icons: std::collections::HashMap<_, _> = icons.into_iter().collect();
    for app in apps {
        if let Some(icon) = icons.remove(&app.app_id) {
            app.icon = icon;
        }
    }
}

/// The apps whose name or id contains `query` (ignoring case), minus the
/// ones already pinned, ordered by name.
pub fn matching_apps<'a>(apps: &'a [AppChoice], query: &str, pinned: &[String]) -> Vec<&'a AppChoice> {
    let query = query.trim().to_lowercase();
    let mut found: Vec<&AppChoice> = apps
        .iter()
        .filter(|app| !pinned.contains(&app.app_id))
        .filter(|app| app.name.to_lowercase().contains(&query) || app.app_id.to_lowercase().contains(&query))
        .collect();
    found.sort_by_key(|app| app.name.to_lowercase());
    found
}

/// A change to the pinned list, naming the app it concerns so it still means
/// the same row if the list changed since the window last looked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PinOp {
    Up(String),
    Down(String),
    Remove(String),
    Add(String),
    /// At a place in the list.
    Insert(String, usize),
}

impl PinOp {
    fn apply(&self, list: &mut Vec<String>) -> bool {
        fn position(list: &[String], app_id: &str) -> Option<usize> {
            list.iter().position(|id| id == app_id)
        }
        match self {
            PinOp::Up(app_id) => position(list, app_id).is_some_and(|i| move_up(list, i)),
            PinOp::Down(app_id) => position(list, app_id).is_some_and(|i| move_down(list, i)),
            PinOp::Remove(app_id) => position(list, app_id).is_some_and(|i| remove(list, i)),
            PinOp::Add(app_id) => add(list, app_id),
            PinOp::Insert(app_id, index) => insert(list, app_id, *index),
        }
    }
}

fn stamp_from(meta: &fs::Metadata) -> Stamp {
    Some((meta.modified().ok()?, meta.len(), meta.ino()))
}

/// A key to write and its value.
type Edit = (&'static [&'static str], toml_edit::Value);

/// Modification time, size and inode of the config file, to notice outside
/// edits. Writers replace the file by renaming a new one into place, so the
/// inode changes even when the size and the time do not.
type Stamp = Option<(SystemTime, u64, u64)>;

/// The config file as the window sees it. Every edit first re-reads the file
/// and applies the change to what it holds now, so a stale copy is never
/// written back; while the file cannot be read as a config, edits are refused
/// and `banner` says why.
pub struct Store {
    path: Option<PathBuf>,
    config: Config,
    load_error: Option<String>,
    action_error: Option<String>,
    stamp: Stamp,
}

impl Store {
    pub fn open(path: Option<PathBuf>) -> Self {
        let mut store = Store {
            path,
            config: Config::default(),
            load_error: None,
            action_error: None,
            stamp: None,
        };
        store.load();
        store
    }

    /// What the controls show: the file's last successful read.
    pub fn config(&self) -> &Config {
        &self.config
    }

    /// The problem to show above the settings, if any. A file that cannot be
    /// loaded stays reported until a load succeeds.
    pub fn banner(&self) -> Option<&str> {
        self.load_error.as_deref().or(self.action_error.as_deref())
    }

    /// Shows an error from outside the store (a failed action) in the banner.
    pub fn report(&mut self, error: Option<String>) {
        self.action_error = error;
    }

    fn stamp_of(&self) -> Stamp {
        stamp_from(&fs::metadata(self.path.as_ref()?).ok()?)
    }

    /// Reads the file. On failure the previous config stays on display and
    /// `load_error` explains. Returns whether the read succeeded.
    fn load(&mut self) -> bool {
        let Some(path) = &self.path else {
            self.load_error = Some("No config directory: set XDG_CONFIG_HOME or HOME.".into());
            return false;
        };
        self.stamp = self.stamp_of();
        match config_worker::load_config(path) {
            Ok(config) => {
                self.config = config;
                self.load_error = None;
                true
            }
            Err(err) => {
                // A TOML error ends with a line break.
                let reason = format!("{err:#}");
                self.load_error = Some(format!("Not using {}: {}", path.display(), reason.trim_end()));
                false
            }
        }
    }

    /// Re-reads the file when it changed since the last read or write.
    /// Returns whether it did.
    pub fn refresh_if_changed(&mut self) -> bool {
        if self.stamp_of() == self.stamp {
            return false;
        }
        self.load();
        true
    }

    /// Applies `change` to the file's current config and writes the key it
    /// names. Refused while the file cannot be loaded.
    fn apply(&mut self, change: impl FnOnce(&mut Config) -> Option<Edit>) {
        if !self.load() {
            return;
        }
        let mut fresh = self.config.clone();
        let Some((keys, value)) = change(&mut fresh) else {
            return;
        };
        let path = self.path.clone().expect("a loaded config has a path");
        match config_worker::set_config_value(&path, keys, value) {
            Ok(written) => {
                self.config = fresh;
                self.action_error = None;
                self.stamp = stamp_from(&written);
            }
            Err(err) => self.action_error = Some(format!("{err:#}")),
        }
    }

    pub fn set_number(&mut self, field: NumField, value: i32) {
        self.apply(|config| {
            field.set(config, value);
            Some(field.edit(config))
        });
    }

    /// Switches Max width between percent and pixels.
    pub fn set_width_unit(&mut self, unit: WidthUnit) {
        self.apply(|config| {
            if width_unit(config.window.max_width) == unit {
                return None;
            }
            config.window.max_width = match unit {
                WidthUnit::Percent => WidthUnit::DEFAULT_PERCENT,
                WidthUnit::Pixels => WidthUnit::DEFAULT_PIXELS,
            };
            Some(NumField::MaxWidth.edit(config))
        });
    }

    pub fn pins(&mut self, op: PinOp) {
        self.apply(|config| {
            if !op.apply(&mut config.pinned) {
                return None;
            }
            let pinned: toml_edit::Array = config.pinned.iter().map(String::as_str).collect();
            Some((&["pinned"], pinned.into()))
        });
    }

    pub fn set_style(&mut self, style: Style) {
        self.apply(|config| {
            config.style = style;
            Some((&["style"], config_worker::serialized_name(&style).into()))
        });
    }

    pub fn set_blur(&mut self, on: bool) {
        self.apply(|config| {
            config.window.blur = on;
            Some((&["window", "blur"], on.into()))
        });
    }

    pub fn set_backend(&mut self, backend: RenderBackend) {
        self.apply(|config| {
            // Choosing the entry already shown keeps what the file says.
            if graphics_index(config.render_backend) == graphics_index(backend) {
                return None;
            }
            config.render_backend = backend;
            Some((&["render_backend"], config_worker::serialized_name(&backend).into()))
        });
    }

    /// Removes every key Faro owns. This works on a file that parses as TOML
    /// but holds a bad value, which is how such a file gets fixed.
    ///
    /// The file as it was is first copied beside itself, and stays there until
    /// `undo_reset` or `forget_reset`, also across a restart. While a copy is
    /// there a further reset keeps it, so undo goes back to before the first.
    /// Returns whether there is something to undo.
    pub fn reset(&mut self) -> bool {
        let Some(path) = self.path.clone() else {
            self.load();
            return false;
        };
        let pending = self.reset_pending();
        let result = fs::read(&path).map_or_else(
            |err| match err.kind() {
                io::ErrorKind::NotFound => Ok(false),
                _ => Err(err.into()),
            },
            |before| -> anyhow::Result<bool> {
                if !pending {
                    keep_copy(&path)?;
                }
                let changed = config_worker::reset_config(&path).and_then(|()| Ok(fs::read(&path)? != before));
                if !pending && !matches!(changed, Ok(true)) {
                    self.forget_reset();
                }
                changed
            },
        );
        self.action_error = result.as_ref().err().map(|err| format!("{err:#}"));
        self.load();
        result.is_ok() && self.reset_pending()
    }

    /// Whether a reset can still be undone.
    pub fn reset_pending(&self) -> bool {
        self.copy_path().is_some_and(|copy| copy.exists())
    }

    /// Puts the file back exactly as it was before the reset.
    pub fn undo_reset(&mut self) {
        let (Some(path), Some(copy)) = (self.path.clone(), self.copy_path()) else {
            return;
        };
        let restored = fs::read(&copy)
            .map_err(anyhow::Error::from)
            .and_then(|old| fs_util::replace_atomically(&path, &old));
        match restored {
            Ok(_) => {
                self.forget_reset();
                self.action_error = None;
            }
            Err(err) => self.action_error = Some(format!("{err:#}")),
        }
        self.load();
    }

    /// Drops the copy: the reset stays.
    pub fn forget_reset(&mut self) {
        if let Some(copy) = self.copy_path() {
            let _ = fs::remove_file(copy);
        }
    }

    fn copy_path(&self) -> Option<PathBuf> {
        Some(beside(self.path.as_ref()?, ".before-reset"))
    }
}

/// `path` with `suffix` added to its file name.
fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// Copies the file at `path`, with its permissions, to the name `reset` keeps.
/// The copy appears whole or not at all.
fn keep_copy(path: &Path) -> anyhow::Result<()> {
    let part = beside(path, ".before-reset.tmp");
    fs::copy(path, &part)?;
    fs::rename(&part, beside(path, ".before-reset"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn moving_swaps_neighbors_and_stops_at_the_ends() {
        let mut list = ids(&["a", "b", "c"]);
        assert!(move_up(&mut list, 2));
        assert_eq!(list, ids(&["a", "c", "b"]));
        assert!(move_down(&mut list, 0));
        assert_eq!(list, ids(&["c", "a", "b"]));
        assert!(move_down(&mut list, 1));
        assert_eq!(list, ids(&["c", "b", "a"]));
        assert!(move_up(&mut list, 1));
        assert_eq!(list, ids(&["b", "c", "a"]));
        assert!(move_down(&mut list, 1));
        assert!(!move_up(&mut list, 0));
        assert!(!move_down(&mut list, 2));
        assert!(!move_up(&mut list, 9));
        assert!(!move_down(&mut list, 9));
        assert_eq!(list, ids(&["b", "a", "c"]));
    }

    #[test]
    fn remove_drops_only_that_entry() {
        let mut list = ids(&["a", "b", "c"]);
        assert!(remove(&mut list, 1));
        assert_eq!(list, ids(&["a", "c"]));
        assert!(!remove(&mut list, 2));
        assert_eq!(list, ids(&["a", "c"]));
    }

    #[test]
    fn add_appends_and_refuses_duplicates_and_empty_ids() {
        let mut list = ids(&["a"]);
        assert!(add(&mut list, "b"));
        assert!(!add(&mut list, "a"));
        assert!(!add(&mut list, ""));
        assert_eq!(list, ids(&["a", "b"]));
    }

    fn apps() -> Vec<AppChoice> {
        [
            ("org.mozilla.firefox", "Firefox"),
            ("kitty", "kitty"),
            ("org.gnome.Nautilus", "Files"),
            ("zed", "Zed"),
        ]
        .into_iter()
        .map(|(app_id, name)| AppChoice {
            app_id: app_id.into(),
            name: name.into(),
            icon: None,
        })
        .collect()
    }

    #[test]
    fn the_picker_matches_name_or_id_ignoring_case_and_sorts_by_name() {
        let apps = apps();
        let names = |q: &str, pinned: &[String]| -> Vec<String> {
            matching_apps(&apps, q, pinned).iter().map(|a| a.name.clone()).collect()
        };
        assert_eq!(names("", &[]), ["Files", "Firefox", "kitty", "Zed"]);
        assert_eq!(names("FIRE", &[]), ["Firefox"]);
        assert_eq!(names("nautilus", &[]), ["Files"]);
        assert_eq!(names("  zed ", &[]), ["Zed"]);
        assert!(names("nothing", &[]).is_empty());
    }

    #[test]
    fn the_picker_hides_pinned_apps() {
        let apps = apps();
        let pinned = ids(&["kitty"]);
        let names: Vec<_> = matching_apps(&apps, "", &pinned)
            .iter()
            .map(|a| a.app_id.clone())
            .collect();
        assert!(!names.contains(&"kitty".to_string()));
        assert_eq!(names.len(), 3);
    }

    #[test]
    fn setting_a_field_clamps_to_its_range() {
        let mut config = Config::default();
        NumField::IconSize.set(&mut config, 10_000);
        assert_eq!(config.item.icon_size, 128);
        NumField::IconSize.set(&mut config, -5);
        assert_eq!(config.item.icon_size, 8);
        NumField::MaxWidth.set(&mut config, 0);
        assert_eq!(config.window.max_width, 1);
        NumField::MaxWidth.set(&mut config, 400);
        assert_eq!(config.window.max_width, 100, "percent stops at 100");
    }

    #[test]
    fn a_value_outside_the_range_is_shown_as_is_and_stepped_from() {
        let mut config = Config::default();
        config.item.thumbnail_height = 800;
        assert_eq!(NumField::ThumbnailHeight.get(&config), 800);

        NumField::ThumbnailHeight.set(&mut config, 790);
        assert_eq!(
            config.item.thumbnail_height, 790,
            "stepping down keeps counting from 800"
        );
        config.item.thumbnail_height = 800;
        NumField::ThumbnailHeight.set(&mut config, 900);
        assert_eq!(
            config.item.thumbnail_height, 800,
            "the ceiling is lifted to the file's value, not beyond"
        );
    }

    #[test]
    fn each_field_reads_and_writes_its_own_setting() {
        let mut config = Config::default();
        let value = |n: usize, field: NumField| field.range(&Config::default()).0 + 3 + n as i32;
        for (n, field) in NumField::APPEARANCE.iter().enumerate() {
            field.set(&mut config, value(n, *field));
        }
        for (n, field) in NumField::APPEARANCE.iter().enumerate() {
            assert_eq!(field.get(&config), value(n, *field), "{field:?}");
        }
        // Every field landed in a different place.
        assert_eq!(config.window.padding, 3);
        assert_eq!(config.window.gap, [5, 6]);
        assert_eq!(config.item.thumbnail_height, 51);
    }

    #[test]
    fn a_gap_edit_writes_both_values_to_the_gap_key() {
        let mut config = Config::default();
        NumField::GapVertical.set(&mut config, 30);
        let (keys, value) = NumField::GapVertical.edit(&config);
        assert_eq!(keys, ["window", "gap"]);
        assert_eq!(value.to_string().replace(' ', ""), "[14,30]");
    }

    #[test]
    fn max_width_ranges_follow_its_unit() {
        let mut config = Config::default();
        assert_eq!(width_unit(100), WidthUnit::Percent);
        assert_eq!(width_unit(101), WidthUnit::Pixels);
        assert_eq!(NumField::MaxWidth.range(&config), (1, 100));
        config.window.max_width = 1920;
        assert_eq!(NumField::MaxWidth.range(&config), (101, 10_000));
        NumField::MaxWidth.set(&mut config, 50);
        assert_eq!(
            config.window.max_width, 101,
            "pixels never fall back into percent by stepping"
        );
    }

    #[test]
    fn layouts_and_graphics_map_between_index_and_value() {
        for (i, style) in Style::ALL.iter().enumerate() {
            assert_eq!(layout_index(*style), i);
            assert_eq!(layout_at(i), Some(*style));
        }
        assert_eq!(layout_at(6), None);
        assert_eq!(layout_index(Style::Carousel), 4);
        assert_eq!(LAYOUT_NAMES[layout_index(Style::Fan)], "Fan");
        assert_eq!(GRAPHICS_NAMES[graphics_index(RenderBackend::Default)], "Automatic");
        assert_eq!(GRAPHICS_NAMES[graphics_index(RenderBackend::Software)], "Processor");
        assert_eq!(GRAPHICS_NAMES[graphics_index(RenderBackend::Vulkan)], "Graphics card");
        assert_eq!(GRAPHICS_NAMES[graphics_index(RenderBackend::Gl)], "Graphics card");
        assert_eq!(graphics_at(0), Some(RenderBackend::Default));
        assert_eq!(graphics_at(1), Some(RenderBackend::Software));
        assert_eq!(graphics_at(2), Some(RenderBackend::Vulkan));
        assert_eq!(graphics_at(3), None);
    }

    #[test]
    fn choosing_the_graphics_entry_already_shown_keeps_the_file() {
        let original = "render_backend = \"Gl\"\n";
        let file = TempFile::new("gl", Some(original));
        file.store().set_backend(RenderBackend::Vulkan);
        assert_eq!(file.text(), original);
        file.store().set_backend(RenderBackend::Software);
        assert_eq!(file.store().config().render_backend, RenderBackend::Software);
    }

    const MINE: &str = "# mine\nstyle = \"fan\"\npinned = [\"b\", \"a\"]  # order\n\n[window]\npadding = 40\n";

    #[test]
    fn undo_puts_back_the_file_byte_for_byte_with_its_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let file = TempFile::new("undo", Some(MINE));
        fs::set_permissions(&file.0, fs::Permissions::from_mode(0o600)).unwrap();
        let mut store = file.store();

        assert!(store.reset());
        assert_eq!(store.config(), &Config::default());
        assert!(store.reset_pending());

        store.undo_reset();

        assert_eq!(file.text(), MINE);
        assert_eq!(fs::metadata(&file.0).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(store.config().pinned, ["b", "a"]);
        assert_eq!(store.banner(), None);
        assert!(!store.reset_pending());
    }

    #[test]
    fn a_reset_can_be_undone_after_a_restart_until_it_is_forgotten() {
        let file = TempFile::new("restart", Some(MINE));
        assert!(file.store().reset());

        let mut later = file.store();
        assert!(later.reset_pending());
        later.undo_reset();
        assert_eq!(file.text(), MINE);

        let mut store = file.store();
        assert!(store.reset());
        store.forget_reset();
        assert!(!file.store().reset_pending());
        file.store().undo_reset();
        assert_eq!(file.store().config(), &Config::default(), "a forgotten reset stays");
    }

    #[test]
    fn a_second_reset_keeps_what_was_there_before_the_first() {
        let file = TempFile::new("twice", Some(MINE));
        let mut store = file.store();
        assert!(store.reset());
        store.set_blur(false);
        assert!(store.reset());
        store.undo_reset();
        assert_eq!(file.text(), MINE);
    }

    #[test]
    fn a_reset_that_changes_nothing_offers_no_undo() {
        let missing = TempFile::new("undo-missing", None);
        assert!(!missing.store().reset());
        assert!(!missing.0.exists() && !missing.store().reset_pending());

        let plain = TempFile::new("undo-plain", Some("# mine\nextra = 1\n"));
        assert!(!plain.store().reset());
        assert!(!plain.store().reset_pending());

        let broken = TempFile::new("undo-broken", Some("style = = [\n"));
        let mut store = broken.store();
        assert!(!store.reset());
        assert!(!store.reset_pending());
        assert_eq!(broken.text(), "style = = [\n");
    }

    struct TempFile(PathBuf);

    impl TempFile {
        fn new(name: &str, content: Option<&str>) -> Self {
            let dir = std::env::temp_dir().join(format!("faro-store-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            let path = dir.join("faro.toml");
            if let Some(content) = content {
                fs::write(&path, content).unwrap();
            }
            TempFile(path)
        }

        fn text(&self) -> String {
            fs::read_to_string(&self.0).unwrap()
        }

        fn store(&self) -> Store {
            Store::open(Some(self.0.clone()))
        }
    }

    impl Drop for TempFile {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(self.0.parent().unwrap());
        }
    }

    #[test]
    fn every_number_field_lands_in_its_own_key_and_reads_back() {
        let expected = [
            (NumField::MaxWidth, 63, "window.max_width"),
            (NumField::WindowPadding, 31, "window.padding"),
            (NumField::WindowRadius, 17, "window.border_radius"),
            (NumField::GapHorizontal, 41, "window.gap"),
            (NumField::GapVertical, 42, "window.gap"),
            (NumField::CardPadding, 11, "item.padding"),
            (NumField::CardRadius, 19, "item.border_radius"),
            (NumField::BorderWidth, 5, "item.border_width"),
            (NumField::IconSize, 37, "item.icon_size"),
            (NumField::ThumbnailHeight, 210, "item.thumbnail_height"),
            (NumField::ShowDelay, 275, "window.show_delay"),
        ];
        let file = TempFile::new("numbers", None);
        let mut store = file.store();
        for (field, value, _) in expected {
            store.set_number(field, value);
        }

        let reread = file.store();
        for (field, value, key) in expected {
            assert_eq!(field.get(reread.config()), value, "{field:?} read back");
            let table: toml::Table = file.text().parse().unwrap();
            let (section, name) = key.split_once('.').unwrap();
            assert!(
                table[section].as_table().unwrap().contains_key(name),
                "{field:?} wrote {key}"
            );
        }
        let table: toml::Table = file.text().parse().unwrap();
        assert_eq!(table["window"]["gap"].as_array().unwrap().len(), 2);
        assert_eq!(table["window"].as_table().unwrap().len(), 5);
        assert_eq!(table["item"].as_table().unwrap().len(), 5);
    }

    #[test]
    fn an_unreadable_config_refuses_edits_and_keeps_the_banner_until_it_loads() {
        let original = "style = \"Grid\"\npinned = [\"firefox\", \"kitty\"]\n\n[window]\ngap = [10, 40]\n";
        let file = TempFile::new("refuse", Some(original));
        let mut store = file.store();
        assert!(store.banner().is_some());

        store.pins(PinOp::Add("zed".into()));
        store.set_number(NumField::GapHorizontal, 20);
        store.set_blur(false);
        store.set_style(Style::Fan);
        store.set_backend(RenderBackend::Gl);

        assert_eq!(
            file.text(),
            original,
            "nothing is written while the file cannot be loaded"
        );
        assert!(store.banner().is_some());

        fs::write(&file.0, "style = \"grid\"\npinned = [\"firefox\"]\n").unwrap();
        assert!(store.refresh_if_changed());
        assert_eq!(store.banner(), None);
        assert_eq!(store.config().pinned, ["firefox"]);
    }

    #[test]
    fn edits_apply_to_the_file_as_it_is_now_not_to_a_stale_copy() {
        let file = TempFile::new("stale", Some("pinned = [\"a\", \"b\"]\n[window]\ngap = [10, 20]\n"));
        let mut store = file.store();
        // Another window or an editor changes the file; this store has not looked yet.
        fs::write(&file.0, "pinned = [\"a\", \"b\", \"c\"]\n[window]\ngap = [10, 40]\n").unwrap();

        store.pins(PinOp::Up("b".into()));
        store.set_number(NumField::GapHorizontal, 15);

        let reread = file.store();
        assert_eq!(
            reread.config().pinned,
            ["b", "a", "c"],
            "the pin added elsewhere survives"
        );
        assert_eq!(reread.config().window.gap, [15, 40], "the other gap value survives");
    }

    #[test]
    fn outside_edits_are_noticed_once_and_own_writes_are_not_edits() {
        let file = TempFile::new("changes", Some("style = \"grid\"\n"));
        let mut store = file.store();
        assert!(!store.refresh_if_changed());

        store.set_style(Style::Strip);
        assert!(!store.refresh_if_changed(), "our own write is not a change");

        fs::write(&file.0, "style = \"list\"\n# edited elsewhere\n").unwrap();
        assert!(store.refresh_if_changed());
        assert_eq!(store.config().style, Style::List);
        assert!(!store.refresh_if_changed());
    }

    #[test]
    fn reset_repairs_a_file_with_a_bad_value_and_clears_the_banner() {
        let file = TempFile::new("repair", Some("# mine\nextra = 1\nstyle = \"Grid\"\n"));
        let mut store = file.store();
        let banner = store.banner().unwrap();
        assert!(
            banner.starts_with("Not using ") && banner.contains("line 3"),
            "{banner}"
        );
        assert_eq!(banner, banner.trim_end(), "no blank line at the end");

        store.reset();

        assert_eq!(store.banner(), None);
        assert!(file.text().contains("extra = 1"));
        assert_eq!(store.config(), &Config::default());
    }

    #[test]
    fn changing_the_width_unit_writes_the_matching_encoding() {
        let file = TempFile::new("unit", Some("[window]\nmax_width = 70\n"));
        let mut store = file.store();

        store.set_width_unit(WidthUnit::Pixels);
        assert_eq!(file.store().config().window.max_width, 1200);
        store.set_width_unit(WidthUnit::Percent);
        let percent = file.store().config().window.max_width;
        assert!((1..=100).contains(&percent), "{percent}");
        store.set_number(NumField::MaxWidth, 70);
        store.set_width_unit(WidthUnit::Percent);
        assert_eq!(
            file.store().config().window.max_width,
            70,
            "choosing the current unit keeps the value"
        );
    }

    #[test]
    fn a_missing_file_is_created_on_the_first_edit() {
        let file = TempFile::new("missing", None);
        let mut store = file.store();
        assert_eq!(store.banner(), None);

        store.set_blur(false);

        assert!(!file.store().config().window.blur);
    }

    #[test]
    fn the_layout_names_match_what_is_written_to_the_file() {
        for (index, style) in Style::ALL.into_iter().enumerate() {
            assert_eq!(
                LAYOUT_NAMES[index].to_lowercase(),
                config_worker::serialized_name(&style)
            );
        }
        assert_eq!(LAYOUT_NAMES.len(), Style::ALL.len());
    }

    #[test]
    fn layout_is_written_as_the_lowercase_style_name() {
        let file = TempFile::new("layout", None);
        file.store().set_style(Style::Carousel);
        assert_eq!(file.text().trim(), "style = \"carousel\"");
    }

    #[test]
    fn pin_ops_follow_the_app_not_a_row_that_has_since_moved() {
        let file = TempFile::new("pin-ids", Some("pinned = [\"a\", \"b\", \"c\"]\n"));
        let mut store = file.store();
        // "a" is deleted elsewhere; the window still shows a, b, c.
        fs::write(&file.0, "pinned = [\"b\", \"c\"]\n").unwrap();

        store.pins(PinOp::Remove("c".into()));
        assert_eq!(
            file.store().config().pinned,
            ["b"],
            "c goes, not whatever sits in row 3"
        );

        store.pins(PinOp::Remove("a".into()));
        store.pins(PinOp::Up("zzz".into()));
        assert_eq!(
            file.store().config().pinned,
            ["b"],
            "an app no longer pinned is left alone"
        );
    }

    #[test]
    fn a_same_size_rewrite_in_the_same_instant_is_still_noticed() {
        let file = TempFile::new("same-size", Some("style = \"grid\"\n"));
        let mut store = file.store();
        let mtime = fs::metadata(&file.0).unwrap().modified().unwrap();

        // What the daemon does: a new file renamed into place.
        let replacement = file.0.with_extension("new");
        fs::write(&replacement, "style = \"list\"\n").unwrap();
        fs::File::options()
            .write(true)
            .open(&replacement)
            .unwrap()
            .set_modified(mtime)
            .unwrap();
        fs::rename(&replacement, &file.0).unwrap();

        assert!(store.refresh_if_changed());
        assert_eq!(store.config().style, Style::List);
    }

    #[test]
    fn icons_found_later_are_filled_in_by_app_id() {
        let mut apps = vec![
            AppChoice {
                app_id: "a".into(),
                name: "A".into(),
                icon: None,
            },
            AppChoice {
                app_id: "b".into(),
                name: "B".into(),
                icon: None,
            },
        ];

        fill_icons(
            &mut apps,
            vec![("b".into(), Some(PathBuf::from("/icons/b.svg"))), ("zzz".into(), None)],
        );

        assert_eq!(apps[0].icon, None);
        assert_eq!(apps[1].icon, Some(PathBuf::from("/icons/b.svg")));
    }
}
