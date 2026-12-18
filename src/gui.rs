use std::{fmt::Debug, time::Instant};

use crate::{
    config_worker::Config,
    draw::{Fill, warped_outline, warped_rounded_rect},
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
        theme::install_system_font(&context);

        let mut gui = Self {
            egui_ctx: context,
            state: Default::default(),
            cursor_icon: CursorIcon::Default,
            pixels_per_point: 1.0,
            pending_textures: TexturesDelta::default(),
            icons: HashMap::new(),
            palette: Palette::load(),
            icon_resizer: ImageResizer::new(),
            icon_worker: IconWorker::new(),
            event_rx,
            event_tx,
        };
        gui.update_from_config(config);
        gui
    }

    /// Rereads the COSMIC theme colors; the next frame draws with them.
    pub fn reload_palette(&mut self) {
        self.palette = Palette::load();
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
        self.state.reveal();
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
                            (true, _) => "No matching windows",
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
        // `width`/`height` are logical points; rasterization happens at `pixels_per_point`.
        self.pixels_per_point = pixels_per_point;
        self.state.tick(Instant::now());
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

/// What every style's drawing needs besides the layout.
struct DrawCtx<'a> {
    icons: &'a HashMap<String, TextureHandle>,
    events: &'a UnboundedSender<GuiEvent>,
    palette: Palette,
    now: Instant,
}

impl DrawCtx<'_> {
    fn send(&self, event: GuiEvent) {
        self.events.send(event).unwrap();
    }

    fn icon(&self, item: &Item) -> Option<&TextureHandle> {
        self.icons.get(item.get_app_id())
    }

    fn icon_for(&self, app_id: &str) -> Option<&TextureHandle> {
        self.icons.get(app_id)
    }
}

#[derive(Default)]
struct PointerState {
    hovered_item: Option<usize>,
    pointing: bool,
}

fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

fn ease_out_cubic(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// A layout job of at most `max_rows` lines that ends in an ellipsis when
/// the text doesn't fit `max_width`.
fn text_job(text: &str, font: FontId, color: Color32, max_width: f32, max_rows: usize, halign: Align) -> LayoutJob {
    let mut job = LayoutJob::single_section(text.to_owned(), TextFormat::simple(font, color));
    job.wrap = TextWrapping {
        max_width,
        max_rows,
        break_anywhere: max_rows == 1,
        overflow_character: Some('…'),
    };
    job.halign = halign;
    job
}

/// Colors the part of `job`'s text that the search matched, as the ranking
/// found it.
fn highlight_match(mut job: LayoutJob, query: &str, color: Color32) -> LayoutJob {
    let Some(found) = find_match(&job.text, query) else {
        return job;
    };
    let Some(base) = job.sections.first().map(|section| section.format.clone()) else {
        return job;
    };
    let highlighted = TextFormat { color, ..base.clone() };
    let end = job.text.len();
    job.sections = [
        (0..found.range.start, base.clone()),
        (found.range.clone(), highlighted),
        (found.range.end..end, base),
    ]
    .into_iter()
    .filter(|(range, _)| !range.is_empty())
    .map(|(byte_range, format)| LayoutSection {
        leading_space: 0.0,
        byte_range,
        format,
    })
    .collect();
    job
}

/// Lays out and paints text; `pos` is the top left, or the top center for
/// `Align::Center`.
fn paint_text(ui: &Ui, painter: &Painter, pos: Pos2, job: LayoutJob) -> Rect {
    let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
    let rect = galley.rect.translate(pos.to_vec2());
    painter.galley(pos, galley, Color32::WHITE);
    rect
}

/// How long ago something happened, in the largest whole unit.
#[derive(Debug, PartialEq)]
enum Age {
    JustNow,
    Minutes(u64),
    Hours(u64),
    Days(u64),
}

impl Age {
    fn from_secs(secs: u64) -> Age {
        match secs {
            0..60 => Age::JustNow,
            60..3600 => Age::Minutes(secs / 60),
            3600..86400 => Age::Hours(secs / 3600),
            _ => Age::Days(secs / 86400),
        }
    }

    fn between(at: Instant, now: Instant) -> Age {
        Age::from_secs(now.saturating_duration_since(at).as_secs())
    }
}

/// "just now", "4m", "2h", "3d"; empty if the window hasn't been used since
/// the daemon started.
fn age_label(last_active: Option<Instant>, now: Instant) -> String {
    let Some(at) = last_active else {
        return String::new();
    };
    match Age::between(at, now) {
        Age::JustNow => "just now".to_owned(),
        Age::Minutes(n) => format!("{n}m"),
        Age::Hours(n) => format!("{n}h"),
        Age::Days(n) => format!("{n}d"),
    }
}

fn age_sentence(last_active: Option<Instant>, now: Instant) -> String {
    let Some(at) = last_active else {
        return "Not used since the switcher started".to_owned();
    };
    ago_sentence("Used", at, now)
}

/// "Used 3 minutes ago", "Closed just now".
fn ago_sentence(verb: &str, at: Instant, now: Instant) -> String {
    let plural = |n: u64, unit: &str| format!("{verb} {n} {unit}{} ago", if n == 1 { "" } else { "s" });
    match Age::between(at, now) {
        Age::JustNow => format!("{verb} just now"),
        Age::Minutes(n) => plural(n, "minute"),
        Age::Hours(n) => plural(n, "hour"),
        Age::Days(n) => plural(n, "day"),
    }
}

fn paint_icon(ui: &Ui, icon: &TextureHandle, rect: Rect) {
    Image::from_texture((icon.id(), rect.size())).paint_at(ui, rect);
}

/// Icon color for closed windows.
const DIMMED_ICON: Color32 = Color32::from_gray(120);

/// An app's icon, or a rounded tile with the label's initial when it has
/// none. `dimmed` fades both.
fn paint_app_icon(ui: &Ui, painter: &Painter, ctx: &DrawCtx, app_id: &str, label: &str, rect: Rect, dimmed: bool) {
    if let Some(icon) = ctx.icon_for(app_id) {
        let tint = if dimmed { DIMMED_ICON } else { Color32::WHITE };
        Image::from_texture((icon.id(), rect.size()))
            .tint(tint)
            .paint_at(ui, rect);
        return;
    }
    let fade = if dimmed { 0.5 } else { 1.0 };
    painter.rect_filled(
        rect,
        rect.width() * 0.22,
        ctx.palette.accent.gamma_multiply(0.35 * fade),
    );
    let initial: String = label.chars().take(1).flat_map(char::to_uppercase).collect();
    let color = if dimmed { ctx.palette.text_dim } else { ctx.palette.text };
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        initial,
        bold(rect.height() * 0.5),
        color,
    );
}

/// The item's icon, or a rounded tile with its initial when it has none.
fn paint_icon_or_initial(ui: &Ui, painter: &Painter, ctx: &DrawCtx, item: &Item, rect: Rect) {
    paint_app_icon(ui, painter, ctx, item.get_app_id(), item.get_title(), rect, false);
}

/// How a pinned app or closed window is drawn, in any layout.
struct EntryView<'a> {
    app_id: &'a str,
    label: &'a str,
    /// Second line: when it was closed.
    detail: Option<String>,
    dimmed: bool,
    /// A pinned app that has an open window.
    running: bool,
}

/// The view of the entry at `position`; `None` for windows.
fn entry_view<'a>(layout: &'a LayoutResult, ctx: &DrawCtx, position: usize) -> Option<EntryView<'a>> {
    match *layout.entries.get(position)? {
        Entry::Window(_) => None,
        Entry::Pinned(index) => Some(EntryView {
            app_id: layout.pinned[index].app_id(),
            label: layout.pinned[index].name(),
            detail: None,
            dimmed: false,
            running: layout.pinned_window(index).is_some(),
        }),
        Entry::Closed(index) => {
            let closed: &ClosedWindow = &layout.closed[index];
            Some(EntryView {
                app_id: closed.app_id(),
                label: closed.title(),
                detail: Some(ago_sentence("Closed", closed.closed_at(), ctx.now)),
                dimmed: true,
                running: false,
            })
        }
    }
}

/// Marks a pinned app that has an open window: a short bar under its icon,
/// as docks do.
fn draw_running_bar(painter: &Painter, icon: Rect, palette: Palette) {
    let size = Vec2::new((icon.width() * 0.45).max(10.0), 3.5);
    let bar = Rect::from_center_size(pos2(icon.center().x, icon.max.y + 4.0), size);
    painter.rect_filled(bar, size.y / 2.0, palette.accent);
}

fn draw_badge(painter: &Painter, center: Pos2, number: usize, palette: Palette) {
    let badge = Rect::from_center_size(center, Vec2::splat(20.0));
    painter.rect_filled(badge, 4.0, palette.accent);
    painter.text(
        badge.center(),
        Align2::CENTER_CENTER,
        number.to_string(),
        bold(14.0),
        palette.on_accent,
    );
}

fn draw_search(painter: &Painter, search: Rect, query: &str, palette: Palette) {
    painter.rect(
        search,
        8.0,
        palette.field,
        Stroke::new(1.5, palette.accent.gamma_multiply(0.85)),
        StrokeKind::Inside,
    );
    let font = FontId::proportional(18.0);
    let text_pos = Pos2::new(search.min.x + 14.0, search.center().y);
    let caret_x = if query.is_empty() {
        painter.text(text_pos, Align2::LEFT_CENTER, "Type to search", font, palette.text_dim);
        text_pos.x
    } else {
        painter
            .text(text_pos, Align2::LEFT_CENTER, query, font, palette.text)
            .max
            .x
            + 1.0
    };
    painter.line_segment(
        [
            pos2(caret_x, search.center().y - 11.0),
            pos2(caret_x, search.center().y + 11.0),
        ],
        Stroke::new(1.5, palette.text),
    );
}

/// Registers a click target for the entry at `position`; returns whether it
/// is hovered.
fn item_target(
    ui: &Ui,
    ctx: &DrawCtx,
    layout: &LayoutResult,
    pointer: &mut PointerState,
    rect: Rect,
    position: usize,
) -> bool {
    let response = ui.interact(rect, Id::new(("entry", layout.entries[position])), Sense::click());
    if response.clicked()
        && let Some(activation) = layout.activation_at(position)
    {
        ctx.send(GuiEvent::Activate(activation));
    }
    if response.hovered() {
        pointer.hovered_item = Some(position);
        pointer.pointing = true;
    }
    response.hovered()
}

/// The selection highlight's rect, sliding between cards as the selection
/// position animates.
fn highlight_rect(layout: &LayoutResult) -> Option<Rect> {
    let rects = &layout.computed.item_rects;
    let position = layout.selection_position.max(0.0);
    let (from, to) = (position.floor() as usize, position.ceil() as usize);
    let a = rects.get(from).filter(|r| r.is_positive())?;
    let b = rects.get(to).filter(|r| r.is_positive()).unwrap_or(a);
    let t = position - from as f32;
    Some(Rect::from_min_max(a.min.lerp(b.min, t), a.max.lerp(b.max, t)))
}

fn draw_highlight_glow(painter: &Painter, rect: Rect, radius: f32, palette: Palette) {
    painter.add(
        Shadow {
            offset: [0, 0],
            blur: 18,
            spread: 1,
            color: palette.accent.gamma_multiply(0.45),
        }
        .as_shape(rect, radius),
    );
}

fn draw_toolbar(ui: &Ui, painter: &Painter, layout: &LayoutResult, ctx: &DrawCtx, pointer: &mut PointerState) {
    let palette = ctx.palette;
    for (button, rect) in &layout.computed.toolbar_rects {
        let id = match button {
            ToolbarButton::Style(style) => Id::new(("style", *style as u8)),
            ToolbarButton::Settings => Id::new("settings"),
        };
        let response = ui.interact(*rect, id, Sense::click());
        let active = *button == ToolbarButton::Style(layout.computed.style);
        if response.hovered() {
            pointer.pointing = true;
        }
        let fill = if response.hovered() {
            palette.card_hover
        } else {
            Color32::TRANSPARENT
        };
        let stroke = if active {
            Stroke::new(1.5, palette.accent)
        } else {
            Stroke::new(1.0, palette.card_border)
        };
        painter.rect(*rect, 7.0, fill, stroke, StrokeKind::Inside);
        let color = if active { palette.accent } else { palette.text_dim };
        match button {
            ToolbarButton::Style(style) => draw_style_glyph(painter, *style, rect.shrink(8.0), color),
            ToolbarButton::Settings => draw_gear_glyph(painter, rect.shrink(8.0), color),
        }
        if response.clicked()
            && let Some(action) = button.click_action(active)
        {
            ctx.send(action.into());
        }
    }
}

/// A gear: a ring with eight teeth and a hub.
fn draw_gear_glyph(painter: &Painter, r: Rect, color: Color32) {
    let stroke = Stroke::new(1.4, color);
    let center = r.center();
    let radius = r.width().min(r.height()) / 2.0;
    painter.circle_stroke(center, radius * 0.62, stroke);
    painter.circle_stroke(center, radius * 0.24, stroke);
    for tooth in 0..8 {
        let a = tooth as f32 * std::f32::consts::FRAC_PI_4;
        let dir = Vec2::new(a.cos(), a.sin());
        painter.line_segment(
            [center + dir * radius * 0.62, center + dir * radius],
            Stroke::new(2.2, color),
        );
    }
}

/// A small line drawing of each style for its toolbar button.
fn draw_style_glyph(painter: &Painter, style: Style, r: Rect, color: Color32) {
    let stroke = Stroke::new(1.4, color);
    let cell = |x: f32, y: f32, w: f32, h: f32| {
        Rect::from_min_size(
            pos2(r.min.x + x * r.width(), r.min.y + y * r.height()),
            Vec2::new(w * r.width(), h * r.height()),
        )
    };
    match style {
        Style::Grid => {
            for (x, y) in [(0.0, 0.0), (0.55, 0.0), (0.0, 0.55), (0.55, 0.55)] {
                painter.rect_stroke(cell(x, y, 0.45, 0.45), 1.5, stroke, StrokeKind::Inside);
            }
        }
        Style::Icons => {
            for (x, y) in [
                (0.15, 0.25),
                (0.5, 0.25),
                (0.85, 0.25),
                (0.15, 0.75),
                (0.5, 0.75),
                (0.85, 0.75),
            ] {
                painter.circle_filled(pos2(r.min.x + x * r.width(), r.min.y + y * r.height()), 1.9, color);
            }
        }
        Style::Strip => {
            for x in [0.0, 0.36, 0.72] {
                painter.rect_stroke(cell(x, 0.3, 0.28, 0.4), 1.5, stroke, StrokeKind::Inside);
            }
        }
        Style::List => {
            for y in [0.15, 0.5, 0.85] {
                let y = r.min.y + y * r.height();
                painter.circle_filled(pos2(r.min.x + 1.5, y), 1.5, color);
                painter.line_segment([pos2(r.min.x + 5.0, y), pos2(r.max.x, y)], stroke);
            }
        }
        Style::Carousel => {
            painter.rect_stroke(cell(0.28, 0.1, 0.44, 0.8), 1.5, stroke, StrokeKind::Inside);
            for (inner, outer) in [(0.2, 0.0), (0.8, 1.0)] {
                let (xi, xo) = (r.min.x + inner * r.width(), r.min.x + outer * r.width());
                painter.line_segment(
                    [
                        pos2(xi, r.min.y + 0.25 * r.height()),
                        pos2(xo, r.min.y + 0.15 * r.height()),
                    ],
                    stroke,
                );
                painter.line_segment(
                    [
                        pos2(xi, r.min.y + 0.75 * r.height()),
                        pos2(xo, r.min.y + 0.85 * r.height()),
                    ],
                    stroke,
                );
                painter.line_segment(
                    [
                        pos2(xo, r.min.y + 0.15 * r.height()),
                        pos2(xo, r.min.y + 0.85 * r.height()),
                    ],
                    stroke,
                );
            }
        }
        Style::Fan => {
            let pivot = pos2(r.center().x, r.max.y + r.height() * 0.6);
            for angle in [-24.0f32, 0.0, 24.0] {
                let a = angle.to_radians();
                let map = |p: Pos2| {
                    let v = p - pivot;
                    pivot + Vec2::new(v.x * a.cos() - v.y * a.sin(), v.x * a.sin() + v.y * a.cos())
                };
                let card = Rect::from_center_size(
                    pos2(r.center().x, r.min.y + r.height() * 0.42),
                    Vec2::new(r.width() * 0.42, r.height() * 0.8),
                );
                painter.add(warped_outline(card, 1.5, &map, stroke));
            }
        }
    }
}

/// A grid card: header (badge, icon, title, close button) over a thumbnail.
#[allow(clippy::too_many_arguments)]
fn draw_card(
    ui: &Ui,
    painter: &Painter,
    ctx: &DrawCtx,
    layout: &LayoutResult,
    rect: Rect,
    position: usize,
    item: &Item,
    hovered: bool,
) {
    let p = layout.params;
    let palette = ctx.palette;
    let selected = layout.selected_item == Some(position);
    let (fill, stroke) = if selected || hovered {
        (
            palette.card_hover,
            Stroke::new(1.0, palette.text_dim.gamma_multiply(0.6)),
        )
    } else {
        (palette.card, Stroke::new(1.0, palette.card_border))
    };
    painter.rect(rect, p.item_corner_radius, fill, stroke, StrokeKind::Inside);

    let inner = rect.shrink(p.item_padding as f32);
    let header = Rect::from_min_size(inner.min, Vec2::new(inner.width(), p.header_height as f32));
    let row_y = header.center().y - 2.0;
    let mut x = header.min.x + 2.0;
    if let Some(number) = layout.number_badge(position) {
        draw_badge(painter, pos2(x + 10.0, row_y), number, palette);
        x += 28.0;
    }
    let icon_size = p.icon_size as f32;
    if let Some(icon) = ctx.icon(item) {
        paint_icon(
            ui,
            icon,
            Rect::from_min_size(pos2(x, row_y - icon_size / 2.0), Vec2::splat(icon_size)),
        );
        x += icon_size + 8.0;
    }

    let close_size = 22.0;
    let title_right = if selected {
        header.max.x - close_size - 6.0
    } else {
        header.max.x
    };
    let job = text_job(
        item.get_title(),
        FontId::proportional(16.0),
        palette.text,
        (title_right - x).max(0.0),
        1,
        Align::LEFT,
    );
    let job = highlight_match(job, layout.query, palette.accent);
    let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
    painter.galley(pos2(x, row_y - galley.size().y / 2.0), galley, palette.text);

    if selected {
        let close_rect = Rect::from_center_size(pos2(header.max.x - close_size / 2.0, row_y), Vec2::splat(close_size));
        let close = ui.interact(close_rect, Id::new(("close", item.id)), Sense::click());
        if close.hovered() {
            painter.rect_filled(close_rect, 4.0, palette.text_dim.gamma_multiply(0.35));
        }
        let c = close_rect.center();
        let arm = 5.5;
        let stroke = Stroke::new(1.6, palette.text);
        painter.line_segment([c + Vec2::new(-arm, -arm), c + Vec2::new(arm, arm)], stroke);
        painter.line_segment([c + Vec2::new(-arm, arm), c + Vec2::new(arm, -arm)], stroke);
        if close.clicked() {
            ctx.send(GuiEvent::CloseClicked(item.id));
        }
    }

    let thumb_area = Rect::from_min_max(pos2(inner.min.x, header.max.y), inner.max);
    if let Some((handle, _)) = item.get_preview() {
        let height = thumb_area.height();
        let width = (height * item.aspect()).min(thumb_area.width());
        let thumb = Rect::from_center_size(thumb_area.center(), Vec2::new(width, width / item.aspect()));
        Image::from_texture((handle.id(), thumb.size()))
            .corner_radius(CornerRadius::same(p.preview_corner_radius as u8))
            .paint_at(ui, thumb);
    } else {
        painter.rect_filled(thumb_area, p.preview_corner_radius, palette.field);
        if let Some(icon) = ctx.icon(item) {
            paint_icon(ui, icon, Rect::from_center_size(thumb_area.center(), Vec2::splat(48.0)));
        }
    }
}

/// A grid cell for a pinned app or closed window: icon, name and, for closed
/// windows, when they closed.
fn draw_compact_cell(
    ui: &Ui,
    painter: &Painter,
    ctx: &DrawCtx,
    layout: &LayoutResult,
    rect: Rect,
    position: usize,
    hovered: bool,
) {
    let Some(view) = entry_view(layout, ctx, position) else {
        return;
    };
    let p = layout.params;
    let palette = ctx.palette;
    let (fill, stroke) = if layout.selected_item == Some(position) || hovered {
        (
            palette.card_hover,
            Stroke::new(1.0, palette.text_dim.gamma_multiply(0.6)),
        )
    } else {
        (palette.card, Stroke::new(1.0, palette.card_border))
    };
    painter.rect(rect, p.item_corner_radius, fill, stroke, StrokeKind::Inside);

    let icon = Rect::from_min_size(
        pos2(
            rect.min.x + p.item_padding as f32 + 4.0,
            rect.center().y - metrics::COMPACT_ICON / 2.0,
        ),
        Vec2::splat(metrics::COMPACT_ICON),
    );
    paint_app_icon(ui, painter, ctx, view.app_id, view.label, icon, view.dimmed);
    if view.running {
        draw_running_bar(painter, icon, palette);
    }
    let x = icon.max.x + 12.0;
    let width = (rect.max.x - x - p.item_padding as f32).max(0.0);
    let color = if view.dimmed { palette.text_dim } else { palette.text };
    let title = text_job(view.label, FontId::proportional(15.0), color, width, 1, Align::LEFT);
    let title = highlight_match(title, layout.query, palette.accent);
    let title_galley = ui.fonts_mut(|fonts| fonts.layout_job(title));
    match view.detail {
        Some(detail) => {
            let job = text_job(
                &detail,
                FontId::proportional(13.0),
                palette.text_dim,
                width,
                1,
                Align::LEFT,
            );
            let detail_galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
            let total = title_galley.size().y + 2.0 + detail_galley.size().y;
            let top = rect.center().y - total / 2.0;
            painter.galley(pos2(x, top), title_galley.clone(), color);
            painter.galley(
                pos2(x, top + title_galley.size().y + 2.0),
                detail_galley,
                palette.text_dim,
            );
        }
        None => {
            painter.galley(
                pos2(x, rect.center().y - title_galley.size().y / 2.0),
                title_galley,
                color,
            );
        }
    }
}

fn draw_grid(ui: &Ui, painter: &Painter, layout: &LayoutResult, ctx: &DrawCtx, pointer: &mut PointerState) {
    let radius = layout.params.item_corner_radius;
    let highlight = highlight_rect(layout);
    if let Some(rect) = highlight {
        draw_highlight_glow(painter, rect, radius, ctx.palette);
    }
    for (position, rect) in layout.computed.item_rects.iter().enumerate() {
        // The close button inside a card takes the click before the card does.
        let hovered = item_target(ui, ctx, layout, pointer, *rect, position);
        match layout.window(position) {
            Some(item) => draw_card(ui, painter, ctx, layout, *rect, position, item, hovered),
            None => draw_compact_cell(ui, painter, ctx, layout, *rect, position, hovered),
        }
    }
    if let Some(rect) = highlight {
        let stroke = Stroke::new(layout.params.item_stroke as f32, ctx.palette.accent);
        painter.rect_stroke(rect, radius, stroke, StrokeKind::Inside);
    }
}

fn draw_cell_highlight(painter: &Painter, layout: &LayoutResult, palette: Palette, radius: f32) {
    if let Some(rect) = highlight_rect(layout) {
        painter.rect(
            rect,
            radius,
            palette.accent.gamma_multiply(0.16),
            Stroke::new(2.0, palette.accent),
            StrokeKind::Inside,
        );
    }
}

fn draw_icons(ui: &Ui, painter: &Painter, layout: &LayoutResult, ctx: &DrawCtx, pointer: &mut PointerState) {
    let palette = ctx.palette;
    for (position, rect) in layout.computed.item_rects.iter().enumerate() {
        if item_target(ui, ctx, layout, pointer, *rect, position) {
            painter.rect_filled(*rect, 10.0, palette.card_hover);
        }
    }
    draw_cell_highlight(painter, layout, palette, 10.0);
    for (position, rect) in layout.computed.item_rects.iter().enumerate() {
        let icon = Rect::from_center_size(
            pos2(rect.center().x, rect.min.y + 14.0 + metrics::ICON_CELL_ICON / 2.0),
            Vec2::splat(metrics::ICON_CELL_ICON),
        );
        let text_pos = pos2(rect.center().x, icon.max.y + 8.0);
        let width = rect.width() - 16.0;
        if let Some(item) = layout.window(position) {
            paint_icon_or_initial(ui, painter, ctx, item, icon);
            if let Some(number) = layout.number_badge(position) {
                draw_badge(painter, pos2(rect.min.x + 16.0, rect.min.y + 16.0), number, palette);
            }
            let job = text_job(
                item.get_title(),
                FontId::proportional(15.0),
                palette.text,
                width,
                2,
                Align::Center,
            );
            let job = highlight_match(job, layout.query, palette.accent);
            paint_text(ui, painter, text_pos, job);
        } else if let Some(view) = entry_view(layout, ctx, position) {
            paint_app_icon(ui, painter, ctx, view.app_id, view.label, icon, view.dimmed);
            if view.running {
                draw_running_bar(painter, icon, palette);
            }
            let color = if view.dimmed { palette.text_dim } else { palette.text };
            let rows = if view.detail.is_some() { 1 } else { 2 };
            let title = text_job(
                view.label,
                FontId::proportional(15.0),
                color,
                width,
                rows,
                Align::Center,
            );
            let title = highlight_match(title, layout.query, palette.accent);
            let title_rect = paint_text(ui, painter, text_pos, title);
            if let Some(detail) = view.detail {
                let job = text_job(
                    &detail,
                    FontId::proportional(13.0),
                    palette.text_dim,
                    width,
                    1,
                    Align::Center,
                );
                paint_text(ui, painter, pos2(text_pos.x, title_rect.max.y + 2.0), job);
            }
        }
    }
}

fn draw_caption(ui: &Ui, painter: &Painter, layout: &LayoutResult, ctx: &DrawCtx, secondary: Option<String>) {
    let Some(caption) = layout.computed.caption_rect else {
        return;
    };
    let palette = ctx.palette;
    let selected = layout.selected_item.and_then(|position| layout.window(position));
    let (title, color) = match (layout.query.is_empty(), selected) {
        (false, _) => (format!("Search: {}", layout.query), palette.accent),
        (true, Some(item)) => (item.get_title().to_owned(), palette.text),
        (true, None) => (String::new(), palette.text),
    };
    let title_job = text_job(
        &title,
        FontId::proportional(18.0),
        color,
        caption.width(),
        1,
        Align::Center,
    );
    let title_rect = paint_text(ui, painter, pos2(caption.center().x, caption.min.y), title_job);
    if let Some(line) = secondary {
        let job = text_job(
            &line,
            FontId::proportional(14.0),
            palette.text_dim,
            caption.width(),
            1,
            Align::Center,
        );
        paint_text(ui, painter, pos2(caption.center().x, title_rect.max.y + 2.0), job);
    }
}

fn draw_strip(ui: &Ui, painter: &Painter, layout: &LayoutResult, ctx: &DrawCtx, pointer: &mut PointerState) {
    let palette = ctx.palette;
    for (position, rect) in layout.computed.item_rects.iter().enumerate() {
        if item_target(ui, ctx, layout, pointer, *rect, position) {
            painter.rect_filled(*rect, 10.0, palette.card_hover);
        }
    }
    draw_cell_highlight(painter, layout, palette, 10.0);
    for (position, rect) in layout.computed.item_rects.iter().enumerate() {
        let Some(item) = layout.window(position) else { continue };
        paint_icon_or_initial(
            ui,
            painter,
            ctx,
            item,
            Rect::from_center_size(rect.center(), Vec2::splat(metrics::STRIP_ICON)),
        );
        if let Some(number) = layout.number_badge(position) {
            draw_badge(painter, rect.min + Vec2::splat(14.0), number, palette);
        }
    }
    draw_caption(ui, painter, layout, ctx, None);
}

fn draw_list(ui: &Ui, painter: &Painter, layout: &LayoutResult, ctx: &DrawCtx, pointer: &mut PointerState) {
    let palette = ctx.palette;
    for (position, rect) in layout.computed.item_rects.iter().enumerate() {
        if !rect.is_positive() {
            continue;
        }
        if item_target(ui, ctx, layout, pointer, *rect, position) {
            painter.rect_filled(*rect, 8.0, palette.card_hover);
        }
    }
    if let Some(rect) = highlight_rect(layout) {
        painter.rect_filled(rect, 8.0, palette.accent.gamma_multiply(0.2));
        let bar = Rect::from_min_size(rect.min + Vec2::new(0.0, 8.0), Vec2::new(3.0, rect.height() - 16.0));
        painter.rect_filled(bar, 1.5, palette.accent);
    }
    for (position, rect) in layout.computed.item_rects.iter().enumerate() {
        if !rect.is_positive() {
            continue;
        }
        let icon = Rect::from_center_size(
            pos2(rect.min.x + 14.0 + metrics::LIST_ICON / 2.0, rect.center().y),
            Vec2::splat(metrics::LIST_ICON),
        );
        let x = icon.max.x + 14.0;
        let right = rect.max.x - 14.0;
        let mut title_right = right;
        let (label, right_text, color) = if let Some(item) = layout.window(position) {
            paint_icon_or_initial(ui, painter, ctx, item, icon);
            if let Some(number) = layout.number_badge(position) {
                painter.text(
                    pos2(right, rect.center().y),
                    Align2::RIGHT_CENTER,
                    format!("{number}"),
                    bold(14.0),
                    palette.text_dim,
                );
                title_right -= 24.0;
            }
            (item.get_title(), age_label(item.last_active(), ctx.now), palette.text)
        } else if let Some(view) = entry_view(layout, ctx, position) {
            paint_app_icon(ui, painter, ctx, view.app_id, view.label, icon, view.dimmed);
            if view.running {
                draw_running_bar(painter, icon, palette);
            }
            let color = if view.dimmed { palette.text_dim } else { palette.text };
            (view.label, view.detail.unwrap_or_default(), color)
        } else {
            continue;
        };
        if !right_text.is_empty() {
            let age_rect = painter.text(
                pos2(title_right, rect.center().y),
                Align2::RIGHT_CENTER,
                right_text,
                FontId::proportional(14.0),
                palette.text_dim,
            );
            title_right = age_rect.min.x - 12.0;
        }
        let job = text_job(
            label,
            FontId::proportional(16.0),
            color,
            (title_right - x).max(0.0),
            1,
            Align::LEFT,
        );
        let job = highlight_match(job, layout.query, palette.accent);
        let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
        painter.galley(pos2(x, rect.center().y - galley.size().y / 2.0), galley, color);
    }
}

/// The row of icons under the carousel and fan.
fn draw_dock(ui: &Ui, painter: &Painter, layout: &LayoutResult, ctx: &DrawCtx, pointer: &mut PointerState) {
    let palette = ctx.palette;
    for (position, rect) in layout.computed.item_rects.iter().enumerate() {
        if !rect.is_positive() {
            continue;
        }
        if item_target(ui, ctx, layout, pointer, *rect, position) {
            painter.rect_filled(*rect, 10.0, palette.card_hover);
        }
    }
    draw_cell_highlight(painter, layout, palette, 12.0);
    for (position, rect) in layout.computed.item_rects.iter().enumerate() {
        if let (true, Some(item)) = (rect.is_positive(), layout.window(position)) {
            let icon = Rect::from_center_size(rect.center(), Vec2::splat(metrics::DOCK_ICON));
            paint_icon_or_initial(ui, painter, ctx, item, icon);
        }
    }
}

/// A card drawn through `map` from its flat coordinates: background, title
/// row and thumbnail. `title_angle` is `Some` when text can be drawn (flat or
/// only rotated); perspective-skewed cards skip the title.
struct CardSpec<'a> {
    item: &'a Item,
    size: Vec2,
    header: f32,
    tint: Color32,
    title_angle: Option<f32>,
    title_scale: f32,
    badge: Option<usize>,
    age: String,
}

const STAGE_RADIUS: f32 = 12.0;

fn stage_card_size(item: &Item, thumb_height: f32, header: f32, pad: f32) -> Vec2 {
    let thumb_width = thumb_height * item.aspect().clamp(metrics::MIN_ASPECT, metrics::MAX_ASPECT);
    Vec2::new(thumb_width + pad * 2.0, header + thumb_height + pad)
}

fn draw_warped_card(ui: &Ui, painter: &Painter, ctx: &DrawCtx, spec: &CardSpec, map: &dyn Fn(Pos2) -> Pos2) {
    let palette = ctx.palette;
    let local = Rect::from_min_size(Pos2::ZERO, spec.size);
    let pad = 10.0;
    let card_color = tint(palette.card_hover, spec.tint);
    painter.add(Shape::mesh(warped_rounded_rect(
        local,
        STAGE_RADIUS,
        Fill::Solid(card_color),
        map,
        12,
    )));

    let thumb_local = Rect::from_min_max(pos2(pad, spec.header), pos2(spec.size.x - pad, spec.size.y - pad));
    match spec.item.get_preview() {
        Some((handle, _)) => {
            let fill = Fill::Texture {
                id: handle.id(),
                uv: Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                tint: spec.tint,
            };
            painter.add(Shape::mesh(warped_rounded_rect(thumb_local, 6.0, fill, map, 16)));
        }
        None => {
            painter.add(Shape::mesh(warped_rounded_rect(
                thumb_local,
                6.0,
                Fill::Solid(tint(palette.field, spec.tint)),
                map,
                6,
            )));
            if let Some(icon) = ctx.icon(spec.item) {
                let icon_local = Rect::from_center_size(thumb_local.center(), Vec2::splat(thumb_local.height() * 0.35));
                let fill = Fill::Texture {
                    id: icon.id(),
                    uv: Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                    tint: spec.tint,
                };
                painter.add(Shape::mesh(warped_rounded_rect(icon_local, 0.0, fill, map, 4)));
            }
        }
    }

    // Header: badge, icon, title, age; all placed through the same mapping.
    let mut x = pad + 2.0;
    let row_y = spec.header / 2.0;
    if let Some(number) = spec.badge {
        let badge = Rect::from_center_size(pos2(x + 10.0, row_y), Vec2::splat(20.0));
        painter.add(Shape::mesh(warped_rounded_rect(
            badge,
            4.0,
            Fill::Solid(tint(palette.accent, spec.tint)),
            map,
            2,
        )));
        if let Some(angle) = spec.title_angle {
            let job = text_job(
                &number.to_string(),
                bold(14.0 * spec.title_scale),
                palette.on_accent,
                40.0,
                1,
                Align::LEFT,
            );
            place_text(ui, painter, job, map(badge.center()), angle, true);
        }
        x += 28.0;
    }
    if let Some(icon) = ctx.icon(spec.item) {
        let icon_local = Rect::from_min_size(pos2(x, row_y - 10.0), Vec2::splat(20.0));
        let fill = Fill::Texture {
            id: icon.id(),
            uv: Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            tint: spec.tint,
        };
        painter.add(Shape::mesh(warped_rounded_rect(icon_local, 0.0, fill, map, 2)));
        x += 28.0;
    }
    let Some(angle) = spec.title_angle else { return };
    let mut right = spec.size.x - pad;
    if !spec.age.is_empty() {
        let job = text_job(
            &spec.age,
            FontId::proportional(13.0 * spec.title_scale),
            tint(palette.text_dim, spec.tint),
            80.0,
            1,
            Align::LEFT,
        );
        let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
        let width = galley.size().x / spec.title_scale;
        right -= width + 8.0;
        let anchor = map(pos2(right + 8.0, row_y - galley.size().y / spec.title_scale / 2.0));
        painter.add(TextShape::new(anchor, galley, palette.text_dim).with_angle(angle));
    }
    let job = text_job(
        spec.item.get_title(),
        FontId::proportional(16.0 * spec.title_scale),
        tint(palette.text, spec.tint),
        ((right - x) * spec.title_scale).max(0.0),
        1,
        Align::LEFT,
    );
    let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
    let anchor = map(pos2(x, row_y - galley.size().y / spec.title_scale / 2.0));
    painter.add(TextShape::new(anchor, galley, palette.text).with_angle(angle));
}

/// Paints text with its top-left (or center, if `centered`) at `at`, rotated by `angle`.
fn place_text(ui: &Ui, painter: &Painter, job: LayoutJob, at: Pos2, angle: f32, centered: bool) {
    let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
    let offset = if centered { galley.size() / 2.0 } else { Vec2::ZERO };
    let rotated = Vec2::new(
        offset.x * angle.cos() - offset.y * angle.sin(),
        offset.x * angle.sin() + offset.y * angle.cos(),
    );
    painter.add(TextShape::new(at - rotated, galley, Color32::WHITE).with_angle(angle));
}

/// Multiplies a color by a gray/alpha tint.
fn tint(color: Color32, tint: Color32) -> Color32 {
    color * tint
}

/// Brightness and opacity for a card `distance` slots from the selection.
fn depth_tint(distance: f32, fade_from: f32, fade_over: f32) -> Color32 {
    let d = distance.abs();
    let light = 1.0 - 0.32 * d.min(1.0) - 0.06 * (d - 1.0).max(0.0);
    let alpha = (1.0 - (d - fade_from).max(0.0) / fade_over).clamp(0.0, 1.0);
    let l = (light.clamp(0.3, 1.0) * alpha * 255.0) as u8;
    Color32::from_rgba_premultiplied(l, l, l, (alpha * 255.0) as u8)
}

/// Registers a click target over a mapped card's bounding box.
fn stage_target(
    ui: &Ui,
    ctx: &DrawCtx,
    layout: &LayoutResult,
    pointer: &mut PointerState,
    corners: [Pos2; 4],
    position: usize,
) {
    let rect = Rect::from_points(&corners);
    item_target(ui, ctx, layout, pointer, rect, position);
}

fn draw_carousel(ui: &Ui, painter: &Painter, layout: &LayoutResult, ctx: &DrawCtx, pointer: &mut PointerState) {
    let Some(stage) = layout.computed.stage_rect else {
        return;
    };
    let palette = ctx.palette;
    let header = metrics::CAROUSEL_HEADER;
    let pad = metrics::CARD_PAD;
    let thumb_height = stage.height() * metrics::CAROUSEL_THUMB;
    let spread = ease_out_cubic(layout.open_progress);
    let offset = stage_focus_offset(Style::Carousel, layout.entries.len(), layout.selection_position) * spread;
    let center = pos2(stage.center().x + offset, stage.min.y + stage.height() * 0.43);
    let stage_painter = painter.with_clip_rect(stage.expand(4.0));

    // Far cards first so nearer ones cover them.
    let mut order: Vec<usize> = (0..layout.entries.len()).collect();
    let distance = |position: usize| position as f32 - layout.selection_position;
    order.retain(|&position| distance(position).abs() < metrics::CAROUSEL_SIDE_CARDS as f32 + 1.0);
    order.sort_by(|a, b| distance(*b).abs().partial_cmp(&distance(*a).abs()).unwrap());

    for position in order {
        let Some(item) = layout.window(position) else { continue };
        let d = distance(position);
        // Neighbors tuck in beside the center card; further ones stack behind them.
        let card = carousel_card(d, spread);
        let size = stage_card_size(item, thumb_height, header, pad);
        let project = |p: Pos2, mirror: bool| {
            let u = p.x - size.x / 2.0;
            let v = if mirror { size.y + (size.y - p.y) } else { p.y } - size.y / 2.0;
            let (x, scale) = card.project(u);
            center + Vec2::new(x, v * scale)
        };
        let map = |p: Pos2| project(p, false);
        let flat = d.abs() < 0.04;

        // Reflection: the card mirrored below itself, fading out.
        if let Some((handle, _)) = item.get_preview() {
            let mirror = |p: Pos2| project(p, true);
            let thumb_local = Rect::from_min_max(pos2(pad, header), pos2(size.x - pad, size.y - pad));
            let fill = Fill::Texture {
                id: handle.id(),
                uv: Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                tint: depth_tint(d, 3.5, 3.0),
            };
            let mut mesh = warped_rounded_rect(thumb_local, 6.0, fill, &mirror, 12);
            let (top, bottom) = (mirror(pos2(0.0, size.y)).y, mirror(pos2(0.0, header)).y);
            for vertex in &mut mesh.vertices {
                let t = ((vertex.pos.y - top) / (bottom - top).max(1.0)).clamp(0.0, 1.0);
                vertex.color = vertex.color.gamma_multiply(0.22 * (1.0f32 - t).powi(2));
            }
            stage_painter.add(Shape::mesh(mesh));
        }

        let spec = CardSpec {
            item,
            size,
            header,
            tint: depth_tint(d, 3.5, 3.0),
            title_angle: flat.then_some(0.0),
            title_scale: 1.0,
            badge: layout.number_badge(position),
            age: age_label(item.last_active(), ctx.now),
        };
        draw_warped_card(ui, &stage_painter, ctx, &spec, &map);
        let local = Rect::from_min_size(Pos2::ZERO, size);
        if layout.selected_item == Some(position) && d.abs() < 0.5 {
            let stroke = Stroke::new(2.5, palette.accent.gamma_multiply(1.0 - d.abs() * 2.0));
            stage_painter.add(warped_outline(local, STAGE_RADIUS, &map, stroke));
        }
        let corners = [
            map(local.left_top()),
            map(local.right_top()),
            map(local.right_bottom()),
            map(local.left_bottom()),
        ];
        stage_target(ui, ctx, layout, pointer, corners, position);
    }

    draw_dock(ui, painter, layout, ctx, pointer);
    draw_caption(ui, painter, layout, ctx, None);
}

/// Fan: windows dealt like a hand of cards along an arc. The selection rises
/// out of the hand; windows of the same app are outlined so their siblings
/// are easy to spot; each card says how long ago it was used.
fn draw_fan(ui: &Ui, painter: &Painter, layout: &LayoutResult, ctx: &DrawCtx, pointer: &mut PointerState) {
    let Some(stage) = layout.computed.stage_rect else {
        return;
    };
    let palette = ctx.palette;
    let header = metrics::FAN_HEADER;
    let pad = metrics::CARD_PAD;
    let thumb_height = stage.height() * metrics::FAN_THUMB;
    let radius = stage.height() * metrics::FAN_RADIUS;
    let lift_height = stage.height() * metrics::FAN_LIFT;
    let card_height = header + thumb_height + pad;
    // The raised card's top sits just under the stage's top edge.
    let selected_center_y = stage.min.y + 24.0 + card_height * metrics::FAN_RAISED_SCALE / 2.0;
    let spread = ease_out_cubic(layout.open_progress);
    let offset = stage_focus_offset(Style::Fan, layout.entries.len(), layout.selection_position) * spread;
    let pivot = pos2(stage.center().x + offset, selected_center_y + radius + lift_height);
    let stage_painter = painter.with_clip_rect(stage.expand(4.0));
    let distance = |position: usize| position as f32 - layout.selection_position;
    let reach = metrics::FAN_SIDE_CARDS as f32 + 1.0;
    let mut order: Vec<usize> = (0..layout.entries.len())
        .filter(|&p| distance(p).abs() < reach)
        .collect();
    order.sort_by(|a, b| distance(*b).abs().partial_cmp(&distance(*a).abs()).unwrap());

    for position in order {
        let Some(item) = layout.window(position) else { continue };
        let d = distance(position);
        let FanCard {
            angle,
            lift,
            scale,
            arc_radius,
        } = fan_card(d, spread);
        let size = stage_card_size(item, thumb_height, header, pad);
        let card_center = pivot + Vec2::new(angle.sin(), -angle.cos()) * arc_radius;
        let (sin, cos) = angle.sin_cos();
        let map = move |p: Pos2| {
            let v = (p - pos2(size.x / 2.0, size.y / 2.0)) * scale;
            card_center + Vec2::new(v.x * cos - v.y * sin, v.x * sin + v.y * cos)
        };
        let local = Rect::from_min_size(Pos2::ZERO, size);
        let card_tint = depth_tint(d * 0.6, 4.5, 3.0);

        // Soft drop shadow under each card.
        let shadow_map = |p: Pos2| map(p) + Vec2::new(0.0, 10.0 + 8.0 * lift);
        let shadow_color = Color32::from_black_alpha((60.0 * card_tint.a() as f32 / 255.0) as u8);
        stage_painter.add(Shape::mesh(warped_rounded_rect(
            local.expand(4.0),
            STAGE_RADIUS + 4.0,
            Fill::Solid(shadow_color),
            &shadow_map,
            4,
        )));

        let spec = CardSpec {
            item,
            size,
            header,
            tint: card_tint,
            title_angle: Some(angle),
            title_scale: scale,
            badge: layout.number_badge(position),
            age: age_label(item.last_active(), ctx.now),
        };
        draw_warped_card(ui, &stage_painter, ctx, &spec, &map);

        let selected = layout.selected_item == Some(position);
        if selected && d.abs() < 0.6 {
            stage_painter.add(warped_outline(
                local,
                STAGE_RADIUS,
                &map,
                Stroke::new(2.5, palette.accent),
            ));
        } else if layout.is_same_app_as_selection(position) {
            let stroke = Stroke::new(1.5, palette.accent.gamma_multiply(0.55 * card_tint.a() as f32 / 255.0));
            stage_painter.add(warped_outline(local, STAGE_RADIUS, &map, stroke));
        }
        let corners = [
            map(local.left_top()),
            map(local.right_top()),
            map(local.right_bottom()),
            map(local.left_bottom()),
        ];
        stage_target(ui, ctx, layout, pointer, corners, position);
    }

    draw_dock(ui, painter, layout, ctx, pointer);
    let secondary = layout
        .selected_item
        .and_then(|position| layout.window(position))
        .map(|item| {
            let siblings = (0..layout.entries.len())
                .filter_map(|position| layout.window(position))
                .filter(|other| same_app(other.get_app_id(), item.get_app_id()))
                .count();
            let mut line = age_sentence(item.last_active(), ctx.now);
            if siblings > 1 {
                line.push_str(&format!(" · {siblings} windows of this app, outlined"));
            }
            line
        });
    draw_caption(ui, painter, layout, ctx, secondary);
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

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

    #[test]
    fn ages_change_unit_exactly_at_a_minute_an_hour_and_a_day() {
        let now = Instant::now() + Duration::from_secs(400_000);
        let at = |secs| now - Duration::from_secs(secs);
        let labels: Vec<String> = [59, 60, 3599, 3600, 86399, 86400]
            .into_iter()
            .map(|secs| age_label(Some(at(secs)), now))
            .collect();
        assert_eq!(labels, ["just now", "1m", "59m", "1h", "23h", "1d"]);
        let sentences: Vec<String> = [59, 60, 3599, 3600, 86399, 86400]
            .into_iter()
            .map(|secs| ago_sentence("Used", at(secs), now))
            .collect();
        assert_eq!(
            sentences,
            [
                "Used just now",
                "Used 1 minute ago",
                "Used 59 minutes ago",
                "Used 1 hour ago",
                "Used 23 hours ago",
                "Used 1 day ago"
            ]
        );
    }

    #[test]
    fn ages_read_naturally() {
        let now = Instant::now() + Duration::from_secs(200_000);
        let ago = |secs| Some(now - Duration::from_secs(secs));
        assert_eq!(age_label(None, now), "");
        assert_eq!(age_label(ago(5), now), "just now");
        assert_eq!(age_label(ago(125), now), "2m");
        assert_eq!(age_label(ago(7200), now), "2h");
        assert_eq!(age_label(ago(190_000), now), "2d");
        assert_eq!(age_sentence(ago(60), now), "Used 1 minute ago");
        assert_eq!(age_sentence(ago(7300), now), "Used 2 hours ago");
        assert_eq!(
            ago_sentence("Closed", now - Duration::from_secs(5), now),
            "Closed just now"
        );
        assert_eq!(
            ago_sentence("Closed", now - Duration::from_secs(180), now),
            "Closed 3 minutes ago"
        );
        assert_eq!(
            ago_sentence("Closed", now - Duration::from_secs(90_000), now),
            "Closed 1 day ago"
        );
    }

    #[test]
    fn far_cards_fade_out_and_darken() {
        assert_eq!(depth_tint(0.0, 3.5, 3.0).a(), 255);
        assert!(depth_tint(1.0, 3.5, 3.0).r() < depth_tint(0.0, 3.5, 3.0).r());
        assert_eq!(depth_tint(7.0, 3.5, 3.0).a(), 0);
    }
}
