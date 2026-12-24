use std::{
    collections::HashMap,
    hash::Hash,
    sync::{Arc, Mutex},
};

use fast_image_resize::{
    PixelType, Resizer,
    images::{Image, ImageRef},
};
use image::DynamicImage;
use tokio::sync::{
    Semaphore,
    mpsc::{self, UnboundedReceiver, UnboundedSender},
};

/// Most blocking jobs one worker (a resizer, the icon lookup) runs at once. A
/// burst waits for a slot instead of occupying a thread of the blocking pool each.
pub const BLOCKING_JOBS: usize = 2;

/// Runs `job` on a blocking-pool thread once one of `slots` is free, so the
/// daemon loop and the async workers never do file or CPU work themselves.
pub async fn run_blocking<R: Send + 'static>(
    slots: Arc<Semaphore>,
    job: impl FnOnce() -> R + Send + 'static,
) -> Option<R> {
    let permit = slots.acquire_owned().await.ok()?;
    tokio::task::spawn_blocking(move || {
        // The daemon loop is ahead of other programs while it draws, and new threads inherit that.
        crate::sched::drop_favor();
        let result = job();
        drop(permit);
        result
    })
    .await
    .ok()
}

/// The newest request per key. A later request for a key replaces one that
/// has not started, so a burst for one key holds a single source image, and
/// each request is numbered so that results can be ordered.
#[derive(Debug)]
struct Pending<K, J> {
    next_sequence: u64,
    jobs: HashMap<K, (u64, J)>,
}

impl<K: Hash + Eq + Clone, J> Pending<K, J> {
    fn new() -> Self {
        Self {
            next_sequence: 0,
            jobs: HashMap::new(),
        }
    }

    /// Stores `job` as the newest for `key`, dropping an unstarted older one.
    fn submit(&mut self, key: K, job: J) {
        self.next_sequence += 1;
        self.jobs.insert(key, (self.next_sequence, job));
    }

    fn take(&mut self, key: &K) -> Option<(u64, J)> {
        self.jobs.remove(key)
    }
}

/// Which results may still be shown: one older than what was already shown
/// for its key lost the race with a newer request.
#[derive(Debug)]
struct Delivered<K>(HashMap<K, u64>);

impl<K: Hash + Eq + Clone> Delivered<K> {
    fn accept(&mut self, key: &K, sequence: u64) -> bool {
        match self.0.get(key) {
            Some(&seen) if seen >= sequence => false,
            _ => {
                self.0.insert(key.clone(), sequence);
                true
            }
        }
    }
}

enum Source {
    Rgba(DynamicImage),
    Rgb(Vec<u8>, u32),
}

struct Job {
    source: Source,
    destination: (u32, u32),
}

/// Scales images on the blocking pool. Per key, only the newest request is
/// resized and an older result never replaces a newer one.
#[derive(Debug)]
pub struct ImageResizer<T: Hash + Eq + Clone + Send + 'static> {
    pending: Arc<Mutex<Pending<T, Job>>>,
    slots: Arc<Semaphore>,
    delivered: Delivered<T>,
    sender: UnboundedSender<(T, u64, Image<'static>)>,
    receiver: UnboundedReceiver<(T, u64, Image<'static>)>,
}

impl std::fmt::Debug for Job {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Job").field("destination", &self.destination).finish()
    }
}

impl<T: Hash + Eq + Clone + Send + 'static> Default for ImageResizer<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Hash + Eq + Clone + Send + 'static> ImageResizer<T> {
    pub fn new() -> Self {
        let (sender, receiver) = mpsc::unbounded_channel();
        Self {
            pending: Arc::new(Mutex::new(Pending::new())),
            slots: Arc::new(Semaphore::new(BLOCKING_JOBS)),
            delivered: Delivered(HashMap::new()),
            sender,
            receiver,
        }
    }

    pub fn resize_image(&mut self, key: T, src_image: DynamicImage, destination: (u32, u32)) {
        self.submit(
            key,
            Job {
                source: Source::Rgba(src_image),
                destination,
            },
        );
    }

    pub fn resize_rgb_pixels(&mut self, key: T, source: (Vec<u8>, u32), destination: (u32, u32)) {
        let (pixels, width) = source;
        self.submit(
            key,
            Job {
                source: Source::Rgb(pixels, width),
                destination,
            },
        );
    }

    fn submit(&mut self, key: T, job: Job) {
        self.pending.lock().unwrap().submit(key.clone(), job);
        let pending = self.pending.clone();
        let sender = self.sender.clone();
        let slots = self.slots.clone();
        tokio::spawn(async move {
            let started = run_blocking(slots, move || {
                // A newer request for the key may have taken this one's place.
                let (sequence, job) = pending.lock().unwrap().take(&key)?;
                Some((key, sequence, job.run()?))
            })
            .await;
            if let Some(Some(result)) = started {
                let _ = sender.send(result);
            }
        });
    }

    pub async fn recv(&mut self) -> Option<(T, Image<'static>)> {
        loop {
            let (key, sequence, image) = self.receiver.recv().await?;
            if self.delivered.accept(&key, sequence) {
                return Some((key, image));
            }
        }
    }
}

impl Job {
    fn run(self) -> Option<Image<'static>> {
        let (dst_width, dst_height) = self.destination;
        let mut resizer = Resizer::new();
        match self.source {
            Source::Rgba(src_image) => {
                tracing::trace!(
                    "attempting to resize image! {}x{} => {}x{}",
                    src_image.width(),
                    src_image.height(),
                    dst_width,
                    dst_height
                );
                let mut dst_image = Image::new(dst_width, dst_height, PixelType::U8x4);
                if let Err(err) = resizer.resize(&src_image, &mut dst_image, None) {
                    tracing::warn!("failed to resize image! {}", err);
                    return None;
                }
                Some(dst_image)
            }
            Source::Rgb(pixels, width) => {
                let height = pixels.len() as u32 / width / 3;
                let src_image = match ImageRef::new(width, height, &pixels, PixelType::U8x3) {
                    Ok(image_ref) => image_ref,
                    Err(err) => {
                        tracing::warn!("Failed to read pixels as image: {}", err);
                        return None;
                    }
                };
                tracing::debug!(
                    "attempting to resize image! {}x{} => {}x{}",
                    width,
                    height,
                    dst_width,
                    dst_height
                );
                let mut dst_image = Image::new(dst_width, dst_height, PixelType::U8x3);
                if let Err(err) = resizer.resize(&src_image, &mut dst_image, None) {
                    tracing::warn!("failed to resize image! {}", err);
                    return None;
                }
                Some(dst_image)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_newer_request_replaces_one_that_has_not_started() {
        let mut pending = Pending::new();
        pending.submit("a", "old");
        pending.submit("b", "other key");
        pending.submit("a", "new");
        assert_eq!(pending.take(&"a").map(|(_, job)| job), Some("new"));
        assert!(pending.take(&"a").is_none(), "the replaced request must not run");
        assert_eq!(pending.take(&"b").map(|(_, job)| job), Some("other key"));
    }

    #[test]
    fn a_result_older_than_one_already_shown_for_its_key_is_refused() {
        let mut pending = Pending::new();
        pending.submit("a", ());
        let (first, _) = pending.take(&"a").unwrap();
        pending.submit("a", ());
        let (second, _) = pending.take(&"a").unwrap();
        pending.submit("b", ());
        let (other, _) = pending.take(&"b").unwrap();

        let mut delivered = Delivered(HashMap::new());
        assert!(delivered.accept(&"a", second));
        assert!(!delivered.accept(&"a", first), "older after newer");
        assert!(!delivered.accept(&"a", second), "the same result twice");
        assert!(delivered.accept(&"b", other), "another key is independent");
    }

    #[tokio::test]
    async fn a_late_older_result_is_skipped_on_receive() {
        let mut resizer = ImageResizer::default();
        for (key, sequence, width) in [("a", 2, 20), ("a", 1, 10), ("b", 3, 30)] {
            let image = Image::new(width, 1, PixelType::U8x3);
            resizer.sender.send((key, sequence, image)).unwrap();
        }
        let mut shown = Vec::new();
        for _ in 0..2 {
            let (key, image) = resizer.recv().await.unwrap();
            shown.push((key, image.width()));
        }
        assert_eq!(shown, [("a", 20), ("b", 30)]);
    }

    #[tokio::test]
    async fn blocking_jobs_wait_for_a_free_slot() {
        let slots = Arc::new(Semaphore::new(1));
        let held = slots.clone().acquire_owned().await.unwrap();
        let job = tokio::spawn(run_blocking(slots, || 7));
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        assert!(!job.is_finished(), "no slot is free");
        drop(held);
        assert_eq!(job.await.unwrap(), Some(7));
    }

    fn rgb(width: u32, height: u32) -> (Vec<u8>, u32) {
        (vec![100; (width * height * 3) as usize], width)
    }

    #[tokio::test]
    async fn a_burst_for_one_key_resizes_only_the_newest_capture() {
        let mut resizer = ImageResizer::new();
        // Nothing runs until this task awaits, so the whole burst is queued first.
        for width in 10..60 {
            resizer.resize_rgb_pixels(7u32, rgb(40, 40), (width, 5));
        }
        let (key, image) = resizer.recv().await.unwrap();
        assert_eq!((key, image.width()), (7, 59));
        let more = tokio::time::timeout(std::time::Duration::from_millis(300), resizer.recv()).await;
        assert!(more.is_err(), "superseded captures must not produce results");
    }

    #[tokio::test]
    async fn different_keys_each_get_their_result() {
        let mut resizer = ImageResizer::new();
        for key in 0..5u32 {
            resizer.resize_rgb_pixels(key, rgb(8, 8), (key + 1, 2));
        }
        let mut widths = Vec::new();
        for _ in 0..5 {
            let (key, image) = resizer.recv().await.unwrap();
            widths.push((key, image.width()));
        }
        widths.sort();
        assert_eq!(widths, vec![(0, 1), (1, 2), (2, 3), (3, 4), (4, 5)]);
    }

    #[tokio::test]
    async fn blocking_work_never_runs_on_the_async_workers() {
        let slots = Arc::new(Semaphore::new(1));
        let name = run_blocking(slots, || std::thread::current().name().map(str::to_owned))
            .await
            .unwrap();
        assert_ne!(name.as_deref(), std::thread::current().name());
    }
}
