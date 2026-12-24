use std::{fmt::Debug, time::Instant};

use crate::{
    config_worker::Config,
    draw::{Fill, Grid, warped_outline, warped_rounded_rect},
    gui_state::{
        Activation, ClosedWindow, Entry, FanCard, GuiState, Item, LayoutResult, PinnedApp, Section, ToolbarAction,
        ToolbarButton, carousel_card, fan_card, find_match, metrics, same_app, stage_focus_offset,
    },
    icon_helper::{IconHelper, IconWorker},
    image_resizer::ImageResizer,
    ipc::Style,
    theme::{self, Palette},
};
use egui::{
    Align, Align2, ClippedPrimitive, Color32, ColorImage, Context, CornerRadius, CursorIcon, Event, FontFamily, FontId,
    FullOutput, Id, Image, Painter, Pos2, RawInput, Rect, Sense, Shadow, Shape, Stroke, StrokeKind, TextureHandle,
    TexturesDelta, Ui, Vec2,
    ahash::{HashMap, HashMapExt},
    epaint::TextShape,
    pos2,
    text::{LayoutJob, LayoutSection, TextFormat, TextWrapping},
};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};

mod chrome;
mod flat;
mod helpers;
mod stage;

use chrome::*;
use flat::*;
use helpers::*;
use stage::*;

pub enum GuiEvent {
    /// An entry was chosen by click, number key or Enter.
    Activate(Activation),
    CloseClicked(u32),
    StyleChosen(Style),
    /// The toolbar's gear: open the settings window.
    SettingsClicked,
    Dismissed,
}

impl From<ToolbarAction> for GuiEvent {
    fn from(action: ToolbarAction) -> Self {
        match action {
            ToolbarAction::ChooseStyle(style) => GuiEvent::StyleChosen(style),
            ToolbarAction::OpenSettings => GuiEvent::SettingsClicked,
        }
    }
}

pub struct Gui {
    egui_ctx: Context,

    state: GuiState,
    cursor_icon: CursorIcon,
    /// Scale every egui frame is laid out at, so frames built for input handling
    /// never flip the font atlas between scales.
    pixels_per_point: f32,
    /// Texture changes from frames whose paint output was discarded; the renderer
    /// needs them all or its copy of the atlas drifts.
    pending_textures: TexturesDelta,
    icons: HashMap<String, TextureHandle>,
    palette: Palette,
    font_family: Option<String>,

    icon_resizer: ImageResizer<String>,
    icon_worker: IconWorker,

    event_tx: UnboundedSender<GuiEvent>,
    event_rx: UnboundedReceiver<GuiEvent>,
}

impl Debug for Gui {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Gui").finish()
    }
}

/// Icons are decoded once at this size and scaled down per style.
const ICON_TEXTURE_SIZE: u32 = 128;

impl Gui {
    pub fn new(config: &Config) -> Self {
        let (event_tx, event_rx) = mpsc::unbounded_channel();
        let context = Context::default();
        let font_family = theme::interface_font();
        theme::install_system_font(&context, font_family.as_deref());

        let mut gui = Self {
            egui_ctx: context,
            state: Default::default(),
            cursor_icon: CursorIcon::Default,
            pixels_per_point: 1.0,
            pending_textures: TexturesDelta::default(),
            icons: HashMap::new(),
            palette: Palette::load(),
            font_family,
            icon_resizer: ImageResizer::new(),
            icon_worker: IconWorker::new(),
            event_rx,
            event_tx,
        };
        gui.update_from_config(config);
        gui.state
            .set_theme_radii(gui.palette.window_radius, gui.palette.item_radius);
        gui
    }

    /// Rereads the COSMIC theme (colors, radii, font); the next frame draws with it.
    pub fn reload_palette(&mut self) {
        self.palette = Palette::load();
        self.state
            .set_theme_radii(self.palette.window_radius, self.palette.item_radius);
        let font_family = theme::interface_font();
        if font_family != self.font_family {
            theme::install_system_font(&self.egui_ctx, font_family.as_deref());
            self.font_family = font_family;
        }
    }

    /// Picks up icons that changed on disk since they were loaded.
    pub fn refresh_icons(&mut self) {
        self.icon_worker.refresh();
    }

    pub fn update_from_config(&mut self, config: &Config) {
        self.state.update_from_config(config);
        let pinned = config
            .pinned
            .iter()
            .map(|app_id| {
                if !self.icons.contains_key(app_id) {
                    self.icon_worker.get_icon(app_id);
                }
                PinnedApp::new(app_id, IconHelper::app_name(app_id))
            })
            .collect();
        self.state.set_pinned(pinned);
    }

    pub async fn recv(&mut self) -> Option<GuiEvent> {
        loop {
            tokio::select! {
                Some(event) = self.event_rx.recv() => return event.into(),
                Some((app_id, icon_image)) = self.icon_worker.recv() => {
                    let size = ICON_TEXTURE_SIZE;
                    self.icon_resizer.resize_image(app_id, icon_image, (size, size));
                }
                Some((app_id, icon_image)) = self.icon_resizer.recv() => {
                    let image_size = [icon_image.width() as usize, icon_image.height() as usize];
                    let color_image = ColorImage::from_rgba_unmultiplied(image_size, icon_image.buffer());
                    let options = egui::TextureOptions {
                        mipmap_mode: Some(egui::TextureFilter::Linear),
                        ..egui::TextureOptions::LINEAR
                    };
                    let texture_handle = self.egui_ctx.load_texture(&app_id, color_image, options);
                    self.icons.insert(app_id, texture_handle);
                    self.state.mark_dirty();
                }
            };
        }
    }

    pub fn add_item(&mut self, id: u32) {
        self.state.add_item(id);
    }

    pub fn update_item_title(&mut self, id: u32, new_title: String) {
        self.state.update_item_title(id, new_title);
    }
    pub fn update_item_app_id(&mut self, id: u32, new_app_id: String) {
        if !self.icons.contains_key(&new_app_id) {
            self.icon_worker.get_icon(&new_app_id);
        }
        self.state.update_item_app_id(id, new_app_id);
    }
    pub fn signal_item_activation(&mut self, id: u32) {
        self.state.signal_item_activation(id);
    }
    pub fn remove_item(&mut self, id: u32) {
        self.state.remove_item(id);
    }
    pub fn get_first_item_id(&self) -> Option<u32> {
        self.state.get_first_item_id()
    }
    pub fn update_item_preview(&mut self, id: u32, preview_rgb: &[u8], preview_width: u32) {
        self.state.update_item_preview(
            id,
            (preview_rgb, preview_width as usize),
            |name, color_image, options| self.egui_ctx.load_texture(name, color_image, options),
        );
    }

    pub fn hold(&mut self) {
        self.state.hold();
    }

    pub fn reveal(&mut self) {
        self.state.reveal(Instant::now());
    }

    pub fn is_held(&self) -> bool {
        self.state.is_held()
    }

    pub fn reset_selected_item(&mut self) {
        self.state.reset_selected_item();
    }

    /// What choosing the selected entry does.
    pub fn selected_activation(&self) -> Option<Activation> {
        self.state.selected_activation()
    }

    pub fn item_preview_size(&self, id: u32) -> Option<[usize; 2]> {
        self.state.item_preview_size(id)
    }

    pub fn calculate_preview_size(&self, current_size: (u32, u32)) -> (u32, u32) {
        self.state.calculate_preview_size(current_size)
    }

    pub fn select_previous_item(&mut self) {
        self.state.select_previous_item()
    }

    pub fn select_next_item(&mut self) {
        self.state.select_next_item()
    }

    pub fn set_style_override(&mut self, style: Option<Style>) {
        self.state.set_style_override(style);
    }

    /// How far the opening fade is, 0 (transparent) to 1.
    pub fn open_progress(&self) -> f32 {
        self.state.open_progress()
    }

    /// Where the moving selection is, in entries.
    pub fn selection_position(&self) -> f32 {
        self.state.selection_position()
    }

    /// The windows, the ones closest to the selection first.
    pub fn windows_by_distance(&self) -> Vec<u32> {
        self.state.windows_by_distance()
    }

    pub fn is_animating(&self) -> bool {
        self.state.is_animating()
    }

    pub fn corner_radius(&self) -> f32 {
        self.state.get_params().window_corner_radius
    }

    pub fn blur(&self) -> bool {
        self.state.get_params().blur
    }

    pub fn handle_events(&mut self, events: Vec<Event>) {
        let style = self.state.style();
        for event in &events {
            match event {
                Event::Text(text) => {
                    // With an empty search, 1-9 jump straight to the numbered window.
                    if self.state.query().is_empty()
                        && let Some(number) = text.parse::<usize>().ok().filter(|n| (1..=9).contains(n))
                    {
                        if let Some(id) = self.state.get_numbered_item_id(number) {
                            self.event_tx.send(GuiEvent::Activate(Activation::Window(id))).unwrap();
                        }
                        continue;
                    }
                    self.state.push_query(text);
                }
                Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => match key {
                    egui::Key::Tab if modifiers.shift => self.state.select_previous_item(),
                    egui::Key::Tab => self.state.select_next_item(),
                    egui::Key::ArrowRight => self.state.select_adjacent(true),
                    egui::Key::ArrowLeft => self.state.select_adjacent(false),
                    egui::Key::ArrowDown if style == Style::List => self.state.select_adjacent(true),
                    egui::Key::ArrowUp if style == Style::List => self.state.select_adjacent(false),
                    egui::Key::ArrowDown => self.state.select_vertical(true),
                    egui::Key::ArrowUp => self.state.select_vertical(false),
                    egui::Key::Backtick => self.state.select_same_app(modifiers.shift),
                    egui::Key::Backspace => self.state.pop_query(),
                    egui::Key::Enter => {
                        if let Some(activation) = self.state.selected_activation() {
                            self.event_tx.send(GuiEvent::Activate(activation)).unwrap();
                        }
                    }
                    egui::Key::Escape => self.event_tx.send(GuiEvent::Dismissed).unwrap(),
                    _ => (),
                },
                _ => (),
            }
        }

        let raw_input = RawInput {
            events,
            focused: true,
            ..Default::default()
        };
        self.build_ui(raw_input);
    }

    /// Window width and height, and the height its top edge is placed for.
    pub fn get_window_dimensions(&mut self) -> (u32, u32, u32) {
        let layout = self.state.calculate_layout();
        let c = layout.computed;
        (c.window_width, c.window_height, c.full_height)
    }

    pub fn set_monitor_width(&mut self, width: u32) {
        self.state.set_monitor_width(width);
    }

    fn build_ui(&mut self, mut raw_input: RawInput) -> FullOutput {
        raw_input.viewports.insert(
            egui::ViewportId::ROOT,
            egui::ViewportInfo {
                native_pixels_per_point: Some(self.pixels_per_point),
                ..Default::default()
            },
        );
        let layout = self.state.calculate_layout();
        let palette = self.palette;
        let ctx = DrawCtx {
            icons: &self.icons,
            events: &self.event_tx,
            palette,
            now: Instant::now(),
        };
        let mut pointer = PointerState::default();

        let mut full_output = self.egui_ctx.run_ui(raw_input, |ui| {
            ui.multiply_opacity(ease_out_cubic(layout.open_progress));
            let painter = ui.painter().clone();
            let p = layout.params;
            let window_rect = Rect::from_min_size(
                Pos2::ZERO,
                Vec2::new(
                    layout.computed.window_width as f32,
                    layout.computed.window_height as f32,
                ),
            );
            painter.rect(
                window_rect.shrink(0.5),
                p.window_corner_radius,
                palette.panel,
                Stroke::new(1.0, palette.panel_border),
                StrokeKind::Inside,
            );

            draw_toolbar(ui, &painter, &layout, &ctx, &mut pointer);
            if let Some(search) = layout.computed.search_rect {
                draw_search(&painter, search, layout.query, palette);
            }
            for &(pos, section) in &layout.computed.section_labels {
                let (label, font, color) = match (section, layout.computed.style) {
                    (Section::Pinned, Style::List) => ("Pinned", bold(14.0), palette.text_dim),
                    (Section::Closed, Style::List) => ("Recently closed", bold(14.0), palette.text_dim),
                    (Section::Windows, Style::List) => ("Open windows", bold(14.0), palette.text_dim),
                    (Section::Pinned, _) => ("Pinned", bold(17.0), palette.text),
                    (Section::Closed, _) => ("Recently closed", bold(17.0), palette.text),
                    (Section::Windows, _) => {
                        let label = match (layout.entries.is_empty(), layout.query.is_empty()) {
                            (true, true) => "No open windows",
                            (true, false) => "No matching windows",
                            (false, true) => "Open windows",
                            (false, false) => "Matching windows",
                        };
                        (label, bold(17.0), palette.text)
                    }
                };
                painter.text(pos, Align2::LEFT_TOP, label, font, color);
            }

            match layout.computed.style {
                Style::Grid => draw_grid(ui, &painter, &layout, &ctx, &mut pointer),
                Style::Icons => draw_icons(ui, &painter, &layout, &ctx, &mut pointer),
                Style::Strip => draw_strip(ui, &painter, &layout, &ctx, &mut pointer),
                Style::List => draw_list(ui, &painter, &layout, &ctx, &mut pointer),
                Style::Carousel => draw_carousel(ui, &painter, &layout, &ctx, &mut pointer),
                Style::Fan => draw_fan(ui, &painter, &layout, &ctx, &mut pointer),
            }
        });

        self.cursor_icon = if pointer.pointing {
            CursorIcon::PointingHand
        } else {
            CursorIcon::Default
        };
        self.state.set_hovered_item(pointer.hovered_item);

        self.pending_textures
            .append(std::mem::take(&mut full_output.textures_delta));
        full_output
    }

    pub fn needs_repaint(&self) -> bool {
        self.state.needs_repaint()
    }

    pub fn get_cursor_icon(&mut self) -> &CursorIcon {
        &self.cursor_icon
    }

    pub fn get_output(
        &mut self,
        width: f32,
        height: f32,
        pixels_per_point: f32,
    ) -> (TexturesDelta, Vec<ClippedPrimitive>) {
        self.get_output_at(Instant::now(), width, height, pixels_per_point)
    }

    /// `get_output` with the animation clock at `now`, so a caller can step it by a fixed time.
    pub fn get_output_at(
        &mut self,
        now: Instant,
        width: f32,
        height: f32,
        pixels_per_point: f32,
    ) -> (TexturesDelta, Vec<ClippedPrimitive>) {
        // `width`/`height` are logical points; rasterization happens at `pixels_per_point`.
        self.pixels_per_point = pixels_per_point;
        self.state.tick(now);
        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, height))),
            focused: true,
            ..Default::default()
        };

        let full_output = self.build_ui(raw_input);
        let primitives = self
            .egui_ctx
            .tessellate(full_output.shapes, full_output.pixels_per_point);

        self.state.mark_repainted();
        (std::mem::take(&mut self.pending_textures), primitives)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key_press(key: egui::Key) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        }
    }

    /// Adding windows starts icon lookups, which need a runtime to spawn on.
    fn gui_with_windows(runtime: &tokio::runtime::Runtime, app_ids: &[&str]) -> Gui {
        let _guard = runtime.enter();
        let mut gui = Gui::new(&Config::default());
        for (id, app_id) in app_ids.iter().enumerate() {
            gui.add_item(id as u32);
            gui.update_item_app_id(id as u32, app_id.to_string());
        }
        gui.reset_selected_item();
        gui
    }

    #[test]
    fn a_number_key_and_enter_each_activate_a_window() {
        let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let mut gui = gui_with_windows(&runtime, &["a", "b", "c"]);
        gui.handle_events(vec![Event::Text("2".into())]);
        let Ok(GuiEvent::Activate(Activation::Window(numbered))) = gui.event_rx.try_recv() else {
            panic!("the number key should activate a window");
        };
        assert_eq!(Some(numbered), gui.state.get_numbered_item_id(2));

        gui.handle_events(vec![key_press(egui::Key::Enter)]);
        let Ok(GuiEvent::Activate(Activation::Window(selected))) = gui.event_rx.try_recv() else {
            panic!("Enter should activate the selected window");
        };
        // Opening the switcher selects the previously used window.
        assert_eq!(selected, 1);
    }
}
