//! Layout settings, the computed layout the drawing code reads, and the toolbar.

use super::*;

pub struct LayoutParams {
    pub(super) window_max_width: MaxWidth,
    pub window_corner_radius: f32,
    pub window_padding: u32,
    pub blur: bool,
    pub items_horizontal_gap: u32,
    pub items_vertical_gap: u32,
    pub item_stroke: u32,
    pub item_padding: u32,
    pub item_corner_radius: f32,
    pub icon_size: u32,
    pub header_height: u32,
    pub search_height: u32,
    pub section_label_height: u32,
    pub thumbnail_height: u32,
    pub(super) min_window_width: u32,
    pub preview_corner_radius: f32,
    pub default_style: Style,
    /// Radii the config sets: window, then card. They win over the theme's.
    configured_radii: [Option<f32>; 2],
    /// The COSMIC theme's radii: window, then card.
    theme_radii: [f32; 2],
}

impl LayoutParams {
    /// Sets the COSMIC theme's corner radii, which apply where the config has none.
    pub fn set_theme_radii(&mut self, window: f32, item: f32) {
        self.theme_radii = [window, item];
        self.resolve_radii();
    }

    fn resolve_radii(&mut self) {
        let [window, item] = self.configured_radii;
        self.window_corner_radius = window.unwrap_or(self.theme_radii[0]);
        self.item_corner_radius = item.unwrap_or(self.theme_radii[1]);
    }

    pub fn update_from_config(&mut self, config: &Config) {
        self.configured_radii = [config.window.border_radius, config.item.border_radius];
        self.resolve_radii();
        self.window_padding = config.window.padding;
        [self.items_horizontal_gap, self.items_vertical_gap] = config.window.gap;
        self.window_max_width = config.window.max_width();
        self.blur = config.window.blur;

        self.item_padding = config.item.padding;
        self.item_stroke = config.item.border_width;
        self.icon_size = config.item.icon_size;
        self.thumbnail_height = config.item.thumbnail_height;
        self.default_style = config.style;
    }
}

impl Default for LayoutParams {
    fn default() -> Self {
        let mut params = Self {
            window_max_width: MaxWidth::Percent(0),
            window_corner_radius: 0.0,
            window_padding: 0,
            blur: false,
            items_horizontal_gap: 0,
            items_vertical_gap: 0,
            item_stroke: 0,
            item_padding: 0,
            item_corner_radius: 0.0,
            icon_size: 0,
            header_height: 34,
            search_height: 46,
            section_label_height: 28,
            thumbnail_height: 0,
            min_window_width: 520,
            preview_corner_radius: 6.0,
            default_style: Style::Grid,
            configured_radii: [None; 2],
            theme_radii: [14.0, 10.0],
        };
        params.update_from_config(&Config::default());
        params
    }
}

/// Sizes of the fixed-geometry styles, in logical pixels.
pub mod metrics {
    pub const ICON_CELL: [f32; 2] = [150.0, 116.0];
    pub const ICON_COLUMNS: u32 = 6;
    pub const ICON_CELL_ICON: f32 = 48.0;
    pub const STRIP_CELL: f32 = 92.0;
    pub const STRIP_GAP: f32 = 6.0;
    pub const STRIP_ICON: f32 = 56.0;
    pub const STRIP_MAX_COLUMNS: u32 = 12;
    pub const CAPTION_HEIGHT: f32 = 44.0;
    pub const LIST_WIDTH: f32 = 760.0;
    /// Room for the toolbar and a usable search box.
    pub const LIST_MIN_WIDTH: f32 = 420.0;
    pub const LIST_ROW: f32 = 48.0;
    pub const LIST_MAX_ROWS: usize = 16;
    pub const LIST_ICON: f32 = 28.0;
    pub const STAGE_HEIGHT: f32 = 420.0;
    pub const STAGE_MIN_WIDTH: f32 = 560.0;
    pub const STAGE_MAX_WIDTH: f32 = 1500.0;
    /// Space left between the outermost card and the stage edge.
    pub const STAGE_MARGIN: f32 = 24.0;
    /// Stage cards: header and padding around the thumbnail, and the aspect
    /// ratio of a typical window.
    pub const CARD_PAD: f32 = 10.0;
    pub const TYPICAL_ASPECT: f32 = 1.6;
    /// Thumbnail aspect ratios are clamped to this range on stage cards.
    pub const MIN_ASPECT: f32 = 0.75;
    pub const MAX_ASPECT: f32 = 1.9;
    /// Carousel: distance from the eye to the stage, for perspective.
    pub const CAROUSEL_FOCAL: f32 = 1650.0;
    /// Carousel: how far back the first neighbor and each card after it sit,
    /// in card widths.
    pub const CAROUSEL_DEPTH_NEAR: f32 = 0.35;
    pub const CAROUSEL_DEPTH_BEYOND: f32 = 0.1;
    /// Fan: how far the raised card rises, as a share of the stage height.
    pub const FAN_LIFT: f32 = 0.06;
    /// Fan: the scale of a card that is not raised.
    pub const FAN_LOWERED_SCALE: f32 = 0.92;
    /// Carousel: height of the title strip above each card's thumbnail.
    pub const CAROUSEL_HEADER: f32 = 40.0;
    /// Carousel: thumbnail height as a share of the stage height.
    pub const CAROUSEL_THUMB: f32 = 0.6;
    /// Carousel: how far the first neighbor sits from the center, in card widths.
    pub const CAROUSEL_NEAR: f32 = 0.74;
    /// Carousel: how far each card after the first neighbor sits from the one before, in card widths.
    pub const CAROUSEL_BEYOND: f32 = 0.24;
    /// Carousel: how far a neighbor turns away.
    pub const CAROUSEL_TURN_DEGREES: f32 = 50.0;
    /// Carousel: how much larger the selected card is drawn than the rest.
    pub const CAROUSEL_SELECTED_GROW: f32 = 1.15;
    /// Carousel: how many cards show each side.
    pub const CAROUSEL_SIDE_CARDS: usize = 6;
    /// Fan: height of the title strip above each card's thumbnail.
    pub const FAN_HEADER: f32 = 38.0;
    /// Fan: thumbnail height as a share of the stage height.
    pub const FAN_THUMB: f32 = 0.52;
    /// Fan: arc radius as a share of the stage height.
    pub const FAN_RADIUS: f32 = 3.0;
    /// Fan: the angle between neighboring cards.
    pub const FAN_STEP_DEGREES: f32 = 6.0;
    /// Fan: how much larger the raised card is drawn than the rest.
    pub const FAN_RAISED_SCALE: f32 = 1.08;
    /// Fan: how many cards show each side.
    pub const FAN_SIDE_CARDS: usize = 7;
    pub const DOCK_CELL: f32 = 68.0;
    pub const DOCK_GAP: f32 = 6.0;
    pub const DOCK_ICON: f32 = 44.0;
    pub const TOOLBAR_BUTTON: f32 = 30.0;
    pub const TOOLBAR_GAP: f32 = 4.0;
    /// Pinned and closed entries in the grid: icon, name, one line of detail.
    pub const COMPACT_CELL: [f32; 2] = [230.0, 60.0];
    pub const COMPACT_ICON: f32 = 32.0;
    pub const LIST_HEADING: f32 = 28.0;
    /// Extra space above every section heading but the first.
    pub const SECTION_GAP: f32 = 10.0;
}

pub struct LayoutComputed {
    pub style: Style,
    /// Fits what is shown, so it shrinks while a search filters entries out.
    pub window_height: u32,
    /// The height with nothing filtered out. The window's top edge is placed
    /// as if it were this tall, so the search field stays put while
    /// `window_height` changes.
    pub full_height: u32,
    /// The same with or without a search, so the search field keeps its width.
    pub window_width: u32,
    pub search_rect: Option<Rect>,
    /// Where each section's heading goes, top to bottom. Empty when the style
    /// has no headings.
    pub section_labels: Vec<(Pos2, Section)>,
    /// One rect per visible item, in `LayoutResult::visible` order. Items
    /// scrolled out of view are `Rect::NOTHING`.
    pub item_rects: Vec<Rect>,
    /// Strip, carousel and fan: where the selected window's title goes.
    pub caption_rect: Option<Rect>,
    /// Carousel and fan: the area the cards are drawn in.
    pub stage_rect: Option<Rect>,
    /// One button per style, then the settings gear, top right.
    pub toolbar_rects: Vec<(ToolbarButton, Rect)>,
}

/// A button in the switcher's top-right toolbar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolbarButton {
    /// Switches to this layout.
    Style(Style),
    /// Opens the settings window.
    Settings,
}

impl ToolbarButton {
    /// Left to right: the layouts, then the gear.
    pub const ALL: [ToolbarButton; Style::ALL.len() + 1] = {
        let mut buttons = [ToolbarButton::Settings; Style::ALL.len() + 1];
        let mut i = 0;
        while i < Style::ALL.len() {
            buttons[i] = ToolbarButton::Style(Style::ALL[i]);
            i += 1;
        }
        buttons
    };
}

/// What a toolbar click asks of the daemon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolbarAction {
    ChooseStyle(Style),
    OpenSettings,
}

impl ToolbarButton {
    /// What clicking the button asks for. The button of the layout already
    /// shown does nothing.
    pub fn click_action(self, active: bool) -> Option<ToolbarAction> {
        match self {
            ToolbarButton::Style(_) if active => None,
            ToolbarButton::Style(style) => Some(ToolbarAction::ChooseStyle(style)),
            ToolbarButton::Settings => Some(ToolbarAction::OpenSettings),
        }
    }
}

impl Default for LayoutComputed {
    fn default() -> Self {
        Self {
            style: Style::Grid,
            window_height: 0,
            full_height: 0,
            window_width: 0,
            search_rect: None,
            section_labels: Vec::new(),
            item_rects: Vec::new(),
            caption_rect: None,
            stage_rect: None,
            toolbar_rects: Vec::new(),
        }
    }
}

#[cfg(test)]
impl LayoutComputed {
    pub(super) fn clone_sizes(&self) -> (u32, u32, u32) {
        (self.window_width, self.window_height, self.full_height)
    }
}

impl LayoutResult<'_> {
    /// The window at `position`, if that entry is a window.
    pub fn window(&self, position: usize) -> Option<&Item> {
        match self.entries.get(position)? {
            Entry::Window(index) => Some(&self.items[*index]),
            _ => None,
        }
    }

    /// Whether the window at `position` shares an app with the selected window.
    pub fn is_same_app_as_selection(&self, position: usize) -> bool {
        let selected = self.selected_item.and_then(|selected| self.window(selected));
        match (selected, self.window(position)) {
            (Some(selected), Some(window)) => same_app(selected.get_app_id(), window.get_app_id()),
            _ => false,
        }
    }

    /// The 1-9 badge of the window at `position`: its place among the windows.
    pub fn number_badge(&self, position: usize) -> Option<usize> {
        self.window(position)?;
        let number = self.entries[..position]
            .iter()
            .filter(|e| matches!(e, Entry::Window(_)))
            .count()
            + 1;
        (number <= 9).then_some(number)
    }

    pub fn activation_at(&self, position: usize) -> Option<Activation> {
        let entry = *self.entries.get(position)?;
        Some(activation_for(self.items, self.pinned, self.closed, entry))
    }

    /// The pinned app's most recent open window, if it has one.
    pub fn pinned_window(&self, index: usize) -> Option<&Item> {
        latest_window(self.items, &self.pinned[index].app_id)
    }
}

pub struct LayoutResult<'a> {
    pub items: &'a [Item],
    /// What is shown, in display order. Strip, carousel and fan hold windows only.
    pub entries: &'a [Entry],
    pub pinned: &'a [PinnedApp],
    pub closed: &'a [ClosedWindow],
    pub query: &'a str,
    /// Index into `entries`.
    pub selected_item: Option<usize>,
    /// The selection's animated position, in `entries` index units.
    pub selection_position: f32,
    /// 0 when the switcher has just opened, 1 once its opening animation is done.
    pub open_progress: f32,
    pub hovered_item: Option<usize>,
    pub params: &'a LayoutParams,
    pub computed: &'a LayoutComputed,
}

#[cfg(test)]
mod radius_tests {
    use super::*;

    #[test]
    fn theme_radii_apply_until_the_config_sets_one() {
        let mut params = LayoutParams::default();
        params.set_theme_radii(2.0, 1.0);
        assert_eq!((params.window_corner_radius, params.item_corner_radius), (2.0, 1.0));

        let mut config = Config::default();
        config.window.border_radius = Some(20.0);
        params.update_from_config(&config);
        assert_eq!((params.window_corner_radius, params.item_corner_radius), (20.0, 1.0));

        // A later theme change leaves the configured radius alone.
        params.set_theme_radii(16.0, 8.0);
        assert_eq!((params.window_corner_radius, params.item_corner_radius), (20.0, 8.0));

        // Removing the setting from the file hands the radius back to the theme.
        params.update_from_config(&Config::default());
        assert_eq!((params.window_corner_radius, params.item_corner_radius), (16.0, 8.0));
    }
}
