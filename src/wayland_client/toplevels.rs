//! Tracking the open windows: the toplevel protocol events and activating or closing one.

use super::*;

#[derive(Debug)]
pub(super) struct Toplevel {
    pub(super) ext: ExtForeignToplevelHandleV1,
    cosmic: ZcosmicToplevelHandleV1,
}

impl WaylandClient {
    pub fn activate_window(&mut self, id: u32) {
        let Some(toplevel) = self.toplevels.get(&id) else {
            return;
        };

        tracing::debug!("activating window {}", id);

        if let Some(seat) = &self.seat_state.seats().next() {
            self.toplevel_manager.activate(&toplevel.cosmic, seat);
        };
    }

    pub fn close_window(&mut self, id: u32) {
        if let Some(toplevel) = self.toplevels.get(&id) {
            self.toplevel_manager.close(&toplevel.cosmic);
        }
    }

    pub fn toplevel_ids(&self) -> Vec<u32> {
        self.toplevels.keys().copied().collect()
    }
}

impl Dispatch<ZcosmicToplevelInfoV1, ()> for WaylandClient {
    fn event(
        _: &mut Self,
        _: &ZcosmicToplevelInfoV1,
        _: zcosmic_toplevel_info_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }

    // The deprecated v1 `toplevel` event is never sent at v2+, but its child
    // object still needs a declared type.
    client::event_created_child!(WaylandClient, ZcosmicToplevelInfoV1, [
        zcosmic_toplevel_info_v1::EVT_TOPLEVEL_OPCODE => (ZcosmicToplevelHandleV1, 0)
    ]);
}

impl Dispatch<ExtForeignToplevelListV1, ()> for WaylandClient {
    fn event(
        state: &mut Self,
        _: &ExtForeignToplevelListV1,
        event: ext_foreign_toplevel_list_v1::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        use ext_foreign_toplevel_list_v1::Event;

        match event {
            Event::Toplevel { toplevel } => {
                let id = toplevel.id().protocol_id();
                let cosmic = state.toplevel_info.get_cosmic_toplevel(&toplevel, qh, id);
                state.toplevels.insert(id, Toplevel { ext: toplevel, cosmic });
                state.wl_tx.send(WaylandClientEvent::TopLevelAdded(id)).unwrap();
            }
            Event::Finished => {
                for (_, toplevel) in state.toplevels.drain() {
                    toplevel.cosmic.destroy();
                    toplevel.ext.destroy();
                }
            }
            _ => (),
        }
    }

    client::event_created_child!(WaylandClient, ExtForeignToplevelListV1, [
        ext_foreign_toplevel_list_v1::EVT_TOPLEVEL_OPCODE => (ExtForeignToplevelHandleV1, ())
    ]);
}

impl Dispatch<ExtForeignToplevelHandleV1, ()> for WaylandClient {
    fn event(
        state: &mut Self,
        handle: &ExtForeignToplevelHandleV1,
        event: ext_foreign_toplevel_handle_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use ext_foreign_toplevel_handle_v1::Event;

        let id = handle.id().protocol_id();

        let client_event = match event {
            Event::Title { title } => WaylandClientEvent::TopLevelTitleUpdate(id, title),
            Event::AppId { app_id } => WaylandClientEvent::TopLevelAppIdUpdate(id, app_id),
            Event::Closed => {
                state.end_capture(id);
                if state.active_toplevel == Some(id) {
                    state.active_toplevel = None;
                }
                if let Some(toplevel) = state.toplevels.remove(&id) {
                    toplevel.cosmic.destroy();
                    toplevel.ext.destroy();
                }
                WaylandClientEvent::TopLevelRemoved(id)
            }
            _ => return,
        };

        state.wl_tx.send(client_event).unwrap();
    }
}

impl Dispatch<ZcosmicToplevelHandleV1, u32> for WaylandClient {
    fn event(
        state: &mut Self,
        _: &ZcosmicToplevelHandleV1,
        event: zcosmic_toplevel_handle_v1::Event,
        id: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let zcosmic_toplevel_handle_v1::Event::State { state: window_state } = event else {
            return;
        };

        if became_active(&window_state, state.active_toplevel, *id) {
            state.active_toplevel = Some(*id);
            state.wl_tx.send(WaylandClientEvent::TopLevelActivated(*id)).unwrap();
        }
    }
}

/// Whether a toplevel's state list makes it the newly active window. State is
/// re-sent on every change (maximize, workspace...); only a change of which
/// window is active counts.
fn became_active(window_state: &[u8], active: Option<u32>, id: u32) -> bool {
    let activated = zcosmic_toplevel_handle_v1::State::Activated as u32;
    let is_active = window_state
        .chunks_exact(4)
        .any(|bytes| u32::from_ne_bytes(bytes.try_into().unwrap()) == activated);
    is_active && active != Some(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state_list(states: &[zcosmic_toplevel_handle_v1::State]) -> Vec<u8> {
        states.iter().flat_map(|s| (*s as u32).to_ne_bytes()).collect()
    }

    #[test]
    fn a_window_whose_state_lists_activated_becomes_active() {
        use zcosmic_toplevel_handle_v1::State;
        let list = state_list(&[State::Maximized, State::Activated]);
        assert!(became_active(&list, None, 7));
        assert!(became_active(&list, Some(3), 7));
    }

    #[test]
    fn a_state_list_without_activated_does_not_activate() {
        use zcosmic_toplevel_handle_v1::State;
        assert!(!became_active(&state_list(&[State::Maximized]), None, 7));
        assert!(!became_active(&[], None, 7));
    }

    #[test]
    fn the_window_that_is_already_active_is_not_activated_again() {
        use zcosmic_toplevel_handle_v1::State;
        assert!(!became_active(&state_list(&[State::Activated]), Some(7), 7));
    }
}
