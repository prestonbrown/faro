//! Builders shared by the `gui_state` tests.

use super::*;

pub(super) fn state_with(windows: &[(&str, &str)]) -> GuiState {
    let mut state = GuiState::default();
    for (id, (title, app_id)) in windows.iter().enumerate() {
        state.add_item(id as u32);
        state.update_item_title(id as u32, title.to_string());
        state.update_item_app_id(id as u32, app_id.to_string());
    }
    state
}

pub(super) fn many(count: usize) -> Vec<(String, String)> {
    (0..count).map(|i| (format!("window {i}"), format!("app{i}"))).collect()
}

pub(super) fn refs(windows: &[(String, String)]) -> Vec<(&str, &str)> {
    windows.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect()
}

/// Three windows (ids 0-2), two pinned apps (one running) and two closed windows.
pub(super) fn state_with_sections(style: Style) -> GuiState {
    let mut state = state_with(&[("a", "x"), ("b", "y"), ("c", "z"), ("gone1", "g1"), ("gone2", "g2")]);
    state.remove_item(3);
    state.remove_item(4);
    state.set_pinned(vec![PinnedApp::new("y", "Why"), PinnedApp::new("p", "Pee")]);
    state.set_style_override(Some(style));
    state.set_monitor_width(2560);
    state
}

pub(super) fn entry_list(state: &mut GuiState) -> Vec<Entry> {
    state.calculate_layout().entries.to_vec()
}
