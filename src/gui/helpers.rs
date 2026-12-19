//! Text, age labels and icons shared by every style, and one entry's view model.

use super::*;

/// What every style's drawing needs besides the layout.
pub(super) struct DrawCtx<'a> {
    pub(super) icons: &'a HashMap<String, TextureHandle>,
    pub(super) events: &'a UnboundedSender<GuiEvent>,
    pub(super) palette: Palette,
    pub(super) now: Instant,
}

impl DrawCtx<'_> {
    pub(super) fn send(&self, event: GuiEvent) {
        self.events.send(event).unwrap();
    }

    pub(super) fn icon(&self, item: &Item) -> Option<&TextureHandle> {
        self.icons.get(item.get_app_id())
    }

    fn icon_for(&self, app_id: &str) -> Option<&TextureHandle> {
        self.icons.get(app_id)
    }
}

#[derive(Default)]
pub(super) struct PointerState {
    pub(super) hovered_item: Option<usize>,
    pub(super) pointing: bool,
}

pub(super) fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

pub(super) fn ease_out_cubic(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// A layout job of at most `max_rows` lines that ends in an ellipsis when
/// the text doesn't fit `max_width`.
pub(super) fn text_job(
    text: &str,
    font: FontId,
    color: Color32,
    max_width: f32,
    max_rows: usize,
    halign: Align,
) -> LayoutJob {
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
pub(super) fn highlight_match(mut job: LayoutJob, query: &str, color: Color32) -> LayoutJob {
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
pub(super) fn paint_text(ui: &Ui, painter: &Painter, pos: Pos2, job: LayoutJob) -> Rect {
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
pub(super) fn age_label(last_active: Option<Instant>, now: Instant) -> String {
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

pub(super) fn age_sentence(last_active: Option<Instant>, now: Instant) -> String {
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

pub(super) fn paint_icon(ui: &Ui, icon: &TextureHandle, rect: Rect) {
    Image::from_texture((icon.id(), rect.size())).paint_at(ui, rect);
}

/// Icon color for closed windows.
const DIMMED_ICON: Color32 = Color32::from_gray(120);

/// An app's icon, or a rounded tile with the label's initial when it has
/// none. `dimmed` fades both.
pub(super) fn paint_app_icon(
    ui: &Ui,
    painter: &Painter,
    ctx: &DrawCtx,
    app_id: &str,
    label: &str,
    rect: Rect,
    dimmed: bool,
) {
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
pub(super) fn paint_icon_or_initial(ui: &Ui, painter: &Painter, ctx: &DrawCtx, item: &Item, rect: Rect) {
    paint_app_icon(ui, painter, ctx, item.get_app_id(), item.get_title(), rect, false);
}

/// How a pinned app or closed window is drawn, in any layout.
pub(super) struct EntryView<'a> {
    pub(super) app_id: &'a str,
    pub(super) label: &'a str,
    /// Second line: when it was closed.
    pub(super) detail: Option<String>,
    pub(super) dimmed: bool,
    /// A pinned app that has an open window.
    pub(super) running: bool,
}

/// The view of the entry at `position`; `None` for windows.
pub(super) fn entry_view<'a>(layout: &'a LayoutResult, ctx: &DrawCtx, position: usize) -> Option<EntryView<'a>> {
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

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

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
}
