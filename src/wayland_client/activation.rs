//! Asking the compositor for an activation token.

use super::*;

impl WaylandClient {
    /// Asks the compositor for a focus token on behalf of the open switcher.
    /// It arrives as `WaylandClientEvent::ActivationToken`. Returns false when
    /// no request could be made (no protocol support, or no surface), so the
    /// caller should go on without one.
    pub fn request_activation_token(&self, queue_handle: &QueueHandle<Self>, app_id: &str) -> bool {
        let (Some(manager), Some(surfaces)) = (&self.activation_manager, &self.surfaces) else {
            return false;
        };
        let request = manager.get_activation_token(queue_handle, ());
        request.set_app_id(app_id.to_owned());
        request.set_surface(&surfaces.wl_surface);
        if let (Some(seat), Some(serial)) = (self.seat_state.seats().next(), self.input_serial) {
            request.set_serial(serial, &seat);
        }
        request.commit();
        true
    }
}

impl Dispatch<XdgActivationTokenV1, ()> for WaylandClient {
    fn event(
        state: &mut Self,
        token: &XdgActivationTokenV1,
        event: xdg_activation_token_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let xdg_activation_token_v1::Event::Done { token: value } = event else {
            return;
        };
        debug!("activation token granted");
        token.destroy();
        let _ = state.wl_tx.send(WaylandClientEvent::ActivationToken(value));
    }
}
