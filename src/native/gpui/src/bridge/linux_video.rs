//! The shared session awaits each access unit on a worker. Decode every
//! reference frame. Coalesce only complete BGRA images awaiting presentation.
use super::{Event, Mutex, Sender};
use openh264::{decoder::Decoder as Codec, formats::YUVSource};

pub struct Frame {
    pub pixels: image::RgbaImage,
}

#[derive(Default)]
struct Stream {
    session: u64,
    codec: Option<Codec>,
    incomplete: u8,
}

#[derive(Default)]
pub(super) struct Decoder {
    stream: Mutex<Stream>,
    // The UI never takes the codec lock.
    latest: Mutex<Option<(u64, Frame)>>,
}

impl Decoder {
    pub(super) fn submit(&self, id: u64, unit: &[u8], wake: &Sender<Event>) -> bool {
        if id == 0 || !(4..=4 * 1024 * 1024).contains(&unit.len()) {
            return false;
        }
        let Ok(mut stream) = self.stream.lock() else {
            return false;
        };
        // AppCore allocates increasing IDs. Cancellation can race an already
        // scheduled decode, but may never revive a closed or replaced stream.
        if id < stream.session {
            return false;
        }
        if stream.session != id {
            *stream = Stream {
                session: id,
                codec: Codec::new().ok(),
                incomplete: 0,
            };
            self.latest.lock().unwrap().take();
        }
        let Some(codec) = stream.codec.as_mut() else {
            return false;
        };
        let yuv = match codec.decode(unit) {
            Ok(Some(frame)) => frame,
            Ok(None) => {
                stream.incomplete += 1;
                return stream.incomplete < 4;
            }
            Err(_) => return false,
        };
        let (w, h) = yuv.dimensions();
        if !(2..=2560).contains(&w) || !(2..=2560).contains(&h) || w % 2 != 0 || h % 2 != 0 {
            return false;
        }
        let mut pixels = image::RgbaImage::new(w as u32, h as u32);
        yuv.write_rgba8(pixels.as_mut());
        for pixel in pixels.pixels_mut() {
            pixel.0.swap(0, 2);
        }
        stream.incomplete = 0;
        let notify = self
            .latest
            .lock()
            .unwrap()
            .replace((id, Frame { pixels }))
            .is_none();
        !notify || wake.try_send(Event::View).is_ok()
    }

    pub(super) fn take(&self, id: u64) -> Option<Frame> {
        let mut slot = self.latest.lock().unwrap();
        slot.take_if(|(current, _)| *current == id).map(|(_, f)| f)
    }

    pub(super) fn close(&self, id: u64) {
        let mut stream = self.stream.lock().unwrap_or_else(|e| e.into_inner());
        if id >= stream.session {
            *stream = Stream {
                session: id,
                ..Stream::default()
            };
            self.latest.lock().unwrap().take();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const BLUE: &[u8] = include_bytes!("../../../../../addons/remote-desktop/tests/blue-720p.h264");

    #[test]
    fn linux_video_decodes_coalesces_and_never_replays_after_close() {
        let codec = Decoder::default();
        let (tx, rx) = async_channel::unbounded();
        assert!(!codec.submit(0, BLUE, &tx));
        assert!(!codec.submit(1, &[1, 2, 3], &tx));
        assert!(codec.submit(1, BLUE, &tx));
        assert!(codec.submit(1, BLUE, &tx));
        assert_eq!(rx.len(), 1);
        assert!(matches!(rx.try_recv(), Ok(Event::View)));
        assert!(codec.take(2).is_none());
        let frame = codec.take(1).unwrap();
        assert_eq!(frame.pixels.dimensions(), (1280, 720));
        let [b, g, r, a] = frame.pixels.get_pixel(640, 360).0;
        assert!(b > 200 && r < 40 && g < 40 && a == 255, "{b} {g} {r} {a}");
        assert!(codec.take(1).is_none());
        assert!(codec.submit(2, BLUE, &tx));
        codec.close(1);
        assert!(!codec.submit(1, BLUE, &tx));
        assert!(codec.take(2).is_some());
        assert!(codec.submit(2, BLUE, &tx));
        codec.close(2);
        assert!(codec.take(2).is_none());
        assert!(!codec.submit(2, BLUE, &tx));
    }
}
