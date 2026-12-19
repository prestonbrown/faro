//! The things the switcher lists (windows, pinned apps, closed windows), how
//! entries refer to them, and what choosing one does.

use super::*;

#[derive(Default)]
pub struct Item {
    pub id: u32,
    pub(super) title: String,
    pub(super) app_id: String,
    pub(super) preview: Option<(TextureHandle, [usize; 2])>,
    /// When the window last became active while the daemon was running.
    pub(super) last_active: Option<Instant>,
}

impl Item {
    pub(super) fn new(id: u32) -> Self {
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
    pub(super) fn match_rank(&self, query: &str) -> Option<u8> {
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
pub(super) const CLOSED_LIMIT: usize = 5;

/// An app listed in the config's `pinned` array.
pub struct PinnedApp {
    pub(super) app_id: String,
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

    pub(super) fn matches(&self, query: &str) -> bool {
        any_contains(query, [&self.name, &self.app_id])
    }
}

/// A window that was closed while the daemon was running.
pub struct ClosedWindow {
    pub(super) app_id: String,
    pub(super) title: String,
    pub(super) closed_at: Instant,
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

    pub(super) fn matches(&self, query: &str) -> bool {
        any_contains(query, [&self.title, &self.app_id])
    }

    pub(super) fn is(&self, app_id: &str, title: &str) -> bool {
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
pub(super) enum SelectionKey {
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
pub(super) fn latest_window<'a>(items: &'a [Item], app_id: &str) -> Option<&'a Item> {
    items.iter().find(|w| same_app(&w.app_id, app_id))
}

pub(super) fn activation_for(
    items: &[Item],
    pinned: &[PinnedApp],
    closed: &[ClosedWindow],
    entry: Entry,
) -> Activation {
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
pub(super) fn style_has_sections(style: Style) -> bool {
    matches!(style, Style::Grid | Style::Icons | Style::List)
}

pub(super) trait ItemVecExt {
    fn with_id(&mut self, id: u32, f: impl FnOnce(&mut Item));
}

impl ItemVecExt for Vec<Item> {
    fn with_id(&mut self, id: u32, f: impl FnOnce(&mut Item)) {
        if let Some(item) = self.iter_mut().find(|item| item.id == id) {
            f(item)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
