use anyhow::bail;
use smithay_client_toolkit::{
    reexports::client::protocol::wl_shm::Format,
    seat::{
        keyboard::{KeyEvent, Keysym, Modifiers},
        pointer::{PointerEvent, PointerEventKind},
    },
    shell::wlr_layer::LayerSurfaceConfigure,
    shm::slot::Buffer,
};

#[derive(Debug)]
pub enum WaylandClientEvent {
    LayerShellConfigure(LayerSurfaceConfigure),
    /// The compositor closed the switcher's layer surface; it will draw nothing more.
    LayerShellClosed,
    Egui(Vec<egui::Event>),
    ModifierChange,
    PaintRequest,
    ScaleChanged(f32),
    TopLevelAdded(u32),
    TopLevelActivated(u32),
    TopLevelTitleUpdate(u32, String),
    TopLevelAppIdUpdate(u32, String),
    TopLevelRemoved(u32),
    ScreencopyDone(u32, Buffer, Format),
    /// A capture ended without a picture.
    CaptureFailed(u32),
    /// The compositor granted the token asked for with `request_activation_token`.
    ActivationToken(String),
}

impl WaylandClientEvent {
    fn to_egui_modifier(modifiers: Modifiers) -> egui::Modifiers {
        egui::Modifiers {
            alt: modifiers.alt,
            ctrl: modifiers.ctrl,
            shift: modifiers.shift,
            mac_cmd: false,
            command: modifiers.ctrl,
        }
    }

    fn to_egui_button(button: u32) -> egui::PointerButton {
        match button {
            272 => egui::PointerButton::Primary,
            273 => egui::PointerButton::Secondary,
            274 => egui::PointerButton::Middle,
            _ => egui::PointerButton::Extra1,
        }
    }

    fn to_egui_pos2(position: (f64, f64)) -> egui::Pos2 {
        egui::Pos2 {
            x: position.0 as f32,
            y: position.1 as f32,
        }
    }

    pub fn from_wl_pointer_events(pointer_events: &[PointerEvent], modifiers: Modifiers) -> anyhow::Result<Self> {
        let modifiers = Self::to_egui_modifier(modifiers);
        let events: Vec<_> = pointer_events
            .iter()
            .filter_map(|event| match event.kind {
                PointerEventKind::Motion { .. } => Some(egui::Event::PointerMoved(Self::to_egui_pos2(event.position))),
                PointerEventKind::Press { button, .. } => Some(egui::Event::PointerButton {
                    pos: Self::to_egui_pos2(event.position),
                    button: Self::to_egui_button(button),
                    pressed: true,
                    modifiers,
                }),
                PointerEventKind::Release { button, .. } => Some(egui::Event::PointerButton {
                    pos: Self::to_egui_pos2(event.position),
                    button: Self::to_egui_button(button),
                    pressed: false,
                    modifiers,
                }),
                _ => None,
            })
            .collect();

        if events.is_empty() {
            bail!("no relevant pointer events to send!");
        }
        Ok(Self::Egui(events))
    }

    pub fn from_wl_key_event(
        key_event: KeyEvent,
        pressed: bool,
        repeat: bool,
        modifiers: Modifiers,
    ) -> anyhow::Result<Self> {
        let modifiers = Self::to_egui_modifier(modifiers);

        let key = match key_event.keysym {
            Keysym::BackSpace => egui::Key::Backspace,
            Keysym::Up => egui::Key::ArrowUp,
            Keysym::Down => egui::Key::ArrowDown,
            Keysym::Left => egui::Key::ArrowLeft,
            Keysym::Right => egui::Key::ArrowRight,
            Keysym::Tab | Keysym::ISO_Left_Tab => egui::Key::Tab,
            Keysym::Return | Keysym::KP_Enter => egui::Key::Enter,
            Keysym::Escape => egui::Key::Escape,
            // Alt+` cycles one app's windows; without Alt the key types into
            // the search. Shift+` reports the tilde keysym, and layouts where
            // grave is a dead key report the dead keysyms.
            Keysym::grave | Keysym::asciitilde | Keysym::dead_grave | Keysym::dead_tilde if modifiers.alt => {
                egui::Key::Backtick
            }
            _ => {
                let text = key_event.utf8.filter(|t| pressed && !t.chars().any(char::is_control));
                match text {
                    Some(text) if !text.is_empty() => return Ok(Self::Egui(vec![egui::Event::Text(text)])),
                    _ => bail!("keyboard event not mapped"),
                }
            }
        };

        let event = egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat,
            modifiers,
        };

        Ok(Self::Egui(vec![event]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(keysym: Keysym, utf8: &str, alt: bool) -> Vec<egui::Event> {
        let event = KeyEvent {
            time: 0,
            raw_code: 0,
            keysym,
            utf8: Some(utf8.into()),
        };
        let modifiers = Modifiers {
            alt,
            ..Default::default()
        };
        match WaylandClientEvent::from_wl_key_event(event, true, false, modifiers) {
            Ok(WaylandClientEvent::Egui(events)) => events,
            _ => Vec::new(),
        }
    }

    fn is_backtick(events: &[egui::Event]) -> bool {
        matches!(
            events,
            [egui::Event::Key {
                key: egui::Key::Backtick,
                ..
            }]
        )
    }

    #[test]
    fn grave_cycles_with_alt_and_types_without_it() {
        assert!(is_backtick(&key(Keysym::grave, "`", true)));
        assert!(is_backtick(&key(Keysym::dead_grave, "", true)));
        assert!(matches!(&key(Keysym::grave, "`", false)[..], [egui::Event::Text(t)] if t == "`"));
        assert!(matches!(&key(Keysym::asciitilde, "~", false)[..], [egui::Event::Text(t)] if t == "~"));
    }
}
