//! A capture or playback stream lives on one worker. Dropping the UI end
//! of its channel interrupts the worker, even if the window is destroyed.
use super::t;
use muster_agent::voice::{MAX_AUDIO, MAX_SECONDS};
use rodio::cpal::{
    self,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use std::{
    io::Cursor,
    sync::{
        Arc, Mutex,
        mpsc::{Receiver, RecvTimeoutError, TryRecvError},
    },
    time::{Duration, Instant},
};

pub(super) enum Event {
    Recording(u32),
    Limit,
    Clip(Vec<u8>),
    Failed(&'static str),
}

const RATE: u32 = 16000;
fn unavailable() -> &'static str {
    t(
        "Check microphone access and the default input device.",
        "请检查麦克风权限和默认输入设备。",
    )
}
fn bad_clip() -> &'static str {
    t(
        "Could not read the recording. Record again.",
        "无法读取录音，请重新录制。",
    )
}

struct Samples {
    rate: u32,
    mono: Vec<i16>,
    failed: bool,
}
impl Samples {
    fn new(rate: u32) -> Self {
        Self {
            rate,
            mono: Vec::with_capacity((rate * MAX_SECONDS) as usize),
            failed: false,
        }
    }
    fn append<T: cpal::Sample>(&mut self, data: &[T], channels: usize)
    where
        f32: cpal::FromSample<T>,
    {
        let remaining = (self.rate * MAX_SECONDS) as usize - self.mono.len();
        for frame in data.chunks_exact(channels).take(remaining) {
            let mix = frame.iter().map(|&s| s.to_sample::<f32>()).sum::<f32>() / channels as f32;
            self.mono.push((mix * 32768.) as i16);
        }
    }
    fn wav(self) -> Result<Vec<u8>, &'static str> {
        if self.failed || self.mono.is_empty() {
            return Err(bad_clip());
        }
        let source = rodio::buffer::SamplesBuffer::new(1, self.rate, self.mono);
        let mut buf = Cursor::new(Vec::new());
        let mut wav = hound::WavWriter::new(
            &mut buf,
            hound::WavSpec {
                channels: 1,
                sample_rate: RATE,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )
        .map_err(|_| bad_clip())?;
        let mut count = 0;
        for sample in rodio::source::UniformSourceIterator::<_, i16>::new(source, 1, RATE)
            .take((RATE * MAX_SECONDS) as usize)
        {
            wav.write_sample(sample).map_err(|_| bad_clip())?;
            count += 1;
        }
        wav.finalize().map_err(|_| bad_clip())?;
        if count == 0 || buf.get_ref().len() > MAX_AUDIO {
            return Err(bad_clip());
        }
        Ok(buf.into_inner())
    }
}

fn input<T: cpal::SizedSample>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    samples: &Arc<Mutex<Samples>>,
) -> Result<cpal::Stream, cpal::BuildStreamError>
where
    f32: cpal::FromSample<T>,
{
    let channels = usize::from(config.channels);
    let data = samples.clone();
    let failure = samples.clone();
    device.build_input_stream(
        config,
        move |frames: &[T], _| {
            if let Ok(mut s) = data.lock() {
                s.append(frames, channels)
            }
        },
        move |_| {
            if let Ok(mut s) = failure.lock() {
                s.failed = true
            }
        },
        None,
    )
}

pub(super) fn record(
    on_device: bool,
    finish: Receiver<()>,
    events: &async_channel::Sender<Event>,
) -> Result<(), &'static str> {
    if finish.try_recv() != Err(TryRecvError::Empty) {
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        super::apple::permission(false)?;
        if on_device && finish.try_recv() == Err(TryRecvError::Empty) {
            super::apple::permission(true)?;
        }
    }
    #[cfg(not(target_os = "macos"))]
    if on_device {
        return Err(unavailable());
    }
    if finish.try_recv() != Err(TryRecvError::Empty) {
        return Ok(());
    }
    let device = cpal::default_host()
        .default_input_device()
        .ok_or_else(unavailable)?;
    let default = device.default_input_config().map_err(|_| unavailable())?;
    let config = default.config();
    let rate = config.sample_rate.0;
    if !(8000..=192000).contains(&rate) || config.channels == 0 {
        return Err(unavailable());
    }
    let samples = Arc::new(Mutex::new(Samples::new(rate)));
    use cpal::SampleFormat::*;
    let stream = match default.sample_format() {
        I8 => input::<i8>(&device, &config, &samples),
        I16 => input::<i16>(&device, &config, &samples),
        I32 => input::<i32>(&device, &config, &samples),
        U8 => input::<u8>(&device, &config, &samples),
        U16 => input::<u16>(&device, &config, &samples),
        U32 => input::<u32>(&device, &config, &samples),
        F32 => input::<f32>(&device, &config, &samples),
        F64 => input::<f64>(&device, &config, &samples),
        _ => return Err(unavailable()),
    }
    .map_err(|_| unavailable())?;
    if finish.try_recv() != Err(TryRecvError::Empty) {
        return Ok(());
    }
    stream.play().map_err(|_| unavailable())?;
    let start = Instant::now();
    let mut last = None;
    loop {
        let seconds = start.elapsed().as_secs() as u32;
        if samples.lock().map_err(|_| unavailable())?.failed {
            return Err(unavailable());
        }
        if seconds >= MAX_SECONDS {
            drop(stream);
            if events.send_blocking(Event::Limit).is_err() || finish.recv().is_err() {
                return Ok(());
            }
            break;
        }
        if last != Some(seconds) {
            if events.send_blocking(Event::Recording(seconds)).is_err() {
                return Ok(());
            }
            last = Some(seconds);
        }
        match finish.recv_timeout(Duration::from_millis(50)) {
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
            Ok(()) => {
                drop(stream);
                break;
            }
        }
    }
    let captured = std::mem::replace(
        &mut *samples.lock().map_err(|_| bad_clip())?,
        Samples::new(0),
    );
    let _ = events.send_blocking(Event::Clip(captured.wav()?));
    Ok(())
}

pub(super) fn play(
    bytes: Vec<u8>,
    stop: Receiver<()>,
    events: &async_channel::Sender<bool>,
) -> Result<(), ()> {
    let decoded = rodio::Decoder::new(Cursor::new(bytes)).map_err(|_| ())?;
    if stop.try_recv() != Err(TryRecvError::Empty) {
        return Ok(());
    }
    let device = cpal::default_host().default_output_device().ok_or(())?;
    let (_stream, handle) = rodio::OutputStream::try_from_device(&device).map_err(|_| ())?;
    let sink = rodio::Sink::try_new(&handle).map_err(|_| ())?;
    if stop.try_recv() != Err(TryRecvError::Empty) {
        return Ok(());
    }
    sink.append(decoded);
    events.send_blocking(true).map_err(|_| ())?;
    while !sink.empty() {
        if stop.recv_timeout(Duration::from_millis(50)) != Err(RecvTimeoutError::Timeout) {
            sink.stop();
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stereo_to_speech_wav() {
        let mut s = Samples::new(48000);
        s.append(&[16384i16, 8192].repeat(48000), 2);
        let bytes = s.wav().unwrap();
        let mut r = hound::WavReader::new(Cursor::new(&bytes)).unwrap();
        assert_eq!(r.spec().channels, 1);
        assert_eq!(r.spec().bits_per_sample, 16);
        assert_eq!(r.spec().sample_rate, 16000);
        assert!(r.duration().abs_diff(16000) <= 1);
        assert!(r.samples::<i16>().all(|v| v.unwrap() == 12288));
        assert!(rodio::Decoder::new(Cursor::new(bytes)).is_ok());
    }
    #[test]
    fn no_unbounded_or_failed_clip() {
        let mut s = Samples::new(16000);
        assert!(Samples::new(8000).wav().is_err());
        for _ in 0..=MAX_SECONDS {
            s.append(&[0.5f32; 16000], 1)
        }
        assert_eq!(s.mono.len(), (MAX_SECONDS * 16000) as usize);
        assert!(s.wav().unwrap().len() <= MAX_AUDIO);
        let mut s = Samples::new(16000);
        s.append(&[1u16; 512], 1);
        s.failed = true;
        assert!(s.wav().is_err());
    }
    #[test]
    fn abandoned_requests_never_open_a_device() {
        let (events, rx) = async_channel::unbounded();
        let (_, finish) = std::sync::mpsc::channel();
        record(true, finish, &events).unwrap();
        assert!(rx.is_empty());
        let (_, stop) = std::sync::mpsc::channel();
        let mut s = Samples::new(16000);
        s.append(&[0i16; 256], 1);
        let (events, rx) = async_channel::unbounded();
        play(s.wav().unwrap(), stop, &events).unwrap();
        assert!(rx.is_empty());
    }
}
