//! The search query and which entries it shows.

use super::*;

impl GuiState {
    /// What `query` (already lowercase) shows in the current style, in display
    /// order. Without a query the pinned apps come first; with one, matches
    /// rank open windows, then pinned apps, then closed windows.
    pub(super) fn entries_for(&self, query: &str) -> Vec<Entry> {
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gui_state::test_support::*;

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
}
