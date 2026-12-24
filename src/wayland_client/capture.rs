//! Screen capture of one window and the conversion of its buffer to RGB.

use super::*;

/// One in-flight capture of a single toplevel: source, session and (once the
/// compositor has sent its buffer constraints) the frame being copied into.
#[derive(Debug)]
pub(super) struct CaptureState {
    source: ExtImageCaptureSourceV1,
    session: ExtImageCopyCaptureSessionV1,
    frame: Option<ExtImageCopyCaptureFrameV1>,
    width: i32,
    height: i32,
    format: Option<Format>,
    buffer: Option<Buffer>,
}

impl CaptureState {
    fn destroy(self) {
        if let Some(frame) = self.frame {
            frame.destroy();
        }
        self.session.destroy();
        self.source.destroy();
    }
}

/// Lower is better. Every format here is 4 bytes per pixel.
fn shm_format_rank(format: Format) -> Option<u8> {
    match format {
        Format::Argb8888 => Some(0),
        Format::Xrgb8888 => Some(1),
        Format::Abgr8888 => Some(2),
        Format::Xbgr8888 => Some(3),
        _ => None,
    }
}

/// Converts a captured buffer to packed RGB, 3 bytes per pixel. `None` for a format
/// `shm_format_rank` never picks.
pub fn capture_to_rgb(format: Format, bytes: &[u8]) -> Option<Vec<u8>> {
    fn convert(bytes: &[u8], order: impl Fn(&[u8; 4]) -> [u8; 3]) -> Vec<u8> {
        let (pixels, _) = bytes.as_chunks();
        let mut rgb = vec![0; pixels.len() * 3];
        for (to, from) in rgb.as_chunks_mut().0.iter_mut().zip(pixels) {
            *to = order(from);
        }
        rgb
    }
    shm_format_rank(format)?;
    match format {
        // Little-endian words: the bytes in memory run blue, green, red, then alpha or padding.
        Format::Argb8888 | Format::Xrgb8888 => Some(convert(bytes, |p| [p[2], p[1], p[0]])),
        Format::Abgr8888 | Format::Xbgr8888 => Some(convert(bytes, |p| [p[0], p[1], p[2]])),
        _ => None,
    }
}

impl WaylandClient {
    /// Starts a one-shot capture of a toplevel's own contents. Works for windows
    /// that are covered, minimized or on another workspace. A capture already in
    /// flight for the same window is left to finish.
    pub fn capture_toplevel(&mut self, id: u32, queue_handle: &QueueHandle<Self>) {
        if self.captures.contains_key(&id) {
            return;
        }
        let Some(toplevel) = self.toplevels.get(&id) else {
            return;
        };

        let source = self
            .capture_source_manager
            .create_source(&toplevel.ext, queue_handle, ());
        let session = self.copy_capture_manager.create_session(
            &source,
            ext_image_copy_capture_manager_v1::Options::empty(),
            queue_handle,
            id,
        );

        self.captures.insert(
            id,
            CaptureState {
                source,
                session,
                frame: None,
                width: 0,
                height: 0,
                format: None,
                buffer: None,
            },
        );
    }

    /// Gives up on a window's capture, if one is running.
    pub(super) fn end_capture(&mut self, id: u32) {
        if let Some(capture) = self.captures.remove(&id) {
            capture.destroy();
            self.wl_tx.send(WaylandClientEvent::CaptureFailed(id)).unwrap();
        }
    }
}

impl Dispatch<ExtImageCopyCaptureSessionV1, u32> for WaylandClient {
    fn event(
        state: &mut Self,
        session: &ExtImageCopyCaptureSessionV1,
        event: ext_image_copy_capture_session_v1::Event,
        id: &u32,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        use ext_image_copy_capture_session_v1::Event;

        let id = *id;
        let Some(capture) = state.captures.get_mut(&id) else {
            return;
        };
        if capture.session != *session {
            return;
        }

        match event {
            Event::BufferSize { width, height } => {
                capture.width = width as i32;
                capture.height = height as i32;
            }
            Event::ShmFormat {
                format: WEnum::Value(format),
            } => {
                let Some(rank) = shm_format_rank(format) else {
                    return;
                };
                if capture
                    .format
                    .and_then(shm_format_rank)
                    .is_none_or(|current| rank < current)
                {
                    capture.format = Some(format);
                }
            }
            Event::Done => {
                if capture.frame.is_some() {
                    return;
                }
                let (width, height) = (capture.width, capture.height);
                let Some(format) = capture.format.filter(|_| width > 0 && height > 0) else {
                    debug!("capture {}: no usable shm format or size", id);
                    state.end_capture(id);
                    return;
                };

                let Ok((buffer, _)) = state.pool.create_buffer(width, height, width * 4, format) else {
                    tracing::error!("could not create capture buffer from pool");
                    state.end_capture(id);
                    return;
                };

                let capture = state.captures.get_mut(&id).unwrap();
                let frame = capture.session.create_frame(qh, id);
                frame.attach_buffer(buffer.wl_buffer());
                frame.damage_buffer(0, 0, width, height);
                frame.capture();
                capture.frame = Some(frame);
                capture.buffer = Some(buffer);
            }
            Event::Stopped => state.end_capture(id),
            _ => (),
        }
    }
}

impl Dispatch<ExtImageCopyCaptureFrameV1, u32> for WaylandClient {
    fn event(
        state: &mut Self,
        frame: &ExtImageCopyCaptureFrameV1,
        event: ext_image_copy_capture_frame_v1::Event,
        id: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use ext_image_copy_capture_frame_v1::Event;

        let id = *id;
        if state
            .captures
            .get(&id)
            .is_none_or(|capture| capture.frame.as_ref() != Some(frame))
        {
            return;
        }

        match event {
            Event::Ready => {
                let mut capture = state.captures.remove(&id).unwrap();
                if let (Some(buffer), Some(format)) = (capture.buffer.take(), capture.format) {
                    state
                        .wl_tx
                        .send(WaylandClientEvent::ScreencopyDone(id, buffer, format))
                        .unwrap();
                }
                capture.destroy();
            }
            Event::Failed { reason } => {
                debug!("capture {} failed: {:?}", id, reason);
                state.end_capture(id);
            }
            _ => (),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_pickable_format_converts_to_rgb_channel_order() {
        // One pixel, bytes as they sit in memory.
        assert_eq!(
            capture_to_rgb(Format::Argb8888, &[30, 20, 10, 255]),
            Some(vec![10, 20, 30])
        );
        assert_eq!(
            capture_to_rgb(Format::Xrgb8888, &[30, 20, 10, 0]),
            Some(vec![10, 20, 30])
        );
        assert_eq!(
            capture_to_rgb(Format::Abgr8888, &[10, 20, 30, 255]),
            Some(vec![10, 20, 30])
        );
        assert_eq!(
            capture_to_rgb(Format::Xbgr8888, &[10, 20, 30, 0]),
            Some(vec![10, 20, 30])
        );
    }

    #[test]
    fn several_pixels_convert_in_order() {
        let bytes = [3, 2, 1, 0, 6, 5, 4, 0];
        assert_eq!(capture_to_rgb(Format::Xrgb8888, &bytes), Some(vec![1, 2, 3, 4, 5, 6]));
    }

    #[test]
    fn a_format_the_picker_never_chooses_is_skipped() {
        assert_eq!(capture_to_rgb(Format::Bgr888, &[1, 2, 3]), None);
        assert_eq!(capture_to_rgb(Format::Rgb565, &[1, 2]), None);
    }
}
