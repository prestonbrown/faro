//! The settings window's state changes, free of any UI toolkit: what each
//! control edits, its limits, and how the pinned list and app picker behave.

use faro::{
    config_worker::{Config, RenderBackend},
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
        }
    }

    /// Smallest and largest value the spin button allows.
    pub fn range(self) -> (i32, i32) {
        match self {
            NumField::MaxWidth => (1, 10_000),
            NumField::WindowPadding | NumField::CardPadding => (0, 100),
            NumField::WindowRadius | NumField::CardRadius => (0, 60),
            NumField::GapHorizontal | NumField::GapVertical => (0, 100),
            NumField::BorderWidth => (0, 12),
            NumField::IconSize => (8, 128),
            NumField::ThumbnailHeight => (40, 600),
        }
    }

    pub fn step(self) -> i32 {
        match self {
            NumField::MaxWidth => 5,
            NumField::ThumbnailHeight => 10,
            _ => 1,
        }
    }

    pub fn get(self, config: &Config) -> i32 {
        let value = match self {
            NumField::MaxWidth => config.window.max_width as i32,
            NumField::WindowPadding => config.window.padding as i32,
            NumField::WindowRadius => config.window.border_radius.round() as i32,
            NumField::GapHorizontal => config.window.gap[0] as i32,
            NumField::GapVertical => config.window.gap[1] as i32,
            NumField::CardPadding => config.item.padding as i32,
            NumField::CardRadius => config.item.border_radius.round() as i32,
            NumField::BorderWidth => config.item.border_width as i32,
            NumField::IconSize => config.item.icon_size as i32,
            NumField::ThumbnailHeight => config.item.thumbnail_height as i32,
        };
        self.clamp(value)
    }

    pub fn clamp(self, value: i32) -> i32 {
        let (min, max) = self.range();
        value.clamp(min, max)
    }

    /// Stores `value` (clamped to the range) in `config`.
    pub fn set(self, config: &mut Config, value: i32) {
        let value = self.clamp(value);
        match self {
            NumField::MaxWidth => config.window.max_width = value as u32,
            NumField::WindowPadding => config.window.padding = value as u32,
            NumField::WindowRadius => config.window.border_radius = value as f32,
            NumField::GapHorizontal => config.window.gap[0] = value as u32,
            NumField::GapVertical => config.window.gap[1] = value as u32,
            NumField::CardPadding => config.item.padding = value as u32,
            NumField::CardRadius => config.item.border_radius = value as f32,
            NumField::BorderWidth => config.item.border_width = value as u32,
            NumField::IconSize => config.item.icon_size = value as u32,
            NumField::ThumbnailHeight => config.item.thumbnail_height = value as u32,
        }
    }

    /// The key and value to write to the file once `config` holds the new
    /// value. The two gaps share one array key, so it is written whole.
    pub fn edit(self, config: &Config) -> (&'static [&'static str], toml_edit::Value) {
        match self {
            NumField::MaxWidth => (&["window", "max_width"], i64::from(config.window.max_width).into()),
            NumField::WindowPadding => (&["window", "padding"], i64::from(config.window.padding).into()),
            NumField::WindowRadius => (&["window", "border_radius"], f64::from(config.window.border_radius).into()),
            NumField::GapHorizontal | NumField::GapVertical => {
                let gap: toml_edit::Array = config.window.gap.iter().map(|g| i64::from(*g)).collect();
                (&["window", "gap"], gap.into())
            }
            NumField::CardPadding => (&["item", "padding"], i64::from(config.item.padding).into()),
            NumField::CardRadius => (&["item", "border_radius"], f64::from(config.item.border_radius).into()),
            NumField::BorderWidth => (&["item", "border_width"], i64::from(config.item.border_width).into()),
            NumField::IconSize => (&["item", "icon_size"], i64::from(config.item.icon_size).into()),
            NumField::ThumbnailHeight => (&["item", "thumbnail_height"], i64::from(config.item.thumbnail_height).into()),
        }
    }
}

pub const LAYOUT_NAMES: [&str; 6] = ["Grid", "Icons", "Strip", "List", "Carousel", "Fan"];

pub fn layout_index(style: Style) -> usize {
    Style::ALL.iter().position(|s| *s == style).unwrap_or(0)
}

pub fn layout_at(index: usize) -> Option<Style> {
    Style::ALL.get(index).copied()
}

pub const BACKEND_NAMES: [&str; 4] = ["Default", "Vulkan", "Gl", "Software"];

const BACKENDS: [RenderBackend; 4] = [
    RenderBackend::Default,
    RenderBackend::Vulkan,
    RenderBackend::Gl,
    RenderBackend::Software,
];

pub fn backend_index(backend: RenderBackend) -> usize {
    BACKENDS.iter().position(|b| *b == backend).unwrap_or(0)
}

pub fn backend_at(index: usize) -> Option<RenderBackend> {
    BACKENDS.get(index).copied()
}

/// The `render_backend` value as written in the file.
pub fn backend_name(backend: RenderBackend) -> &'static str {
    BACKEND_NAMES[backend_index(backend)]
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

/// An installed app the picker offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppChoice {
    pub app_id: String,
    pub name: String,
}

/// The apps whose name or id contains `query` (ignoring case), minus the
/// ones already pinned, ordered by name.
pub fn matching_apps<'a>(apps: &'a [AppChoice], query: &str, pinned: &[String]) -> Vec<&'a AppChoice> {
    let query = query.trim().to_lowercase();
    let mut found: Vec<&AppChoice> = apps
        .iter()
        .filter(|app| !pinned.contains(&app.app_id))
        .filter(|app| {
            app.name.to_lowercase().contains(&query) || app.app_id.to_lowercase().contains(&query)
        })
        .collect();
    found.sort_by_key(|app| app.name.to_lowercase());
    found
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
        [("org.mozilla.firefox", "Firefox"), ("kitty", "kitty"), ("org.gnome.Nautilus", "Files"), ("zed", "Zed")]
            .into_iter()
            .map(|(app_id, name)| AppChoice { app_id: app_id.into(), name: name.into() })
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
        let names: Vec<_> = matching_apps(&apps, "", &pinned).iter().map(|a| a.app_id.clone()).collect();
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
        NumField::MaxWidth.set(&mut config, 1920);
        assert_eq!(config.window.max_width, 1920);
    }

    #[test]
    fn each_field_reads_and_writes_its_own_setting() {
        let mut config = Config::default();
        let value = |n: usize, field: NumField| field.range().0 + 3 + n as i32;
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
    fn an_edit_round_trips_through_the_config_file() {
        let dir = std::env::temp_dir().join(format!("faro-model-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("faro.toml");
        let mut config = Config::default();
        for field in [NumField::CardRadius, NumField::GapHorizontal, NumField::MaxWidth] {
            field.set(&mut config, 33);
            let (keys, value) = field.edit(&config);
            faro::config_worker::set_config_value(&path, keys, value).unwrap();
        }

        let loaded = faro::config_worker::load_config(&path).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(loaded.item.border_radius, 33.0);
        assert_eq!(loaded.window.gap, [33, 14]);
        assert_eq!(loaded.window.max_width, 33);
    }

    #[test]
    fn layouts_and_backends_map_between_index_and_value() {
        for (i, style) in Style::ALL.iter().enumerate() {
            assert_eq!(layout_index(*style), i);
            assert_eq!(layout_at(i), Some(*style));
        }
        assert_eq!(layout_at(6), None);
        assert_eq!(layout_index(Style::Carousel), 4);
        assert_eq!(LAYOUT_NAMES[layout_index(Style::Fan)], "Fan");
        assert_eq!(backend_at(2), Some(RenderBackend::Gl));
        assert_eq!(backend_index(RenderBackend::Software), 3);
        assert_eq!(backend_name(RenderBackend::Vulkan), "Vulkan");
        assert_eq!(backend_at(4), None);
    }
}
