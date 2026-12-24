use std::time::Instant;

use egui::{ColorImage, Pos2, Rect, TextureHandle, TextureOptions, Vec2};

use crate::{
    config_worker::{Config, MaxWidth},
    ipc::Style,
};

/// Thumbnails are kept at this height and scaled down when drawn, so every
/// style (small grid cards, the large carousel card) uses the same capture.
pub const PREVIEW_HEIGHT: u32 = 360;
const DEFAULT_ASPECT: f32 = 1.6;

mod cards;
mod entries;
mod layout;
mod lists;
mod motion;
mod params;
mod search;
mod selection;
#[cfg(test)]
mod test_support;

pub use cards::*;
pub use entries::*;
pub use motion::*;
pub use params::*;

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
    /// A frame of the current move came late.
    late_move: bool,
    layout_params: LayoutParams,
    layout_computed: LayoutComputed,
}
