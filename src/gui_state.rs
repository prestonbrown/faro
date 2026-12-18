use std::time::Instant;

use egui::{ColorImage, Pos2, Rect, TextureHandle, TextureOptions, Vec2};

use crate::{
    config_worker::{Config, MaxWidth},
    ipc::Style,
    theme::Palette,
};

/// Thumbnails are kept at this height and scaled down when drawn, so every
/// style (small grid cards, the large carousel card) uses the same capture.
pub const PREVIEW_HEIGHT: u32 = 360;
const DEFAULT_ASPECT: f32 = 1.6;

/// How fast animated values close on their target, per second. At 14/s a move
/// is 95% done in about 210 ms.
const ANIMATION_RATE: f32 = 14.0;
/// Opening fade-in duration, seconds.
const OPEN_DURATION: f32 = 0.16;
/// Carousel selection spring: natural frequency (rad/s) and damping ratio.
/// A one-card move overshoots about 5% and comes to rest in about 0.5 s.
const SPRING_FREQUENCY: f32 = 15.0;
const SPRING_DAMPING: f32 = 0.68;

#[derive(Default)]
pub struct Item {
    pub id: u32,
    title: String,
    app_id: String,
    preview: Option<(TextureHandle, [usize; 2])>,
    /// When the window last became active while the daemon was running.
    last_active: Option<Instant>,
}

impl Item {
    fn new(id: u32) -> Self {
        Self {
            id,
            ..Default::default()
        }
    }

    pub fn get_preview(&self) -> &Option<(TextureHandle, [usize; 2])> {
        &self.preview
    }

    pub fn get_app_id(&self) -> &str {
        &self.app_id
    }

    pub fn last_active(&self) -> Option<Instant> {
        self.last_active
    }

    pub fn get_title(&self) -> &str {
        match (self.title.is_empty(), self.app_id.is_empty()) {
            (false, _) => &self.title,
            (true, false) => &self.app_id,
            (true, true) => "Untitled window",
        }
    }

    /// Width over height of the window, from its thumbnail.
    pub fn aspect(&self) -> f32 {
        match self.preview {
            Some((_, [w, h])) if h > 0 => w as f32 / h as f32,
            _ => DEFAULT_ASPECT,
        }
    }

    /// How well the item matches a lowercase query: 0 when a word of the title
    /// or app ID starts with it, 1 when it only appears inside a word, `None`
    /// when it does not appear. An empty query matches everything equally.
    fn match_rank(&self, query: &str) -> Option<u8> {
        if query.is_empty() {
            return Some(0);
        }
        [&self.title, &self.app_id]
            .into_iter()
            .filter_map(|text| find_match(text, query))
            .map(|found| if found.word_start { 0 } else { 1 })
            .min()
    }
}

/// Where a search matched inside a text.
#[derive(Debug, PartialEq)]
pub struct Match {
    /// Byte range in the original text.
    pub range: std::ops::Range<usize>,
    /// Whether the match begins a word.
    pub word_start: bool,
}

/// Finds `query` in `text`, ignoring case the way `str::to_lowercase` does:
/// the first match that begins a word, else the first match anywhere. `None`
/// for an empty query.
pub fn find_match(text: &str, query: &str) -> Option<Match> {
    let query: Vec<char> = query.to_lowercase().chars().collect();
    if query.is_empty() {
        return None;
    }
    // Each lowercase char with the byte range of the original char it came
    // from; one original char can lowercase to several.
    let chars: Vec<(char, usize, usize)> = text
        .char_indices()
        .flat_map(|(i, c)| c.to_lowercase().map(move |l| (l, i, i + c.len_utf8())))
        .collect();
    let mut first = None;
    for start in 0..(chars.len() + 1).saturating_sub(query.len()) {
        let window = &chars[start..start + query.len()];
        if !window.iter().map(|&(c, _, _)| c).eq(query.iter().copied()) {
            continue;
        }
        let range = window[0].1..window[query.len() - 1].2;
        let word_start = start == 0 || !chars[start - 1].0.is_alphanumeric();
        let found = Match { range, word_start };
        if word_start {
            return Some(found);
        }
        first.get_or_insert(found);
    }
    first
}

/// How many closed windows are remembered.
const CLOSED_LIMIT: usize = 5;

/// An app listed in the config's `pinned` array.
pub struct PinnedApp {
    app_id: String,
    name: String,
}

impl PinnedApp {
    /// `name` is what is shown; pass the app id when the app has no better one.
    pub fn new(app_id: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            app_id: app_id.into(),
            name: name.into(),
        }
    }

    pub fn app_id(&self) -> &str {
        &self.app_id
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    fn matches(&self, query: &str) -> bool {
        any_contains(query, [&self.name, &self.app_id])
    }
}

/// A window that was closed while the daemon was running.
pub struct ClosedWindow {
    app_id: String,
    title: String,
    closed_at: Instant,
}

impl ClosedWindow {
    pub fn app_id(&self) -> &str {
        &self.app_id
    }

    pub fn closed_at(&self) -> Instant {
        self.closed_at
    }

    pub fn title(&self) -> &str {
        if self.title.is_empty() {
            &self.app_id
        } else {
            &self.title
        }
    }

    fn matches(&self, query: &str) -> bool {
        any_contains(query, [&self.title, &self.app_id])
    }

    fn is(&self, app_id: &str, title: &str) -> bool {
        self.app_id == app_id && self.title == title
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Section {
    Pinned,
    Windows,
    Closed,
}

/// A selected entry, identified by what it shows rather than by its index.
#[derive(Debug, Clone, PartialEq)]
enum SelectionKey {
    Window(u32),
    Pinned(String),
    Closed(String, String),
}

/// One selectable thing on screen. The index is into the state's items,
/// pinned apps or closed windows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Entry {
    Pinned(usize),
    Window(usize),
    Closed(usize),
}

impl Entry {
    pub fn section(self) -> Section {
        match self {
            Entry::Pinned(_) => Section::Pinned,
            Entry::Window(_) => Section::Windows,
            Entry::Closed(_) => Section::Closed,
        }
    }
}

/// What choosing an entry does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Activation {
    /// Switch to this window.
    Window(u32),
    /// Start this app from its desktop entry.
    Launch(String),
}

/// Whether `query` is empty or found in any of `fields`, by the rule `find_match` applies.
fn any_contains<const N: usize>(query: &str, fields: [&str; N]) -> bool {
    query.is_empty() || fields.iter().any(|field| find_match(field, query).is_some())
}

/// Whether two app ids name the same app. Windows without an app id belong
/// to no app.
pub fn same_app(a: &str, b: &str) -> bool {
    !a.is_empty() && a.eq_ignore_ascii_case(b)
}

/// The app's most recently used open window. Items are kept most recently
/// used first.
fn latest_window<'a>(items: &'a [Item], app_id: &str) -> Option<&'a Item> {
    items.iter().find(|w| same_app(&w.app_id, app_id))
}

fn activation_for(items: &[Item], pinned: &[PinnedApp], closed: &[ClosedWindow], entry: Entry) -> Activation {
    match entry {
        Entry::Window(index) => Activation::Window(items[index].id),
        Entry::Pinned(index) => match latest_window(items, &pinned[index].app_id) {
            Some(window) => Activation::Window(window.id),
            None => Activation::Launch(pinned[index].app_id.clone()),
        },
        Entry::Closed(index) => Activation::Launch(closed[index].app_id.clone()),
    }
}

/// Whether the style lists pinned apps and closed windows besides windows.
fn style_has_sections(style: Style) -> bool {
    matches!(style, Style::Grid | Style::Icons | Style::List)
}

trait ItemVecExt {
    fn with_id(&mut self, id: u32, f: impl FnOnce(&mut Item));
}

impl ItemVecExt for Vec<Item> {
    fn with_id(&mut self, id: u32, f: impl FnOnce(&mut Item)) {
        if let Some(item) = self.iter_mut().find(|item| item.id == id) {
            f(item)
        }
    }
}

pub struct LayoutParams {
    window_max_width: MaxWidth,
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
    min_window_width: u32,
    pub preview_corner_radius: f32,
    pub default_style: Style,
    pub palette: Palette,
}

impl LayoutParams {
    pub fn update_from_config(&mut self, config: &Config) {
        self.window_corner_radius = config.window.border_radius;
        self.window_padding = config.window.padding;
        [self.items_horizontal_gap, self.items_vertical_gap] = config.window.gap;
        self.window_max_width = config.window.max_width();
        self.blur = config.window.blur;

        self.item_padding = config.item.padding;
        self.item_corner_radius = config.item.border_radius;
        self.item_stroke = config.item.border_width;
        self.icon_size = config.item.icon_size;
        self.thumbnail_height = config.item.thumbnail_height;
        self.default_style = config.style;
        self.palette = Palette::load();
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
            palette: Palette::load(),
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
    fn clone_sizes(&self) -> (u32, u32, u32) {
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

#[derive(Default)]
pub struct GuiState {
    items: Vec<Item>,
    query: String,
    entries: Vec<Entry>,
    pinned: Vec<PinnedApp>,
    /// Newest first.
    closed: Vec<ClosedWindow>,
    /// Index into `entries`.
    selected_item: usize,
    hovered_item: Option<usize>,
    needs_repaint: bool,
    monitor_width: u32,
    style_override: Option<Style>,
    list_scroll: usize,
    selection_position: f32,
    /// Carousel only: the selection's speed, in entries per second.
    selection_velocity: f32,
    open_progress: f32,
    /// The switcher is open but not yet shown: the opening fade waits for `reveal`.
    held: bool,
    last_tick: Option<Instant>,
    layout_params: LayoutParams,
    layout_computed: LayoutComputed,
}

/// Moves `current` toward `target` by the share an exponential approach at
/// `ANIMATION_RATE` covers in `dt` seconds. Never overshoots.
pub fn approach(current: f32, target: f32, dt: f32) -> f32 {
    let share = 1.0 - (-dt.max(0.0) * ANIMATION_RATE).exp();
    let next = current + (target - current) * share;
    if (target - next).abs() < 0.002 { target } else { next }
}

/// Advances a damped spring pulling `position` toward `target` by `dt`
/// seconds. Returns the new position and velocity; both snap to rest once
/// the motion is too small to see.
pub fn spring(position: f32, velocity: f32, target: f32, dt: f32) -> (f32, f32) {
    const SUBSTEP: f32 = 1.0 / 240.0;
    let (mut x, mut v) = (position, velocity);
    let mut left = dt.max(0.0);
    while left > 0.0 {
        let h = left.min(SUBSTEP);
        let accel = -SPRING_FREQUENCY * SPRING_FREQUENCY * (x - target) - 2.0 * SPRING_DAMPING * SPRING_FREQUENCY * v;
        v += accel * h;
        x += v * h;
        left -= h;
    }
    if (target - x).abs() < 0.002 && v.abs() < 0.05 {
        (target, 0.0)
    } else {
        (x, v)
    }
}

impl GuiState {
    pub fn update_from_config(&mut self, config: &Config) {
        self.keeping_selection(|state| state.layout_params.update_from_config(config));
    }

    /// Replaces the pinned apps shown in the grid, icons and list layouts.
    pub fn set_pinned(&mut self, pinned: Vec<PinnedApp>) {
        self.keeping_selection(|state| state.pinned = pinned);
    }

    /// The most recently closed windows, newest first.
    #[cfg(test)]
    pub fn closed(&self) -> &[ClosedWindow] {
        &self.closed
    }

    /// What the selection currently points at.
    pub fn selected_entry(&self) -> Option<Entry> {
        self.entries.get(self.selected_item).copied()
    }

    pub fn style(&self) -> Style {
        self.style_override.unwrap_or(self.layout_params.default_style)
    }

    pub fn set_style_override(&mut self, style: Option<Style>) {
        self.keeping_selection(|state| state.style_override = style);
    }

    /// What `query` (already lowercase) shows in the current style, in display
    /// order. Without a query the pinned apps come first; with one, matches
    /// rank open windows, then pinned apps, then closed windows.
    fn entries_for(&self, query: &str) -> Vec<Entry> {
        let mut ranked: Vec<(u8, usize)> = (0..self.items.len())
            .filter_map(|i| Some((self.items[i].match_rank(query)?, i)))
            .collect();
        // Stable sort: within a rank the most-recently-used order stays.
        ranked.sort_by_key(|&(rank, _)| rank);
        let shown_windows: Vec<usize> = ranked.into_iter().map(|(_, i)| i).collect();
        let windows = shown_windows.iter().map(|&i| Entry::Window(i));
        if !style_has_sections(self.style()) {
            return windows.collect();
        }
        // While searching, a pinned app whose window already matched would
        // only repeat it.
        let repeats_a_match = |app: &PinnedApp| {
            !query.is_empty()
                && shown_windows
                    .iter()
                    .any(|&i| same_app(&self.items[i].app_id, &app.app_id))
        };
        let pinned = (0..self.pinned.len())
            .filter(|&i| self.pinned[i].matches(query) && !repeats_a_match(&self.pinned[i]))
            .map(Entry::Pinned);
        let closed = (0..self.closed.len())
            .filter(|&i| self.closed[i].matches(query))
            .map(Entry::Closed);
        if query.is_empty() {
            pinned.chain(windows).chain(closed).collect()
        } else {
            windows.chain(pinned).chain(closed).collect()
        }
    }

    /// What the selection points at, in terms that survive the window,
    /// pinned and closed lists changing underneath it.
    fn selection_key(&self) -> Option<SelectionKey> {
        Some(match self.selected_entry()? {
            Entry::Window(i) => SelectionKey::Window(self.items[i].id),
            Entry::Pinned(i) => SelectionKey::Pinned(self.pinned[i].app_id.clone()),
            Entry::Closed(i) => SelectionKey::Closed(self.closed[i].app_id.clone(), self.closed[i].title.clone()),
        })
    }

    fn position_of(&self, key: &SelectionKey) -> Option<usize> {
        self.entries.iter().position(|&entry| match (entry, key) {
            (Entry::Window(i), SelectionKey::Window(id)) => self.items[i].id == *id,
            (Entry::Pinned(i), SelectionKey::Pinned(app_id)) => self.pinned[i].app_id == *app_id,
            (Entry::Closed(i), SelectionKey::Closed(app_id, title)) => self.closed[i].is(app_id, title),
            _ => false,
        })
    }

    /// Applies `change` to the lists and keeps the same thing selected. When
    /// the selected window is gone, the selection moves to the nearest window
    /// at or before its old position, so it never drifts onto a pinned or
    /// closed entry.
    fn keeping_selection(&mut self, change: impl FnOnce(&mut Self)) {
        let key = self.selection_key();
        let old = self.selected_item;
        change(self);
        self.refresh_visible();
        let found = key.as_ref().and_then(|key| self.position_of(key));
        let index = found.or_else(|| {
            let windows = self.window_positions();
            windows
                .iter()
                .rev()
                .find(|&&pos| pos <= old)
                .or(windows.first())
                .copied()
        });
        if let Some(index) = index {
            self.selected_item = index;
            if index != old {
                self.selection_position = index as f32;
                self.selection_velocity = 0.0;
            }
        }
    }

    fn refresh_visible(&mut self) {
        let query = self.query.to_lowercase();
        self.entries = self.entries_for(&query);
        self.selected_item = self.selected_item.min(self.entries.len().saturating_sub(1));
        self.needs_repaint = true;
    }

    /// Positions in `entries` of the windows, in display order.
    fn window_positions(&self) -> Vec<usize> {
        (0..self.entries.len())
            .filter(|&i| matches!(self.entries[i], Entry::Window(_)))
            .collect()
    }

    pub fn add_item(&mut self, id: u32) {
        self.keeping_selection(|state| state.items.push(Item::new(id)));
    }

    pub fn update_item_title(&mut self, id: u32, new_title: String) {
        self.keeping_selection(|state| {
            state.items.with_id(id, |item| item.title = new_title);
            state.forget_reopened(id);
        });
    }

    pub fn update_item_app_id(&mut self, id: u32, new_app_id: String) {
        self.keeping_selection(|state| {
            state.items.with_id(id, |item| item.app_id = new_app_id);
            state.forget_reopened(id);
        });
    }

    /// Drops the closed entry a window has just reopened.
    fn forget_reopened(&mut self, id: u32) {
        if let Some(item) = self.items.iter().find(|item| item.id == id) {
            self.closed.retain(|c| !c.is(&item.app_id, &item.title));
        }
    }

    /// Moves a window to the front of the most-recently-used order.
    pub fn signal_item_activation(&mut self, id: u32) {
        if let Some(pos) = self.items.iter().position(|item| item.id == id) {
            self.items[pos].last_active = Some(Instant::now());
            self.items[..=pos].rotate_right(1);
            self.refresh_visible();
        }
    }

    pub fn remove_item(&mut self, id: u32) {
        self.keeping_selection(|state| {
            if let Some(item) = state.items.iter().find(|item| item.id == id)
                && !item.app_id.is_empty()
            {
                let closed = ClosedWindow {
                    app_id: item.app_id.clone(),
                    title: item.title.clone(),
                    closed_at: Instant::now(),
                };
                state.closed.retain(|c| !c.is(&closed.app_id, &closed.title));
                state.closed.insert(0, closed);
                state.closed.truncate(CLOSED_LIMIT);
            }
            state.items.retain(|item| item.id != id);
        });
    }

    pub fn get_first_item_id(&self) -> Option<u32> {
        self.items.first().map(|item| item.id)
    }

    pub fn update_item_preview(
        &mut self,
        id: u32,
        preview: (&[u8], usize),
        load_texture: impl FnOnce(String, ColorImage, TextureOptions) -> TextureHandle,
    ) {
        let options = TextureOptions {
            mipmap_mode: Some(egui::TextureFilter::Linear),
            ..TextureOptions::LINEAR
        };
        self.items.with_id(id, |item| {
            let (rgb, width) = preview;
            let image_size = [width, rgb.len() / width / 3];
            let color_image = ColorImage::from_rgb(image_size, rgb);

            if let Some((texture_handle, size)) = &mut item.preview {
                texture_handle.set(color_image, options);
                *size = image_size;
            } else {
                item.preview = Some((
                    load_texture(format!("preview-{}", item.id), color_image, options),
                    image_size,
                ));
            };
        });
        self.needs_repaint = true;
    }

    /// Size of the preview currently shown for an item, if it has one.
    pub fn item_preview_size(&self, id: u32) -> Option<[usize; 2]> {
        self.items
            .iter()
            .find(|item| item.id == id)
            .and_then(|item| item.preview.as_ref().map(|(_, size)| *size))
    }

    /// Size to scale a captured window to. Wide or tall windows are clamped to
    /// the 1:2 to 2.4:1 aspect range.
    pub fn calculate_preview_size(&self, original_size: (u32, u32)) -> (u32, u32) {
        let (original_width, original_height) = original_size;
        let width = original_width * PREVIEW_HEIGHT / original_height.max(1);
        (width.clamp(PREVIEW_HEIGHT / 2, PREVIEW_HEIGHT * 12 / 5), PREVIEW_HEIGHT)
    }

    /// Called each time the switcher opens: clears the search, selects the
    /// window used before the current one and restarts the opening animation.
    pub fn reset_selected_item(&mut self) {
        self.query.clear();
        self.refresh_visible();
        let windows = self.window_positions();
        self.selected_item = windows
            .get(windows.len().min(2).saturating_sub(1))
            .copied()
            .unwrap_or(0);
        self.selection_position = self.selected_item as f32;
        self.selection_velocity = 0.0;
        self.list_scroll = 0;
        self.hovered_item = None;
        self.open_progress = 0.0;
        self.held = false;
        self.last_tick = None;
        self.needs_repaint = true;
    }

    /// The selected window; `None` when the selection is a pinned app or a
    /// closed window.
    pub fn get_selected_item_id(&self) -> Option<u32> {
        match self.selected_entry()? {
            Entry::Window(index) => Some(self.items[index].id),
            _ => None,
        }
    }

    /// What choosing the selected entry does.
    pub fn selected_activation(&self) -> Option<Activation> {
        self.activation_at(self.selected_item)
    }

    /// What choosing the entry at `position` does.
    pub fn activation_at(&self, position: usize) -> Option<Activation> {
        let entry = *self.entries.get(position)?;
        Some(activation_for(&self.items, &self.pinned, &self.closed, entry))
    }

    /// The window shown with number badge `number` (1-based), if any.
    pub fn get_numbered_item_id(&self, number: usize) -> Option<u32> {
        let ordinal = number.checked_sub(1)?;
        let position = *self.window_positions().get(ordinal)?;
        match self.entries[position] {
            Entry::Window(index) => Some(self.items[index].id),
            _ => None,
        }
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn push_query(&mut self, text: &str) {
        self.query.extend(text.chars().filter(|c| !c.is_control()));
        self.refresh_visible();
        self.select_first_window();
    }

    pub fn pop_query(&mut self) {
        if self.query.pop().is_some() {
            self.refresh_visible();
            self.select_first_window();
        }
    }

    /// The best match: the first window, else the first entry.
    fn select_first_window(&mut self) {
        let first = self.window_positions().first().copied().unwrap_or(0);
        self.select_index(first);
    }

    /// Selects an entry index. Grid-like styles jump instead of sliding the
    /// highlight across many cards (e.g. on wrap-around); the 3D styles always
    /// animate, since the motion is the point there.
    fn select_index(&mut self, index: usize) {
        self.selected_item = index;
        let far = (index as f32 - self.selection_position).abs() > 2.5;
        if far && !matches!(self.style(), Style::Carousel | Style::Fan) {
            self.selection_position = index as f32;
            self.selection_velocity = 0.0;
        }
        self.needs_repaint = true;
    }

    /// Tab: the next window, wrapping. Pinned apps and closed windows are
    /// skipped; from one of them this lands on the first window.
    pub fn select_next_item(&mut self) {
        self.select_window(true);
    }

    /// Shift+Tab: the previous window, wrapping.
    pub fn select_previous_item(&mut self) {
        self.select_window(false);
    }

    fn select_window(&mut self, forward: bool) {
        let windows = self.window_positions();
        let n = windows.len();
        if n == 0 {
            return;
        }
        let next = match (windows.iter().position(|&p| p == self.selected_item), forward) {
            (Some(k), true) => (k + 1) % n,
            (Some(k), false) => (k + n - 1) % n,
            (None, true) => 0,
            (None, false) => n - 1,
        };
        self.select_index(windows[next]);
    }

    /// Left and right arrows: the next or previous entry of any kind, wrapping.
    pub fn select_adjacent(&mut self, forward: bool) {
        let n = self.entries.len();
        if n == 0 {
            return;
        }
        self.select_index(if forward {
            (self.selected_item + 1) % n
        } else {
            (self.selected_item + n - 1) % n
        });
    }

    /// Moves the selection to the next (or previous) visible window of the
    /// selected window's app, wrapping. Does nothing when the app has no other
    /// visible window.
    pub fn select_same_app(&mut self, backwards: bool) {
        let count = self.entries.len();
        let Some(Entry::Window(current)) = self.entries.get(self.selected_item).copied() else {
            return;
        };
        let app_id = &self.items[current].app_id;
        let target = (1..count)
            .map(|step| {
                if backwards {
                    (self.selected_item + count - step) % count
                } else {
                    (self.selected_item + step) % count
                }
            })
            .find(|&index| matches!(self.entries[index], Entry::Window(i) if same_app(&self.items[i].app_id, app_id)));
        if let Some(index) = target {
            self.select_index(index);
        }
    }

    /// Moves the selection to the card above or below, picking the one whose
    /// center is horizontally closest.
    pub fn select_vertical(&mut self, down: bool) {
        let rects = &self.layout_computed.item_rects;
        let Some(current) = rects.get(self.selected_item).filter(|r| r.is_positive()) else {
            return;
        };
        let (cx, cy) = (current.center().x, current.center().y);
        let best = rects
            .iter()
            .enumerate()
            .filter(|(_, rect)| rect.is_positive())
            .filter(|(_, rect)| {
                if down {
                    rect.center().y > cy + 1.0
                } else {
                    rect.center().y < cy - 1.0
                }
            })
            .min_by(|(_, a), (_, b)| {
                let key = |r: &Rect| ((r.center().y - cy).abs(), (r.center().x - cx).abs());
                key(a).partial_cmp(&key(b)).unwrap()
            })
            .map(|(index, _)| index);
        if let Some(index) = best {
            self.select_index(index);
        }
    }

    /// Keeps the open switcher fully transparent and its opening fade idle
    /// until `reveal`. Selection changes still apply.
    pub fn hold(&mut self) {
        self.held = true;
        self.open_progress = 0.0;
        self.last_tick = None;
        self.needs_repaint = true;
    }

    /// Ends a `hold`: the opening fade starts from transparent now.
    pub fn reveal(&mut self) {
        if self.held {
            self.held = false;
            self.open_progress = 0.0;
            self.last_tick = None;
            self.needs_repaint = true;
        }
    }

    pub fn is_held(&self) -> bool {
        self.held
    }

    /// Advances animations to `now`. Returns whether any is still running.
    pub fn tick(&mut self, now: Instant) -> bool {
        let dt = self
            .last_tick
            .map_or(0.0, |last| now.duration_since(last).as_secs_f32().min(0.25));
        self.last_tick = Some(now);

        if !self.held {
            self.open_progress = (self.open_progress + dt / OPEN_DURATION).min(1.0);
        }
        let target = self.selected_item as f32;
        if self.style() == Style::Carousel {
            (self.selection_position, self.selection_velocity) =
                spring(self.selection_position, self.selection_velocity, target, dt);
        } else {
            self.selection_position = approach(self.selection_position, target, dt);
            self.selection_velocity = 0.0;
        }

        let animating = self.is_animating();
        if animating {
            self.needs_repaint = true;
        } else {
            // Frames stop while nothing moves, so the next animation's first
            // frame must not count the idle time since this one.
            self.last_tick = None;
        }
        animating
    }

    pub fn is_animating(&self) -> bool {
        (self.open_progress < 1.0 && !self.held)
            || self.selection_position != self.selected_item as f32
            || self.selection_velocity != 0.0
    }

    pub fn set_hovered_item(&mut self, index: Option<usize>) {
        if self.hovered_item != index {
            self.hovered_item = index;
            self.needs_repaint = true;
        }
    }

    pub fn needs_repaint(&self) -> bool {
        self.needs_repaint
    }

    pub fn mark_dirty(&mut self) {
        self.needs_repaint = true;
    }

    pub fn mark_repainted(&mut self) {
        self.needs_repaint = false;
    }

    pub fn set_monitor_width(&mut self, width: u32) {
        self.monitor_width = width;
    }

    /// Grid card width for an item: thumbnail at `thumbnail_height`, between
    /// square and 2:1.
    fn grid_card_width(&self, item: &Item) -> u32 {
        let h = self.layout_params.thumbnail_height as f32;
        let thumb = (item.aspect() * h).clamp(h, h * 2.0);
        thumb.round() as u32 + self.layout_params.item_padding * 2
    }

    fn grid_card_height(&self) -> u32 {
        let p = &self.layout_params;
        p.header_height + p.thumbnail_height + p.item_padding * 2
    }

    fn get_window_max_width(&self) -> u32 {
        // Unbounded until a percentage has a monitor width to apply to.
        self.layout_params
            .window_max_width
            .resolve(self.monitor_width)
            .unwrap_or(u32::MAX)
    }

    fn content_max_width(&self) -> u32 {
        self.get_window_max_width()
            .saturating_sub(self.layout_params.window_padding * 2)
    }

    pub fn get_params(&self) -> &LayoutParams {
        &self.layout_params
    }

    /// Lays out the active style. The width depends on every open window, not
    /// just the search matches; the grid, icons and list get shorter as a
    /// search filters entries out.
    pub fn calculate_layout(&mut self) -> LayoutResult<'_> {
        let style = self.style();
        let mut computed = match style {
            Style::Grid => self.layout_grid(),
            Style::Icons => self.layout_icons(),
            Style::Strip => self.layout_strip(),
            Style::List => self.layout_list(),
            Style::Carousel | Style::Fan => self.layout_stage(),
        };
        computed.style = style;
        computed.full_height = computed.full_height.max(computed.window_height);
        computed.toolbar_rects = self.toolbar_rects(&computed);
        self.layout_computed = computed;

        LayoutResult {
            items: &self.items,
            entries: &self.entries,
            pinned: &self.pinned,
            closed: &self.closed,
            query: &self.query,
            selected_item: (!self.entries.is_empty()).then_some(self.selected_item),
            selection_position: self.selection_position,
            open_progress: self.open_progress,
            hovered_item: self.hovered_item,
            params: &self.layout_params,
            computed: &self.layout_computed,
        }
    }

    fn toolbar_width() -> f32 {
        ToolbarButton::ALL.len() as f32 * (metrics::TOOLBAR_BUTTON + metrics::TOOLBAR_GAP)
    }

    /// Search field (leaving room for the toolbar) and section label across
    /// the top. Returns them and where the content starts.
    fn header(&self, content_width: f32) -> (Rect, Pos2, f32) {
        let p = &self.layout_params;
        let padding = p.window_padding as f32;
        let search_rect = Rect::from_min_size(
            Pos2::new(padding, padding),
            Vec2::new(content_width - Self::toolbar_width() - 8.0, p.search_height as f32),
        );
        let label = Pos2::new(padding + 2.0, padding + (p.search_height + p.items_vertical_gap) as f32);
        let content_top = padding + (p.search_height + p.items_vertical_gap + p.section_label_height) as f32;
        (search_rect, label, content_top)
    }

    fn toolbar_rects(&self, computed: &LayoutComputed) -> Vec<(ToolbarButton, Rect)> {
        let padding = self.layout_params.window_padding as f32;
        let size = metrics::TOOLBAR_BUTTON;
        let y = match computed.search_rect {
            Some(search) => search.center().y - size / 2.0,
            None => padding,
        };
        let left = computed.window_width as f32 - padding - Self::toolbar_width() + metrics::TOOLBAR_GAP;
        ToolbarButton::ALL
            .into_iter()
            .enumerate()
            .map(|(i, button)| {
                let x = left + i as f32 * (size + metrics::TOOLBAR_GAP);
                (button, Rect::from_min_size(Pos2::new(x, y), Vec2::splat(size)))
            })
            .collect()
    }

    fn min_content_width(&self) -> u32 {
        self.layout_params
            .min_window_width
            .saturating_sub(self.layout_params.window_padding * 2)
    }

    /// Search header over sections of centered rows. Each section has a
    /// heading and rows of cells of one height. The width fits `all_entries`
    /// (everything, unfiltered) so it holds while `shown_entries` change with
    /// the search; the height fits `shown_entries`.
    fn rows_layout(
        &self,
        all_entries: &[Entry],
        shown_entries: &[Entry],
        width_of: &dyn Fn(Entry) -> u32,
        height_of: &dyn Fn(Section) -> u32,
        max_content_width: u32,
    ) -> LayoutComputed {
        let p = &self.layout_params;
        let gap = p.items_horizontal_gap;
        let sections_of = |entries: &[Entry]| -> Vec<(Section, Vec<u32>)> {
            let mut sections: Vec<(Section, Vec<u32>)> = Vec::new();
            for &entry in entries {
                match sections.last_mut() {
                    Some((section, widths)) if *section == entry.section() => widths.push(width_of(entry)),
                    _ => sections.push((entry.section(), vec![width_of(entry)])),
                }
            }
            // An empty switcher still shows the windows heading.
            if sections.is_empty() {
                sections.push((Section::Windows, Vec::new()));
            }
            sections
        };
        let all = sections_of(all_entries);
        let shown = sections_of(shown_entries);

        // (widest row, total height) of the sections once packed into rows.
        let measure = |sections: &[(Section, Vec<u32>)]| -> (u32, u32) {
            let mut widest = 0;
            let mut height = 0;
            for (index, (section, widths)) in sections.iter().enumerate() {
                let (rows, longest) = pack_rows(widths, max_content_width, gap);
                widest = widest.max(longest);
                let count = rows.len().max(1) as u32;
                height += p.section_label_height + count * height_of(*section) + (count - 1) * p.items_vertical_gap;
                if index > 0 {
                    height += p.items_vertical_gap + metrics::SECTION_GAP as u32;
                }
            }
            (widest, height)
        };
        // A filtered or re-ranked list can pack into a wider or taller set of
        // rows than the full one, so the window grows to hold either.
        let (all_width, all_height) = measure(&all);
        let (shown_width, shown_height) = measure(&shown);
        let content_width = all_width.max(shown_width).max(self.min_content_width());
        let (search_rect, label, _) = self.header(content_width as f32);

        let padding = p.window_padding as f32;
        let mut rects = Vec::new();
        let mut labels = Vec::new();
        let mut y = label.y;
        for (index, (section, widths)) in shown.iter().enumerate() {
            if index > 0 {
                y += metrics::SECTION_GAP;
            }
            labels.push((Pos2::new(label.x, y), *section));
            y += p.section_label_height as f32;
            let cell_height = height_of(*section);
            let (rows, _) = pack_rows(widths, max_content_width, gap);
            for row in rows {
                let row_width: u32 = row.iter().sum::<u32>() + (row.len() as u32).saturating_sub(1) * gap;
                let mut x = padding + content_width.saturating_sub(row_width) as f32 / 2.0;
                for width in row {
                    rects.push(Rect::from_min_size(
                        Pos2::new(x, y),
                        Vec2::new(width as f32, cell_height as f32),
                    ));
                    x += (width + gap) as f32;
                }
                y += (cell_height + p.items_vertical_gap) as f32;
            }
        }
        LayoutComputed {
            window_width: content_width + p.window_padding * 2,
            window_height: label.y as u32 + shown_height + p.window_padding,
            full_height: label.y as u32 + all_height + p.window_padding,
            search_rect: Some(search_rect),
            section_labels: labels,
            item_rects: rects,
            ..Default::default()
        }
    }

    fn layout_grid(&self) -> LayoutComputed {
        let [compact_w, compact_h] = metrics::COMPACT_CELL;
        let width_of = |entry: Entry| match entry {
            Entry::Window(i) => self.grid_card_width(&self.items[i]),
            _ => compact_w as u32,
        };
        let height_of = |section: Section| match section {
            Section::Windows => self.grid_card_height(),
            _ => compact_h as u32,
        };
        self.rows_layout(
            &self.entries_for(""),
            &self.entries,
            &width_of,
            &height_of,
            self.content_max_width(),
        )
    }

    fn layout_icons(&self) -> LayoutComputed {
        let [cell_w, cell_h] = metrics::ICON_CELL;
        let columns = metrics::ICON_COLUMNS;
        let launcher_width = columns * cell_w as u32 + (columns - 1) * self.layout_params.items_horizontal_gap;
        self.rows_layout(
            &self.entries_for(""),
            &self.entries,
            &|_| cell_w as u32,
            &|_| cell_h as u32,
            self.content_max_width().min(launcher_width),
        )
    }

    fn layout_strip(&self) -> LayoutComputed {
        let p = &self.layout_params;
        let cell = metrics::STRIP_CELL;
        let gap = metrics::STRIP_GAP;
        let padding = p.window_padding as f32;
        let per_row = (((self.content_max_width() as f32 + gap) / (cell + gap)) as u32)
            .clamp(1, metrics::STRIP_MAX_COLUMNS) as usize;
        let columns = self.items.len().clamp(1, per_row) as f32;
        let min_width = Self::toolbar_width() + 200.0;
        let content_width = (columns * cell + (columns - 1.0) * gap).max(min_width);
        let top = padding + metrics::TOOLBAR_BUTTON + 10.0;
        let rows = self.items.len().div_ceil(per_row).max(1) as f32;
        let grid_height = rows * cell + (rows - 1.0) * gap;

        let rects = (0..self.entries.len())
            .map(|index| {
                let row = index / per_row;
                let in_row = (self.entries.len() - row * per_row).min(per_row) as f32;
                let row_width = in_row * cell + (in_row - 1.0).max(0.0) * gap;
                let x0 = padding + (content_width - row_width) / 2.0;
                let col = (index % per_row) as f32;
                Rect::from_min_size(
                    Pos2::new(x0 + col * (cell + gap), top + row as f32 * (cell + gap)),
                    Vec2::splat(cell),
                )
            })
            .collect();
        let caption_top = top + grid_height + 10.0;
        LayoutComputed {
            window_width: (content_width + padding * 2.0) as u32,
            window_height: (caption_top + metrics::CAPTION_HEIGHT + padding) as u32,
            item_rects: rects,
            caption_rect: Some(Rect::from_min_size(
                Pos2::new(padding, caption_top),
                Vec2::new(content_width, metrics::CAPTION_HEIGHT),
            )),
            ..Default::default()
        }
    }

    /// The list's lines: a heading before each section when more than one
    /// section is listed, then one row per entry (its index in `entries`).
    fn list_lines(entries: &[Entry]) -> Vec<ListLine> {
        let multiple = entries.windows(2).any(|pair| pair[0].section() != pair[1].section());
        let mut lines = Vec::new();
        for (index, entry) in entries.iter().enumerate() {
            if multiple && (index == 0 || entries[index - 1].section() != entry.section()) {
                lines.push(ListLine::Heading(entry.section()));
            }
            lines.push(ListLine::Row(index));
        }
        lines
    }

    fn layout_list(&mut self) -> LayoutComputed {
        let content_width = metrics::LIST_WIDTH;
        let (search_rect, _, _) = self.header(content_width);
        let top = search_rect.max.y + 10.0;
        let max_height = metrics::LIST_MAX_ROWS as f32 * metrics::LIST_ROW;
        let height_of = |line: &ListLine| match line {
            ListLine::Heading(_) => metrics::LIST_HEADING,
            ListLine::Row(_) => metrics::LIST_ROW,
        };
        let span = |lines: &[ListLine]| lines.iter().map(height_of).sum::<f32>();

        let full_height = span(&Self::list_lines(&self.entries_for(""))).clamp(metrics::LIST_ROW, max_height);
        let lines = Self::list_lines(&self.entries);
        let shown_height = span(&lines).clamp(metrics::LIST_ROW, max_height);

        if let Some(selected) = lines.iter().position(|l| *l == ListLine::Row(self.selected_item)) {
            if selected < self.list_scroll {
                self.list_scroll = selected;
                if selected > 0 && matches!(lines[selected - 1], ListLine::Heading(_)) {
                    self.list_scroll -= 1;
                }
            }
            while span(&lines[self.list_scroll..=selected]) > max_height {
                self.list_scroll += 1;
            }
        }
        self.list_scroll = self.list_scroll.min(lines.len().saturating_sub(1));
        while self.list_scroll > 0 && span(&lines[self.list_scroll - 1..]) <= max_height {
            self.list_scroll -= 1;
        }

        let padding = self.layout_params.window_padding as f32;
        let mut rects = vec![Rect::NOTHING; self.entries.len()];
        let mut labels = Vec::new();
        let mut y = 0.0;
        for line in &lines[self.list_scroll..] {
            if y + height_of(line) > max_height {
                break;
            }
            match line {
                ListLine::Heading(section) => labels.push((Pos2::new(padding + 14.0, top + y + 6.0), *section)),
                ListLine::Row(index) => {
                    rects[*index] = Rect::from_min_size(
                        Pos2::new(padding, top + y),
                        Vec2::new(content_width, metrics::LIST_ROW - 4.0),
                    );
                }
            }
            y += height_of(line);
        }
        LayoutComputed {
            window_width: (content_width + padding * 2.0) as u32,
            window_height: (top + shown_height + padding) as u32,
            full_height: (top + full_height + padding) as u32,
            search_rect: Some(search_rect),
            section_labels: labels,
            item_rects: rects,
            ..Default::default()
        }
    }

    /// The stage width the carousel or fan needs for the open windows: room
    /// for the widest the group of cards gets as the selection moves along it.
    fn stage_width(&self) -> f32 {
        use metrics::*;
        let style = self.style();
        let beside = self.items.len().saturating_sub(1);
        let widest = (0..=beside)
            .map(|left| stage_extent(style, left as f32) + stage_extent(style, (beside - left) as f32))
            .fold(0.0, f32::max);
        let max = (self.content_max_width() as f32).clamp(STAGE_MIN_WIDTH, STAGE_MAX_WIDTH);
        (widest + 2.0 * STAGE_MARGIN).clamp(STAGE_MIN_WIDTH, max)
    }

    /// Carousel and fan: a stage sized for the windows, a dock of icons under
    /// it, then the selected window's title.
    fn layout_stage(&self) -> LayoutComputed {
        let padding = self.layout_params.window_padding as f32;
        let content_width = self.stage_width();
        let stage = Rect::from_min_size(
            Pos2::new(padding, padding + metrics::TOOLBAR_BUTTON + 4.0),
            Vec2::new(content_width, metrics::STAGE_HEIGHT),
        );

        let cell = metrics::DOCK_CELL;
        let gap = metrics::DOCK_GAP;
        let fit = (((content_width + gap) / (cell + gap)) as usize).max(1);
        let count = self.entries.len().min(fit);
        // Slide the dock so the selection stays in view when it can't show every window.
        let first = self
            .selected_item
            .saturating_sub(count / 2)
            .min(self.entries.len().saturating_sub(count));
        let dock_width = count as f32 * cell + count.saturating_sub(1) as f32 * gap;
        let dock_x = padding + (content_width - dock_width) / 2.0;
        let dock_y = stage.max.y + 12.0;
        let rects = (0..self.entries.len())
            .map(|index| {
                if index < first || index >= first + count {
                    return Rect::NOTHING;
                }
                Rect::from_min_size(
                    Pos2::new(dock_x + (index - first) as f32 * (cell + gap), dock_y),
                    Vec2::splat(cell),
                )
            })
            .collect();
        let caption_top = dock_y + cell + 8.0;
        LayoutComputed {
            window_width: (content_width + padding * 2.0) as u32,
            window_height: (caption_top + metrics::CAPTION_HEIGHT + padding) as u32,
            item_rects: rects,
            caption_rect: Some(Rect::from_min_size(
                Pos2::new(padding, caption_top),
                Vec2::new(content_width, metrics::CAPTION_HEIGHT),
            )),
            stage_rect: Some(stage),
            ..Default::default()
        }
    }
}

/// Where a carousel card sits, `d` cards from the selection (negative to the
/// left), once the opening animation has spread the cards by `spread`.
pub struct CarouselCard {
    /// Offset of the card's center from the selected card's, before perspective.
    pub x: f32,
    /// Depth behind the stage plane.
    pub z: f32,
    /// Turn about the vertical axis, in radians.
    pub angle: f32,
    /// Size multiplier: `CAROUSEL_SELECTED_GROW` at the center, easing to 1
    /// one card away.
    pub grow: f32,
}

pub fn carousel_card(d: f32, spread: f32) -> CarouselCard {
    use metrics::*;
    let w = STAGE_HEIGHT * CAROUSEL_THUMB * TYPICAL_ASPECT + CARD_PAD * 2.0;
    let near = d.abs().min(1.0);
    let beyond = (d.abs() - 1.0).max(0.0);
    let side = d.signum();
    let extra = CAROUSEL_SELECTED_GROW - 1.0;
    // Neighbors step aside by the half-width the selected card gains, so the
    // larger card covers no more of them.
    let make_room = near * extra * w / 2.0;
    CarouselCard {
        x: side * ((near * CAROUSEL_NEAR + beyond * CAROUSEL_BEYOND) * w + make_room) * spread,
        z: (near * CAROUSEL_DEPTH_NEAR + beyond * CAROUSEL_DEPTH_BEYOND) * w,
        angle: -side * near * CAROUSEL_TURN_DEGREES.to_radians(),
        grow: 1.0 + extra * (1.0 - near),
    }
}

impl CarouselCard {
    /// Screen offset from the selected card's center of the point `u` along
    /// the card's width from its center, and the perspective scale there.
    pub fn project(&self, u: f32) -> (f32, f32) {
        let u = u * self.grow;
        let world_x = self.x + u * self.angle.cos();
        let world_z = self.z + u * self.angle.sin();
        let scale = metrics::CAROUSEL_FOCAL / (metrics::CAROUSEL_FOCAL + world_z);
        (world_x * scale, scale * self.grow)
    }
}

/// Where a fan card sits, `d` cards from the selection.
pub struct FanCard {
    /// Rotation about the pivot below the stage, in radians.
    pub angle: f32,
    /// 1 for the raised selected card, 0 for the rest.
    pub lift: f32,
    pub scale: f32,
    /// Distance from the pivot to the card's center.
    pub arc_radius: f32,
}

pub fn fan_card(d: f32, spread: f32) -> FanCard {
    use metrics::*;
    let lift = 1.0 - d.abs().min(1.0);
    FanCard {
        angle: d * FAN_STEP_DEGREES.to_radians() * spread,
        lift,
        scale: FAN_LOWERED_SCALE + (FAN_RAISED_SCALE - FAN_LOWERED_SCALE) * lift,
        arc_radius: STAGE_HEIGHT * (FAN_RADIUS + FAN_LIFT * lift),
    }
}

/// How far right of the selected card's center the carousel's or fan's
/// cards reach when `beside` cards (fractional while the selection slides)
/// sit to its right. Mirrored, the same holds for the left. Cards are taken
/// at the widest window shape.
pub fn stage_extent(style: Style, beside: f32) -> f32 {
    use metrics::*;
    let h = STAGE_HEIGHT;
    let (side_cards, thumb, header) = if style == Style::Fan {
        (FAN_SIDE_CARDS, FAN_THUMB, FAN_HEADER)
    } else {
        (CAROUSEL_SIDE_CARDS, CAROUSEL_THUMB, CAROUSEL_HEADER)
    };
    let reach = side_cards as f32 + 1.0;
    let half_w = (h * thumb * MAX_ASPECT + CARD_PAD * 2.0) / 2.0;
    let half_h = (header + h * thumb + CARD_PAD) / 2.0;
    let right_edge = |d: f32| -> f32 {
        if style == Style::Fan {
            let card = fan_card(d, 1.0);
            let (sin, cos) = card.angle.sin_cos();
            card.arc_radius * sin + (half_w * cos + half_h * sin.abs()) * card.scale
        } else {
            let card = carousel_card(d, 1.0);
            card.project(half_w).0.max(card.project(-half_w).0)
        }
    };
    (0..)
        .map(|i| beside.min(reach - 0.01) - i as f32)
        .take_while(|&d| d > -reach)
        .map(right_edge)
        .fold(0.0, f32::max)
}

/// How far right of the stage's center the selected card sits so that the
/// group of `count` cards is centered, with the selection at `position`.
pub fn stage_focus_offset(style: Style, count: usize, position: f32) -> f32 {
    let last = count.saturating_sub(1) as f32;
    let position = position.clamp(0.0, last);
    (stage_extent(style, position) - stage_extent(style, last - position)) / 2.0
}

#[derive(Clone, Copy, PartialEq)]
enum ListLine {
    Heading(Section),
    /// Index into the entries.
    Row(usize),
}

/// Greedily packs widths into rows no wider than `max_width`. Returns the rows
/// and the width of the widest one.
fn pack_rows(widths: &[u32], max_width: u32, gap: u32) -> (Vec<Vec<u32>>, u32) {
    let mut rows: Vec<(Vec<u32>, u32)> = Vec::new();
    for &width in widths {
        if let Some((row, row_width)) = rows.last_mut()
            && *row_width + gap + width <= max_width
        {
            row.push(width);
            *row_width += gap + width;
            continue;
        }
        rows.push((vec![width], width));
    }
    let longest = rows.iter().map(|(_, w)| *w).max().unwrap_or(0);
    (rows.into_iter().map(|(row, _)| row).collect(), longest)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn state_with(windows: &[(&str, &str)]) -> GuiState {
        let mut state = GuiState::default();
        for (id, (title, app_id)) in windows.iter().enumerate() {
            state.add_item(id as u32);
            state.update_item_title(id as u32, title.to_string());
            state.update_item_app_id(id as u32, app_id.to_string());
        }
        state
    }

    fn many(count: usize) -> Vec<(String, String)> {
        (0..count).map(|i| (format!("window {i}"), format!("app{i}"))).collect()
    }

    fn refs(windows: &[(String, String)]) -> Vec<(&str, &str)> {
        windows.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect()
    }

    #[test]
    fn opening_selects_the_previous_window() {
        let mut state = state_with(&[("a", "x"), ("b", "y"), ("c", "z")]);
        state.reset_selected_item();
        assert_eq!(state.get_selected_item_id(), Some(1));
    }

    fn run_ticks(state: &mut GuiState, start: Instant, from_ms: u64, to_ms: u64) -> bool {
        let mut animating = false;
        for ms in (from_ms..=to_ms).step_by(16) {
            animating = state.tick(start + Duration::from_millis(ms));
        }
        animating
    }

    #[test]
    fn a_held_switcher_stays_transparent_and_idle() {
        let mut state = state_with(&[("a", "x"), ("b", "y"), ("c", "z")]);
        state.reset_selected_item();
        state.hold();
        let start = Instant::now();
        let animating = run_ticks(&mut state, start, 0, 1000);
        assert_eq!(state.open_progress, 0.0);
        assert!(!animating, "no busy frames while held");
        assert!(!state.is_animating());
    }

    #[test]
    fn selection_still_moves_while_held() {
        let mut state = state_with(&[("a", "x"), ("b", "y"), ("c", "z")]);
        state.reset_selected_item();
        state.hold();
        state.select_next_item();
        assert_eq!(state.get_selected_item_id(), Some(2));
        let start = Instant::now();
        assert!(
            state.tick(start) || state.tick(start + Duration::from_millis(16)),
            "selection animates"
        );
        run_ticks(&mut state, start, 32, 2000);
        assert_eq!(state.selection_position, state.selected_item as f32);
        assert_eq!(state.open_progress, 0.0);
    }

    #[test]
    fn revealing_fades_in_from_transparent_and_completes() {
        let mut state = state_with(&[("a", "x"), ("b", "y")]);
        state.reset_selected_item();
        state.hold();
        let start = Instant::now();
        run_ticks(&mut state, start, 0, 1000);
        state.reveal();
        assert_eq!(state.open_progress, 0.0);
        assert!(state.is_animating());
        // The long idle before the reveal does not count toward the fade.
        let reveal = start + Duration::from_millis(1000);
        state.tick(reveal);
        state.tick(reveal + Duration::from_millis(16));
        assert!(
            state.open_progress > 0.0 && state.open_progress < 1.0,
            "{}",
            state.open_progress
        );
        let animating = run_ticks(&mut state, reveal, 32, 1500);
        assert_eq!(state.open_progress, 1.0);
        assert!(!animating);
    }

    #[test]
    fn opening_with_one_window_selects_it() {
        let mut state = state_with(&[("only", "x")]);
        state.reset_selected_item();
        assert_eq!(state.get_selected_item_id(), Some(0));
    }

    #[test]
    fn search_matches_title_or_app_id_case_insensitively() {
        let mut state = state_with(&[
            ("Inbox - Mail", "thunderbird"),
            ("README.md", "org.gnome.TextEditor"),
            ("Discord", "brave-discord"),
        ]);
        state.reset_selected_item();
        state.push_query("TEXT");
        assert_eq!(state.get_selected_item_id(), Some(1));
        for _ in 0..4 {
            state.pop_query();
        }
        state.push_query("disc");
        assert_eq!(state.get_selected_item_id(), Some(2));
        assert_eq!(state.get_numbered_item_id(2), None);
    }

    #[test]
    fn search_with_no_match_selects_nothing() {
        let mut state = state_with(&[("a", "x")]);
        state.push_query("zzz");
        assert_eq!(state.get_selected_item_id(), None);
    }

    #[test]
    fn number_badges_follow_display_order() {
        let mut state = state_with(&[("a", "x"), ("b", "y"), ("c", "z")]);
        state.signal_item_activation(2);
        assert_eq!(state.get_numbered_item_id(1), Some(2));
        assert_eq!(state.get_numbered_item_id(3), Some(1));
        assert_eq!(state.get_numbered_item_id(0), None);
        assert_eq!(state.get_numbered_item_id(4), None);
    }

    #[test]
    fn activation_records_when_a_window_was_used() {
        let mut state = state_with(&[("a", "x"), ("b", "y")]);
        assert!(state.items.iter().all(|i| i.last_active().is_none()));
        state.signal_item_activation(1);
        assert_eq!(state.items[0].id, 1);
        assert!(state.items[0].last_active().is_some());
        assert!(state.items[1].last_active().is_none());
    }

    #[test]
    fn selection_wraps_both_ways() {
        let mut state = state_with(&[("a", "x"), ("b", "y")]);
        state.reset_selected_item();
        state.select_next_item();
        assert_eq!(state.get_selected_item_id(), Some(0));
        state.select_previous_item();
        assert_eq!(state.get_selected_item_id(), Some(1));
    }

    /// Three windows (ids 0-2), two pinned apps (one running) and two closed windows.
    fn state_with_sections(style: Style) -> GuiState {
        let mut state = state_with(&[("a", "x"), ("b", "y"), ("c", "z"), ("gone1", "g1"), ("gone2", "g2")]);
        state.remove_item(3);
        state.remove_item(4);
        state.set_pinned(vec![PinnedApp::new("y", "Why"), PinnedApp::new("p", "Pee")]);
        state.set_style_override(Some(style));
        state.set_monitor_width(2560);
        state
    }

    fn entry_list(state: &mut GuiState) -> Vec<Entry> {
        state.calculate_layout().entries.to_vec()
    }

    #[test]
    fn searching_keeps_the_width_and_top_and_shrinks_sectioned_styles() {
        for style in Style::ALL {
            let mut state = state_with_sections(style);
            let before = state.calculate_layout().computed.clone_sizes();
            state.push_query("a");
            let layout = state.calculate_layout();
            let (width, height, full) = layout.computed.clone_sizes();
            assert_eq!((width, full), (before.0, before.2), "{style:?}");
            if style_has_sections(style) {
                assert!(height < before.1, "{style:?}: {height} not below {}", before.1);
            } else {
                assert_eq!(height, before.1, "{style:?}");
            }
            // Window "a" only; "y"/"Why" and "p" do not contain an "a".
            let shown = layout.computed.item_rects.iter().filter(|r| r.is_positive()).count();
            assert_eq!(shown, 1, "{style:?}");
            assert!(
                layout
                    .computed
                    .item_rects
                    .iter()
                    .filter(|r| r.is_positive())
                    .all(|r| r.max.y <= height as f32),
                "{style:?}"
            );
        }
    }

    #[test]
    fn a_reordered_search_result_stays_inside_the_window() {
        let mut state = state_with(&[("a", "a"), ("b", "b"), ("c", "c")]);
        state.layout_params.items_horizontal_gap = 0;
        state.layout_params.min_window_width = 0;
        let widths = [40, 10, 55];
        let width_of = |entry: Entry| match entry {
            Entry::Window(i) => widths[i],
            _ => 0,
        };
        let all = [Entry::Window(0), Entry::Window(1), Entry::Window(2)];
        // Packs as [40 55] [10]: a 95-wide row, where the full list's widest is 55.
        let shown = [Entry::Window(0), Entry::Window(2), Entry::Window(1)];
        let computed = state.rows_layout(&all, &shown, &width_of, &|_| 10, 100);
        for rect in &computed.item_rects {
            assert!(
                rect.min.x >= 0.0 && rect.max.x <= computed.window_width as f32,
                "{rect:?} in {}",
                computed.window_width
            );
        }
    }

    #[test]
    fn carousel_and_fan_grow_with_the_window_count_up_to_a_limit() {
        for style in [Style::Carousel, Style::Fan] {
            let width = |count: usize| {
                let mut state = state_with(&refs(&many(count)));
                state.set_style_override(Some(style));
                state.set_monitor_width(3440);
                state.calculate_layout().computed.window_width
            };
            let (one, three, twelve, forty) = (width(1), width(3), width(12), width(40));
            assert!(one < three && three < twelve, "{style:?}: {one} {three} {twelve}");
            assert!(three < 1200, "{style:?}: three windows need {three} px");
            assert_eq!(twelve, forty, "{style:?}: past the cards shown, the width holds");
        }
    }

    #[test]
    fn the_card_group_is_centered_on_the_stage() {
        for style in [Style::Carousel, Style::Fan] {
            assert_eq!(stage_focus_offset(style, 1, 0.0), 0.0, "{style:?}");
            assert_eq!(stage_focus_offset(style, 3, 1.0), 0.0, "{style:?}");
            let first = stage_focus_offset(style, 3, 0.0);
            assert!(first < 0.0, "{style:?}: the first card sits left of center");
            assert_eq!(stage_focus_offset(style, 3, 2.0), -first, "{style:?}");
            // The group never spills past the stage edges.
            let mut state = state_with(&refs(&many(3)));
            state.set_style_override(Some(style));
            state.set_monitor_width(3440);
            let half_stage = state.calculate_layout().computed.stage_rect.unwrap().width() / 2.0;
            for position in [0.0, 0.5, 1.0, 1.5, 2.0] {
                let offset = stage_focus_offset(style, 3, position);
                let left = offset - stage_extent(style, position);
                let right = offset + stage_extent(style, 2.0 - position);
                assert!(left >= -half_stage && right <= half_stage, "{style:?} at {position}");
            }
        }
    }

    #[test]
    fn find_match_prefers_a_word_start_and_returns_original_byte_offsets() {
        let found = find_match("Notes — Notebook", "note").unwrap();
        assert_eq!((found.range, found.word_start), (0..4, true));
        let found = find_match("keynote — Notes", "NOTE").unwrap();
        assert_eq!((found.range, found.word_start), (12..16, true));
        let found = find_match("keynote", "note").unwrap();
        assert_eq!((found.range, found.word_start), (3..7, false));
        let found = find_match("Ünïcode Ärger", "är").unwrap();
        assert_eq!(&"Ünïcode Ärger"[found.range], "Är");
        assert_eq!(find_match("abc", "abcd"), None);
        // "İ" lowercases to two chars; a query typed with it still finds it.
        let found = find_match("İzmir notes", &"İzmir".to_lowercase()).unwrap();
        assert_eq!(&"İzmir notes"[found.range], "İzmir");
        assert_eq!(find_match("abc", ""), None);
    }

    #[test]
    fn a_search_leaves_out_pinned_apps_whose_window_already_matched() {
        let mut state = state_with_sections(Style::List);
        // Pinned "y" (Why) has window b; pinned "p" (Pee) has none.
        state.push_query("y");
        assert_eq!(entry_list(&mut state), [Entry::Window(1)]);
        state.pop_query();
        state.push_query("e");
        assert!(entry_list(&mut state).contains(&Entry::Pinned(1)));
        state.pop_query();
        assert!(
            entry_list(&mut state).contains(&Entry::Pinned(0)),
            "without a search both show"
        );
    }

    #[test]
    fn every_style_keeps_items_and_toolbar_inside_the_window() {
        let windows = many(30);
        for style in Style::ALL {
            let mut state = state_with(&refs(&windows));
            for id in 0..4 {
                state.remove_item(100 + id);
            }
            for n in 0..4 {
                state.add_item(100 + n);
                state.update_item_app_id(100 + n, format!("closing{n}"));
                state.remove_item(100 + n);
            }
            state.set_pinned(
                (0..3)
                    .map(|n| PinnedApp::new(format!("pin{n}"), format!("Pinned {n}")))
                    .collect(),
            );
            state.set_style_override(Some(style));
            state.set_monitor_width(2560);
            state.reset_selected_item();
            for _ in 0..20 {
                state.select_next_item();
            }
            check_inside(&mut state, style);
            // And with the selection on the last entry of every kind.
            for _ in 0..40 {
                state.select_adjacent(true);
                check_inside(&mut state, style);
            }
        }
    }

    #[test]
    fn the_toolbar_lists_every_layout_then_the_gear() {
        let layouts: Vec<Style> = ToolbarButton::ALL
            .iter()
            .filter_map(|button| match button {
                ToolbarButton::Style(style) => Some(*style),
                ToolbarButton::Settings => None,
            })
            .collect();
        assert_eq!(layouts, Style::ALL);
        assert_eq!(ToolbarButton::ALL.last(), Some(&ToolbarButton::Settings));
    }

    #[test]
    fn the_gear_asks_for_settings_and_a_layout_button_asks_for_its_style() {
        assert_eq!(
            ToolbarButton::Settings.click_action(false),
            Some(ToolbarAction::OpenSettings)
        );
        // The gear is never "active", so it responds even when the flag is set.
        assert_eq!(
            ToolbarButton::Settings.click_action(true),
            Some(ToolbarAction::OpenSettings)
        );
        assert_eq!(
            ToolbarButton::Style(Style::Fan).click_action(false),
            Some(ToolbarAction::ChooseStyle(Style::Fan))
        );
        assert_eq!(ToolbarButton::Style(Style::Fan).click_action(true), None);
    }

    #[test]
    fn the_toolbar_fits_the_narrowest_window_with_the_widest_padding() {
        for style in Style::ALL {
            let mut state = state_with(&[("only", "app")]);
            let mut config = Config::default();
            config.window.padding = 100;
            config.window.max_width = 1;
            state.update_from_config(&config);
            state.set_style_override(Some(style));
            state.set_monitor_width(1280);
            check_inside(&mut state, style);
        }
    }

    fn check_inside(state: &mut GuiState, style: Style) {
        let layout = state.calculate_layout();
        let window = Rect::from_min_size(
            Pos2::ZERO,
            Vec2::new(
                layout.computed.window_width as f32,
                layout.computed.window_height as f32,
            ),
        );
        for rect in layout.computed.item_rects.iter().filter(|r| r.is_positive()) {
            assert!(window.contains_rect(*rect), "{style:?}: {rect:?} outside {window:?}");
        }
        assert_eq!(
            layout.computed.toolbar_rects.last().map(|(button, _)| *button),
            Some(ToolbarButton::Settings),
            "{style:?}: the gear is the last toolbar button"
        );
        for (_, rect) in &layout.computed.toolbar_rects {
            assert!(
                window.contains_rect(*rect),
                "{style:?}: toolbar {rect:?} outside {window:?}"
            );
            if let Some(search) = layout.computed.search_rect {
                assert!(!search.intersects(*rect), "{style:?}: toolbar overlaps search");
            }
        }
        let buttons = &layout.computed.toolbar_rects;
        for (i, (a, ra)) in buttons.iter().enumerate() {
            for (b, rb) in &buttons[i + 1..] {
                assert!(!ra.intersects(*rb), "{style:?}: {a:?} overlaps {b:?}");
            }
        }
        for (pos, _) in &layout.computed.section_labels {
            assert!(window.contains(*pos), "{style:?}: heading {pos:?} outside {window:?}");
        }
        let selected = layout.computed.item_rects[layout.selected_item.unwrap()];
        assert!(selected.is_positive(), "{style:?}: selection scrolled out of view");
    }

    #[test]
    fn rows_wrap_at_max_width() {
        let (rows, longest) = pack_rows(&[100, 100, 100], 250, 10);
        assert_eq!(rows, vec![vec![100, 100], vec![100]]);
        assert_eq!(longest, 210);
    }

    #[test]
    fn percent_width_does_not_wrap_rows_until_the_monitor_width_is_known() {
        let row_ys = |monitor_width| {
            let mut state = state_with(&[("a", "x"), ("b", "y"), ("c", "z"), ("d", "w"), ("e", "v"), ("f", "u")]);
            state.set_style_override(Some(Style::Grid));
            state.layout_params.window_max_width = MaxWidth::Percent(30);
            state.layout_params.min_window_width = 0;
            state.set_monitor_width(monitor_width);
            state.calculate_layout();
            let mut ys: Vec<i32> = state
                .layout_computed
                .item_rects
                .iter()
                .map(|r| r.min.y as i32)
                .collect();
            ys.dedup();
            ys.len()
        };
        assert_eq!(row_ys(0), 1);
        assert!(row_ys(1000) > 1);
    }

    #[test]
    fn select_vertical_moves_between_rows() {
        let mut state = state_with(&[("a", "x"), ("b", "y"), ("c", "z")]);
        state.set_style_override(Some(Style::Grid));
        state.layout_params.window_max_width = MaxWidth::Pixels(400);
        state.layout_params.min_window_width = 0;
        state.reset_selected_item();
        state.calculate_layout();
        let first_row_y = state.layout_computed.item_rects[0].min.y;
        assert!(state.layout_computed.item_rects[2].min.y > first_row_y);
        state.select_vertical(true);
        assert_eq!(state.get_selected_item_id(), Some(2));
        state.select_vertical(true);
        assert_eq!(state.get_selected_item_id(), Some(2));
        state.select_vertical(false);
        assert_ne!(state.get_selected_item_id(), Some(2));
    }

    /// Steps a one-card move at 60 fps and measures it: it must never move
    /// backward or past the target, take no frame step over a quarter of the
    /// distance, look finished (within 5%) by 0.25 s and stop by 0.5 s.
    #[test]
    fn selection_animation_is_smooth_and_settles() {
        let frame = 1.0 / 60.0;
        let mut position = 0.0;
        let mut steps = Vec::new();
        let mut frames = 0;
        let mut looks_done_at = None;
        while position != 1.0 {
            let next = approach(position, 1.0, frame);
            steps.push(next - position);
            position = next;
            frames += 1;
            if position >= 0.95 && looks_done_at.is_none() {
                looks_done_at = Some(frames as f32 * frame);
            }
            assert!(frames < 600, "never settled");
        }
        let looks_done_at = looks_done_at.unwrap();
        assert!(looks_done_at <= 0.25, "95% at {looks_done_at} s");
        assert!(steps.iter().all(|&s| s >= 0.0), "moved backward");
        assert!(position <= 1.0, "overshot");
        let max_step = steps.iter().cloned().fold(0.0, f32::max);
        assert!(max_step < 0.25, "max step {max_step}");
        assert!(frames as f32 * frame < 0.5, "took {} s", frames as f32 * frame);
    }

    /// Steps a one-card carousel move at 60 fps and measures it: no frame
    /// step over a fifth of the distance, one visible overshoot of 2-8% that
    /// does not ring back past 1%, 95% of the way by 0.3 s, at rest by 0.8 s.
    #[test]
    fn carousel_spring_overshoots_once_and_settles() {
        let frame = 1.0 / 60.0;
        let (mut x, mut v) = (0.0f32, 0.0f32);
        let mut path = vec![x];
        while !(x == 1.0 && v == 0.0) {
            (x, v) = spring(x, v, 1.0, frame);
            path.push(x);
            assert!(path.len() < 600, "never settled");
        }
        let settled_at = (path.len() - 1) as f32 * frame;
        let max_step = path.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
        let peak = path.iter().cloned().fold(0.0, f32::max) - 1.0;
        let peak_at = path.iter().position(|&p| p - 1.0 == peak).unwrap();
        let ring = path[peak_at..].iter().map(|&p| 1.0 - p).fold(0.0, f32::max);
        let near = path.iter().position(|&p| p >= 0.95).unwrap() as f32 * frame;
        assert!(max_step < 0.2, "max step {max_step}");
        assert!((0.02..0.08).contains(&peak), "overshoot {peak}");
        assert!(ring < 0.01, "rang back {ring}");
        assert!(near <= 0.3, "95% at {near} s");
        assert!(settled_at < 0.8, "settled at {settled_at} s");
    }

    /// A new target mid-move keeps the card's speed instead of restarting.
    #[test]
    fn carousel_spring_carries_speed_into_a_new_target() {
        let (x, v) = spring(0.0, 0.0, 1.0, 0.05);
        assert!(v > 0.0);
        let (x2, _) = spring(x, v, 2.0, 1.0 / 60.0);
        let (x2_from_rest, _) = spring(x, 0.0, 2.0, 1.0 / 60.0);
        assert!(x2 > x2_from_rest);
    }

    /// The selected carousel card is drawn 15% larger and shrinks to normal
    /// size as it moves one card away; its neighbors stay as visible.
    #[test]
    fn carousel_selected_card_is_larger_and_neighbors_stay_visible() {
        let w = 420.0 * 0.6 * 1.6 + 20.0;
        let half_width = |d: f32| carousel_card(d, 1.0).project(w / 2.0).0 - carousel_card(d, 1.0).project(0.0).0;
        assert!(
            (half_width(0.0) - 1.15 * w / 2.0).abs() < 0.5,
            "selected half width {}",
            half_width(0.0)
        );
        let (_, height_scale) = carousel_card(0.0, 1.0).project(0.0);
        assert!(
            (height_scale - 1.15).abs() < 0.001,
            "selected height scale {height_scale}"
        );
        assert_eq!(carousel_card(1.0, 1.0).grow, 1.0);
        assert_eq!(carousel_card(-2.0, 1.0).grow, 1.0);
        let halfway = carousel_card(0.5, 1.0).grow;
        assert!(halfway > 1.0 && halfway < 1.15, "halfway grow {halfway}");

        // How much of the right neighbor shows past the selected card's edge.
        let center_edge = carousel_card(0.0, 1.0).project(w / 2.0).0;
        let neighbor = carousel_card(1.0, 1.0);
        let neighbor_outer = neighbor.project(w / 2.0).0.max(neighbor.project(-w / 2.0).0);
        let visible = neighbor_outer - center_edge;
        assert!(visible > 0.55 * w, "neighbor shows {visible} of {w}");
    }

    /// A switch after the carousel has been still for a while starts from
    /// where it was: the idle time is not counted as animation time.
    #[test]
    fn carousel_switch_after_idle_starts_smoothly() {
        let windows = many(5);
        let mut state = state_with(&refs(&windows));
        state.set_style_override(Some(Style::Carousel));
        state.reset_selected_item();
        let start = Instant::now();
        let mut now = start;
        while state.tick(now) {
            now += Duration::from_millis(16);
        }
        let from = state.selection_position;

        now += Duration::from_secs(2);
        state.select_next_item();
        state.tick(now);
        let first = (state.selection_position - from).abs();
        state.tick(now + Duration::from_millis(16));
        let second = (state.selection_position - from).abs();
        assert!(first < 0.05, "first frame moved {first}");
        assert!(second < 0.2, "second frame moved {second}");
    }

    #[test]
    fn grid_jumps_on_wrap_but_carousel_animates() {
        let windows = many(8);

        let mut grid = state_with(&refs(&windows));
        grid.set_style_override(Some(Style::Grid));
        grid.reset_selected_item();
        grid.select_previous_item();
        grid.select_previous_item();
        assert_eq!(grid.selection_position, 7.0);

        let mut carousel = state_with(&refs(&windows));
        carousel.set_style_override(Some(Style::Carousel));
        carousel.reset_selected_item();
        carousel.select_previous_item();
        carousel.select_previous_item();
        assert_eq!(carousel.selection_position, 1.0);
        let start = Instant::now();
        carousel.tick(start);
        assert!(carousel.tick(start + Duration::from_millis(16)));
        assert!(carousel.selection_position > 1.0 && carousel.selection_position < 7.0);
    }

    #[test]
    fn opening_animation_finishes() {
        let mut state = state_with(&[("a", "x"), ("b", "y")]);
        state.reset_selected_item();
        let start = Instant::now();
        state.tick(start);
        assert!(state.is_animating());
        assert!(!state.tick(start + Duration::from_millis(200)));
    }

    fn title_ids(state: &GuiState) -> Vec<String> {
        state.closed().iter().map(|c| c.title().to_owned()).collect()
    }

    #[test]
    fn closed_windows_keep_the_five_newest_first() {
        let mut state = state_with(&[
            ("w0", "a0"),
            ("w1", "a1"),
            ("w2", "a2"),
            ("w3", "a3"),
            ("w4", "a4"),
            ("w5", "a5"),
            ("w6", "a6"),
        ]);
        for id in 0..7 {
            state.remove_item(id);
        }
        assert_eq!(title_ids(&state), ["w6", "w5", "w4", "w3", "w2"]);
        assert_eq!(state.closed()[0].app_id(), "a6");
    }

    #[test]
    fn a_window_closed_without_an_app_id_is_not_remembered() {
        let mut state = state_with(&[("anon", "")]);
        state.remove_item(0);
        assert!(state.closed().is_empty());
    }

    #[test]
    fn a_reopened_window_leaves_the_closed_list() {
        let mut state = state_with(&[("notes", "editor"), ("other", "editor"), ("keep", "term")]);
        state.remove_item(0);
        state.remove_item(1);
        state.remove_item(2);
        assert_eq!(title_ids(&state), ["keep", "other", "notes"]);

        // Title arrives before the app id, as it can on the wire.
        state.add_item(10);
        state.update_item_title(10, "notes".to_string());
        assert_eq!(state.closed().len(), 3, "title alone is not a match");
        state.update_item_app_id(10, "editor".to_string());
        assert_eq!(title_ids(&state), ["keep", "other"]);

        // Same title under another app is a different window.
        state.add_item(11);
        state.update_item_app_id(11, "browser".to_string());
        state.update_item_title(11, "keep".to_string());
        assert_eq!(title_ids(&state), ["keep", "other"]);
    }

    #[test]
    fn closing_the_same_window_twice_lists_it_once() {
        let mut state = state_with(&[("notes", "editor"), ("notes", "editor")]);
        state.remove_item(0);
        state.remove_item(1);
        assert_eq!(title_ids(&state), ["notes"]);
    }

    #[test]
    fn display_order_is_pinned_then_windows_then_closed() {
        let mut state = state_with_sections(Style::Grid);
        assert_eq!(
            entry_list(&mut state),
            [
                Entry::Pinned(0),
                Entry::Pinned(1),
                Entry::Window(0),
                Entry::Window(1),
                Entry::Window(2),
                Entry::Closed(0),
                Entry::Closed(1)
            ]
        );
    }

    #[test]
    fn switching_to_a_windows_only_style_moves_a_closed_selection_to_the_nearest_window() {
        for style in [Style::Strip, Style::Carousel, Style::Fan] {
            let mut state = state_with_sections(Style::Grid);
            state.select_index(6);
            state.selection_position = 6.0;
            assert_eq!(state.selected_entry(), Some(Entry::Closed(1)));

            state.set_style_override(Some(style));

            assert_eq!(state.selected_entry(), Some(Entry::Window(2)), "{style:?}");
            assert_eq!(
                state.selection_position, 2.0,
                "{style:?}: the animated position follows the selection"
            );
        }
    }

    #[test]
    fn switching_to_a_windows_only_style_keeps_a_selected_window() {
        let mut state = state_with_sections(Style::Grid);
        state.select_index(3);
        assert_eq!(state.selected_entry(), Some(Entry::Window(1)));
        state.selection_position = 3.0;

        state.set_style_override(Some(Style::Strip));

        assert_eq!(state.selected_entry(), Some(Entry::Window(1)));
        assert_eq!(state.selection_position, 1.0);
    }

    #[test]
    fn strip_carousel_and_fan_show_windows_only() {
        for style in [Style::Strip, Style::Carousel, Style::Fan] {
            let mut state = state_with_sections(style);
            assert_eq!(
                entry_list(&mut state),
                [Entry::Window(0), Entry::Window(1), Entry::Window(2)],
                "{style:?}"
            );
        }
    }

    #[test]
    fn tab_cycles_open_windows_only() {
        for style in [Style::Grid, Style::Icons, Style::List] {
            let mut state = state_with_sections(style);
            state.reset_selected_item();
            let mut seen = vec![state.get_selected_item_id()];
            for _ in 0..4 {
                state.select_next_item();
                seen.push(state.get_selected_item_id());
            }
            assert_eq!(seen, [Some(1), Some(2), Some(0), Some(1), Some(2)], "{style:?}");
            for _ in 0..4 {
                state.select_previous_item();
                assert!(state.get_selected_item_id().is_some(), "{style:?}");
            }
            assert_eq!(state.get_selected_item_id(), Some(1), "{style:?}");
        }
    }

    /// Pinned [y, p], windows 0 1 2, closed [gone2, gone1]; selects window 2.
    fn sections_with_last_window_selected() -> GuiState {
        let mut state = state_with_sections(Style::Grid);
        state.select_index(4);
        assert_eq!(state.get_selected_item_id(), Some(2));
        state
    }

    #[test]
    fn closing_another_window_keeps_the_selection() {
        let mut state = sections_with_last_window_selected();
        state.remove_item(0);
        assert_eq!(state.get_selected_item_id(), Some(2));
    }

    #[test]
    fn closing_the_selected_window_moves_to_a_window_not_the_closed_section() {
        let mut state = sections_with_last_window_selected();
        state.remove_item(2);
        assert_eq!(state.get_selected_item_id(), Some(1));
    }

    #[test]
    fn opening_and_reopening_windows_keeps_the_selected_closed_entry() {
        let mut state = state_with_sections(Style::Grid);
        state.select_index(6);
        assert_eq!(state.selected_entry(), Some(Entry::Closed(1)));
        state.add_item(9);
        assert_eq!(state.selected_entry(), Some(Entry::Closed(1)));
        state.update_item_title(9, "gone2".into());
        state.update_item_app_id(9, "g2".into());
        assert_eq!(state.selected_entry(), Some(Entry::Closed(0)));
        assert_eq!(state.closed()[0].title, "gone1");
    }

    #[test]
    fn changing_the_pinned_list_keeps_the_selected_pinned_app() {
        let mut state = state_with_sections(Style::Grid);
        state.select_index(1);
        assert_eq!(state.selected_entry(), Some(Entry::Pinned(1)));
        state.set_pinned(vec![
            PinnedApp::new("new", "New"),
            PinnedApp::new("y", "Why"),
            PinnedApp::new("p", "Pee"),
        ]);
        assert_eq!(state.selected_entry(), Some(Entry::Pinned(2)));
    }

    #[test]
    fn opening_selects_the_previous_window_even_with_sections() {
        let mut state = state_with_sections(Style::Grid);
        state.reset_selected_item();
        assert_eq!(state.selected_entry(), Some(Entry::Window(1)));
        assert_eq!(state.get_selected_item_id(), Some(1));
        assert_eq!(state.get_numbered_item_id(1), Some(0));
        assert_eq!(state.get_numbered_item_id(3), Some(2));
        assert_eq!(state.get_numbered_item_id(4), None);
    }

    #[test]
    fn arrows_walk_into_pinned_and_closed_entries() {
        let mut state = state_with_sections(Style::Grid);
        state.reset_selected_item();
        state.select_adjacent(true);
        state.select_adjacent(true);
        assert_eq!(state.selected_entry(), Some(Entry::Closed(0)));
        assert_eq!(state.selected_activation(), Some(Activation::Launch("g2".into())));
        state.select_adjacent(false);
        state.select_adjacent(false);
        state.select_adjacent(false);
        state.select_adjacent(false);
        assert_eq!(state.selected_entry(), Some(Entry::Pinned(1)));
        assert_eq!(state.selected_activation(), Some(Activation::Launch("p".into())));
    }

    #[test]
    fn tab_from_a_pinned_or_closed_entry_returns_to_the_windows() {
        let mut state = state_with_sections(Style::Grid);
        state.reset_selected_item();
        state.select_adjacent(false);
        state.select_adjacent(false);
        assert_eq!(state.selected_entry(), Some(Entry::Pinned(1)));
        state.select_next_item();
        assert_eq!(state.selected_entry(), Some(Entry::Window(0)));
        state.select_adjacent(false);
        state.select_previous_item();
        assert_eq!(state.selected_entry(), Some(Entry::Window(2)));
    }

    #[test]
    fn grid_arrows_down_reach_the_closed_row() {
        let mut state = state_with_sections(Style::Grid);
        state.reset_selected_item();
        state.calculate_layout();
        for _ in 0..3 {
            state.select_vertical(true);
            state.calculate_layout();
        }
        assert!(
            matches!(state.selected_entry(), Some(Entry::Closed(_))),
            "{:?}",
            state.selected_entry()
        );
        state.select_vertical(false);
        assert!(matches!(
            state.selected_entry(),
            Some(Entry::Window(_) | Entry::Pinned(_))
        ));
    }

    #[test]
    fn sections_stack_pinned_windows_closed_down_the_grid() {
        let mut state = state_with_sections(Style::Grid);
        let layout = state.calculate_layout();
        let labels: Vec<Section> = layout.computed.section_labels.iter().map(|(_, s)| *s).collect();
        assert_eq!(labels, [Section::Pinned, Section::Windows, Section::Closed]);
        let ys: Vec<f32> = layout.computed.section_labels.iter().map(|(p, _)| p.y).collect();
        assert!(ys[0] < ys[1] && ys[1] < ys[2], "{ys:?}");
        let rects = &layout.computed.item_rects;
        assert!(rects[0].max.y <= rects[2].min.y, "pinned above windows");
        assert!(rects[4].max.y <= rects[5].min.y, "windows above closed");
    }

    #[test]
    fn search_ranks_open_windows_then_pinned_then_closed() {
        let mut state = state_with(&[("Calc notes", "editor"), ("Files", "files"), ("old calc", "gone")]);
        state.remove_item(2);
        state.set_pinned(vec![
            PinnedApp::new("org.gnome.Calculator", "Calculator"),
            PinnedApp::new("f", "Files"),
        ]);
        state.set_style_override(Some(Style::Grid));
        state.push_query("CALC");
        assert_eq!(
            entry_list(&mut state),
            [Entry::Window(0), Entry::Pinned(0), Entry::Closed(0)]
        );
        assert_eq!(
            state.selected_entry(),
            Some(Entry::Window(0)),
            "best match is the open window"
        );
    }

    #[test]
    fn search_with_only_pinned_matches_selects_the_pinned_app() {
        let mut state = state_with(&[("Files", "files")]);
        state.set_pinned(vec![PinnedApp::new("org.gnome.Calculator", "Calculator")]);
        state.set_style_override(Some(Style::List));
        state.push_query("calc");
        assert_eq!(state.selected_entry(), Some(Entry::Pinned(0)));
        assert_eq!(
            state.selected_activation(),
            Some(Activation::Launch("org.gnome.Calculator".to_string()))
        );
        state.pop_query();
        state.pop_query();
        state.pop_query();
        state.pop_query();
        assert_eq!(
            state.selected_entry(),
            Some(Entry::Window(0)),
            "empty search selects the first window"
        );
    }

    #[test]
    fn pinned_app_with_an_open_window_switches_to_its_latest_window() {
        let mut state = state_with(&[("one", "calc"), ("two", "calc"), ("other", "term")]);
        state.set_pinned(vec![PinnedApp::new("CALC", "Calculator")]);
        state.set_style_override(Some(Style::Grid));
        state.signal_item_activation(1);
        assert_eq!(state.activation_at(0), Some(Activation::Window(1)));
        state.signal_item_activation(0);
        assert_eq!(state.activation_at(0), Some(Activation::Window(0)));
    }

    #[test]
    fn pinned_app_without_a_window_asks_to_launch() {
        let mut state = state_with(&[("other", "term")]);
        state.set_pinned(vec![PinnedApp::new("org.gnome.Calculator", "Calculator")]);
        state.set_style_override(Some(Style::Grid));
        assert_eq!(
            state.activation_at(0),
            Some(Activation::Launch("org.gnome.Calculator".to_string()))
        );
        assert_eq!(state.activation_at(1), Some(Activation::Window(0)));
        assert_eq!(state.activation_at(2), None);
    }

    #[test]
    fn a_closed_window_asks_to_launch_its_app() {
        let mut state = state_with(&[("notes", "editor")]);
        state.set_style_override(Some(Style::Icons));
        state.remove_item(0);
        assert_eq!(state.activation_at(0), Some(Activation::Launch("editor".to_string())));
    }

    #[test]
    fn number_badges_count_windows_only() {
        let mut state = state_with_sections(Style::Grid);
        let layout = state.calculate_layout();
        let badges: Vec<Option<usize>> = (0..layout.entries.len()).map(|p| layout.number_badge(p)).collect();
        assert_eq!(badges, [None, None, Some(1), Some(2), Some(3), None, None]);
    }

    #[test]
    fn list_scrolls_to_a_selection_in_the_closed_section() {
        let windows = many(14);
        let mut state = state_with(&refs(&windows));
        for id in [12, 13] {
            state.remove_item(id);
        }
        state.set_style_override(Some(Style::List));
        state.reset_selected_item();
        for _ in 0..12 {
            state.select_adjacent(true);
        }
        assert!(matches!(state.selected_entry(), Some(Entry::Closed(_))));
        let layout = state.calculate_layout();
        assert!(layout.computed.item_rects[layout.selected_item.unwrap()].is_positive());
        assert!(
            layout
                .computed
                .section_labels
                .iter()
                .any(|(_, s)| *s == Section::Closed)
        );
    }

    #[test]
    fn a_style_change_keeps_the_selected_window() {
        let mut state = state_with_sections(Style::Grid);
        state.reset_selected_item();
        state.set_style_override(Some(Style::Strip));
        assert_eq!(state.get_selected_item_id(), Some(1));
        state.set_style_override(Some(Style::List));
        assert_eq!(state.get_selected_item_id(), Some(1));
    }

    #[test]
    fn preview_capture_size_keeps_aspect_within_limits() {
        let state = GuiState::default();
        assert_eq!(state.calculate_preview_size((1920, 1080)), (640, PREVIEW_HEIGHT));
        assert_eq!(
            state.calculate_preview_size((5000, 500)),
            (PREVIEW_HEIGHT * 12 / 5, PREVIEW_HEIGHT)
        );
        assert_eq!(
            state.calculate_preview_size((300, 2000)),
            (PREVIEW_HEIGHT / 2, PREVIEW_HEIGHT)
        );
    }

    fn ids_for(state: &mut GuiState, query: &str) -> Vec<u32> {
        state.push_query(query);
        (1..=9).map_while(|n| state.get_numbered_item_id(n)).collect()
    }

    #[test]
    fn word_prefix_beats_a_more_recent_substring_match() {
        // Item 1 is the most recent and contains "term" mid-word.
        let mut state = state_with(&[("Terminal", "a"), ("Determined", "b")]);
        state.signal_item_activation(1);
        assert_eq!(ids_for(&mut state, "term"), vec![0, 1]);
        assert_eq!(state.get_selected_item_id(), Some(0));
    }

    #[test]
    fn pinned_apps_closed_windows_and_open_windows_match_a_query_the_same_way() {
        // A capital sigma at the end of a word lowercases to a different letter
        // as a whole string than as a single character; one rule must decide.
        let mut state = state_with(&[("ΟΔΟΣ", "street"), ("ΟΔΟΣ 2", "gone")]);
        state.remove_item(1);
        state.set_pinned(vec![PinnedApp::new("maps", "ΟΔΟΣ")]);
        state.set_style_override(Some(Style::Grid));
        state.push_query("οδοσ");
        assert_eq!(
            entry_list(&mut state),
            [Entry::Window(0), Entry::Pinned(0), Entry::Closed(0)]
        );
    }

    #[test]
    fn matches_within_a_rank_keep_recency_order() {
        let mut state = state_with(&[("fox one", "a"), ("fox two", "b"), ("xfox", "c"), ("yfox", "d")]);
        state.signal_item_activation(3);
        state.signal_item_activation(2);
        state.signal_item_activation(0);
        // Recency: 0, 2, 3, 1. Prefix matches 0, 1 come first, then 2, 3.
        assert_eq!(ids_for(&mut state, "fox"), vec![0, 1, 2, 3]);
    }

    #[test]
    fn words_split_on_punctuation() {
        let mut state = state_with(&[
            ("zzfoo", "a"),
            ("page | Foo", "b"),
            ("x-foo", "c"),
            ("a.foo", "d"),
            ("a \u{2014}foo", "e"),
        ]);
        assert_eq!(ids_for(&mut state, "foo"), vec![1, 2, 3, 4, 0]);
    }

    #[test]
    fn app_id_word_prefix_counts() {
        let mut state = state_with(&[("xxcode", "a"), ("Notes", "org.vscode.Code")]);
        // Item 1 is a prefix match through its app ID; item 0 is mid-word only.
        assert_eq!(ids_for(&mut state, "code"), vec![1, 0]);
    }

    #[test]
    fn empty_query_keeps_recency_order() {
        let mut state = state_with(&[("a", "x"), ("b", "y"), ("c", "z")]);
        state.signal_item_activation(2);
        assert_eq!(ids_for(&mut state, ""), vec![2, 0, 1]);
    }

    fn app_state() -> GuiState {
        // Display order: 0 kitty, 1 brave, 2 kitty, 3 brave, 4 kitty, 5 code.
        let mut state = state_with(&[
            ("k1", "kitty"),
            ("b1", "brave"),
            ("k2", "kitty"),
            ("b2", "brave"),
            ("k3", "kitty"),
            ("c1", "code"),
        ]);
        state.reset_selected_item();
        state
    }

    fn select_id(state: &mut GuiState, id: u32) {
        state.reset_selected_item();
        for _ in 0..10 {
            if state.get_selected_item_id() == Some(id) {
                return;
            }
            state.select_next_item();
        }
        panic!("item {id} not reachable");
    }

    #[test]
    fn same_app_cycling_skips_other_apps_and_wraps() {
        let mut state = app_state();
        select_id(&mut state, 0);
        state.select_same_app(false);
        assert_eq!(state.get_selected_item_id(), Some(2));
        state.select_same_app(false);
        assert_eq!(state.get_selected_item_id(), Some(4));
        state.select_same_app(false);
        assert_eq!(state.get_selected_item_id(), Some(0));
    }

    #[test]
    fn same_app_cycling_ignores_case_and_skips_windows_without_an_app_id() {
        let mut state = state_with(&[("a", ""), ("b", "Kitty"), ("c", ""), ("d", "kitty")]);
        state.reset_selected_item();
        state.select_index(0);
        state.select_same_app(false);
        assert_eq!(state.get_selected_item_id(), Some(0));
        state.select_index(1);
        state.select_same_app(false);
        assert_eq!(state.get_selected_item_id(), Some(3));
    }

    #[test]
    fn windows_of_the_selected_app_are_marked_whatever_the_id_case() {
        let mut state = state_with(&[("a", "Kitty"), ("b", "brave"), ("c", "kitty"), ("d", "")]);
        state.reset_selected_item();
        select_id(&mut state, 0);
        let layout = state.calculate_layout();
        let marked: Vec<&str> = (0..4)
            .filter(|&p| layout.is_same_app_as_selection(p))
            .map(|p| layout.window(p).unwrap().get_title())
            .collect();
        assert_eq!(marked.len(), 2);
        assert!(marked.contains(&"a") && marked.contains(&"c"), "{marked:?}");
    }

    #[test]
    fn same_app_cycling_backwards_wraps() {
        let mut state = app_state();
        select_id(&mut state, 0);
        state.select_same_app(true);
        assert_eq!(state.get_selected_item_id(), Some(4));
        state.select_same_app(true);
        assert_eq!(state.get_selected_item_id(), Some(2));
    }

    #[test]
    fn same_app_cycling_with_one_window_stays_put() {
        let mut state = app_state();
        select_id(&mut state, 5);
        state.select_same_app(false);
        assert_eq!(state.get_selected_item_id(), Some(5));
        state.select_same_app(true);
        assert_eq!(state.get_selected_item_id(), Some(5));
    }

    #[test]
    fn same_app_cycling_leaves_the_query_alone() {
        let mut state = app_state();
        state.push_query("k");
        assert_eq!(state.get_selected_item_id(), Some(0));
        state.select_same_app(false);
        assert_eq!(state.query(), "k");
        assert_eq!(state.get_selected_item_id(), Some(2));
    }

    #[test]
    fn same_app_cycling_only_sees_windows_matching_the_search() {
        let mut state = app_state();
        state.push_query("k2");
        // Only k2 matches; no other kitty window is visible.
        state.select_same_app(false);
        assert_eq!(state.get_selected_item_id(), Some(2));
    }
}
