//! Timelapse: a small picture of the canvas after each finished change,
//! written as numbered JPEG files on a thread of its own so drawing never
//! waits for it. Apps play the frames back or turn them into a video.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread::JoinHandle;

use crossbeam_channel::{Sender, TrySendError};
use image::ImageEncoder;
use image::codecs::jpeg::JpegEncoder;

/// Frames written but not yet on disk before new ones are dropped.
const QUEUE: usize = 6;
const QUALITY: u8 = 85;

struct Frame {
    index: u32,
    width: u32,
    height: u32,
    /// Straight RGBA8.
    rgba: Vec<u8>,
}

/// Writes frames on its own thread. Dropping it finishes the queued frames.
pub(crate) struct Recorder {
    tx: Option<Sender<Frame>>,
    thread: Option<JoinHandle<()>>,
    next: u32,
    pub(crate) max_side: u32,
    written: Arc<AtomicU32>,
}

/// The file name of frame `index`.
pub fn frame_name(index: u32) -> String {
    format!("frame_{index:06}.jpg")
}

fn frame_number(name: &str) -> Option<u32> {
    name.strip_prefix("frame_")?
        .strip_suffix(".jpg")?
        .parse()
        .ok()
}

/// The frames in `dir`, oldest first. A missing folder has none.
pub fn timelapse_frames(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut found: Vec<(u32, PathBuf)> = match std::fs::read_dir(dir) {
        Ok(entries) => entries
            .filter_map(Result::ok)
            .filter_map(|e| {
                let n = frame_number(e.file_name().to_str()?)?;
                Some((n, e.path()))
            })
            .collect(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e),
    };
    found.sort_by_key(|(n, _)| *n);
    Ok(found.into_iter().map(|(_, p)| p).collect())
}

fn write_frame(dir: &Path, f: &Frame) -> std::io::Result<()> {
    let rgb: Vec<u8> = f
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[0], p[1], p[2]])
        .collect();
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, QUALITY)
        .write_image(&rgb, f.width, f.height, image::ExtendedColorType::Rgb8)
        .map_err(std::io::Error::other)?;
    // Written whole, then renamed, so a reader never sees half a frame.
    let name = frame_name(f.index);
    let part = dir.join(format!("{name}.part"));
    let mut file = std::fs::File::create(&part)?;
    file.write_all(&jpeg)?;
    file.sync_all()?;
    std::fs::rename(&part, dir.join(name))
}

impl Recorder {
    /// Starts recording into `dir`, after any frames already there.
    pub(crate) fn start(dir: PathBuf, max_side: u32) -> std::io::Result<Self> {
        std::fs::create_dir_all(&dir)?;
        let next = timelapse_frames(&dir)?
            .last()
            .and_then(|p| frame_number(p.file_name()?.to_str()?))
            .map_or(0, |n| n + 1);
        let written = Arc::new(AtomicU32::new(next));
        let (tx, rx) = crossbeam_channel::bounded::<Frame>(QUEUE);
        let count = written.clone();
        let thread = std::thread::Builder::new()
            .name("mpaint-timelapse".into())
            .spawn(move || {
                for f in rx {
                    match write_frame(&dir, &f) {
                        Ok(()) => {
                            count.fetch_max(f.index + 1, Ordering::Relaxed);
                        }
                        Err(e) => log::warn!("mpaint: timelapse frame not written: {e}"),
                    }
                }
            })?;
        Ok(Self {
            tx: Some(tx),
            thread: Some(thread),
            next,
            max_side: max_side.clamp(64, 4096),
            written,
        })
    }

    /// Queues a frame; drops it if the writer is far behind.
    pub(crate) fn offer(&mut self, rgba: Vec<u8>, width: u32, height: u32) {
        let Some(tx) = &self.tx else { return };
        let frame = Frame {
            index: self.next,
            width,
            height,
            rgba,
        };
        match tx.try_send(frame) {
            Ok(()) => self.next += 1,
            Err(TrySendError::Full(_)) => log::debug!("mpaint: timelapse frame dropped"),
            Err(TrySendError::Disconnected(_)) => self.tx = None,
        }
    }

    /// The number the next frame gets.
    pub(crate) fn next_index(&self) -> u32 {
        self.next
    }

    /// Frames on disk so far.
    pub(crate) fn written(&self) -> u32 {
        self.written.load(Ordering::Relaxed)
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.tx = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    #[test]
    fn frames_are_numbered_after_those_already_there() {
        let dir = std::env::temp_dir().join(format!("mpaint-tl-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        {
            let mut r = Recorder::start(dir.clone(), 64).unwrap();
            r.offer(vec![200; 8 * 4 * 4], 8, 4);
            r.offer(vec![10; 8 * 4 * 4], 8, 4);
        }
        std::fs::write(dir.join("notes.txt"), "not a frame").unwrap();
        let mut r = Recorder::start(dir.clone(), 64).unwrap();
        assert_eq!(r.next, 2);
        r.offer(vec![90; 8 * 4 * 4], 8, 4);
        drop(r);
        let frames = timelapse_frames(&dir).unwrap();
        let names: Vec<_> = frames
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            names,
            ["frame_000000.jpg", "frame_000001.jpg", "frame_000002.jpg"]
        );
        let img = image::open(&frames[1]).unwrap().to_rgb8();
        assert_eq!(img.dimensions(), (8, 4));
        assert!(img.get_pixel(3, 2)[0] < 20);
        assert!(timelapse_frames(&dir.join("missing")).unwrap().is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
