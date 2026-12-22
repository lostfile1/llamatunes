//! Playback. The stems are mixed live, so faders, mute and solo act at once.

use crate::synth::{master, Render, RATE};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Shared {
    render: Mutex<Option<Arc<Render>>>,
    playing: AtomicBool,
    /// Position in frames, as f64 bits.
    pos: AtomicU64,
    gains: [AtomicU32; 5],
    /// Loudest recent sample per lane, for the meters.
    peaks: [AtomicU32; 5],
    /// Loop this frame range, when end > start.
    range: [AtomicU64; 2],
    /// A one-off sound, and how far into it we are.
    taste: Mutex<Option<(Vec<f32>, f64)>>,
}

pub struct Player {
    shared: Arc<Shared>,
    stream: Option<cpal::Stream>,
    pub problem: Option<String>,
}

fn fill<T: cpal::SizedSample + cpal::FromSample<f32>>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    sh: Arc<Shared>,
) -> Result<cpal::Stream, cpal::BuildStreamError> {
    let channels = config.channels as usize;
    let ratio = RATE as f64 / config.sample_rate.0 as f64;
    let fade = 1.0 / (0.006 * config.sample_rate.0 as f32);
    let mut level = 0.0f32; // fades starts and stops so they don't click
    let mut gains = [0.0f32; 5];
    device.build_output_stream(
        config,
        move |out: &mut [T], _| {
            let render = sh.render.try_lock().ok().and_then(|r| r.clone());
            let mut taste = sh.taste.try_lock().ok();
            let mut extra = || -> f32 {
                let Some((s, p)) = taste.as_mut().and_then(|t| t.as_mut()) else { return 0.0 };
                let x = s.get(*p as usize).copied().unwrap_or(0.0);
                *p += ratio;
                x
            };
            let Some(r) = render else {
                out.fill(T::from_sample(0.0));
                return;
            };
            let before = sh.pos.load(Relaxed);
            let mut pos = f64::from_bits(before);
            let (from, to) = (sh.range[0].load(Relaxed) as f64, sh.range[1].load(Relaxed) as f64);
            let mut peaks = [0.0f32; 5];
            for frame in out.chunks_mut(channels) {
                let playing = sh.playing.load(Relaxed);
                level = (level + if playing { fade } else { -fade }).clamp(0.0, 1.0);
                let i = pos as usize;
                if level == 0.0 || i + 1 >= r.frames {
                    if playing && i + 1 >= r.frames {
                        sh.playing.store(false, Relaxed);
                        pos = 0.0;
                    }
                    frame.fill(T::from_sample(0.0));
                    let x = T::from_sample(extra());
                    frame.iter_mut().take(2).for_each(|c| *c = x);
                    continue;
                }
                let t = (pos - i as f64) as f32;
                let (mut l, mut rr) = (0.0, 0.0);
                for k in 0..5 {
                    let want = f32::from_bits(sh.gains[k].load(Relaxed));
                    gains[k] += 0.004 * (want - gains[k]);
                    let s = &r.stems[k];
                    let at = |c: usize| {
                        let (a, b) = (s[2 * i + c] as f32, s[2 * i + 2 + c] as f32);
                        (a + (b - a) * t) / 32768.0 * gains[k]
                    };
                    let (a, b) = (at(0), at(1));
                    peaks[k] = peaks[k].max(a.abs()).max(b.abs());
                    l += a;
                    rr += b;
                }
                let x = extra();
                let (l, rr) = (master(l) * level + x, master(rr) * level + x);
                if channels == 1 {
                    frame[0] = T::from_sample(0.5 * (l + rr));
                } else {
                    frame.fill(T::from_sample(0.0));
                    frame[0] = T::from_sample(l);
                    frame[1] = T::from_sample(rr);
                }
                pos += ratio;
                if to > from && pos >= to {
                    pos = from + (pos - to) % (to - from);
                }
            }
            // if the window moved the playhead meanwhile, let it win
            let _ = sh.pos.compare_exchange(before, pos.to_bits(), Relaxed, Relaxed);
            for k in 0..5 {
                let old = f32::from_bits(sh.peaks[k].load(Relaxed));
                sh.peaks[k].store(peaks[k].max(old * 0.93).to_bits(), Relaxed);
            }
        },
        |_| {},
        None,
    )
}

impl Player {
    pub fn new() -> Player {
        let shared = Arc::new(Shared::default());
        let open = || -> Result<cpal::Stream, String> {
            let device = cpal::default_host().default_output_device().ok_or("no sound output found")?;
            let supported = device.default_output_config().map_err(|e| e.to_string())?;
            let config = supported.config();
            let stream = match supported.sample_format() {
                cpal::SampleFormat::I16 => fill::<i16>(&device, &config, shared.clone()),
                cpal::SampleFormat::I32 => fill::<i32>(&device, &config, shared.clone()),
                cpal::SampleFormat::U8 => fill::<u8>(&device, &config, shared.clone()),
                _ => fill::<f32>(&device, &config, shared.clone()),
            }
            .map_err(|e| e.to_string())?;
            stream.play().map_err(|e| e.to_string())?;
            Ok(stream)
        };
        match open() {
            Ok(s) => Player { shared, stream: Some(s), problem: None },
            Err(e) => Player { shared, stream: None, problem: Some(format!("Can't play sound here: {e}. Export still works.")) },
        }
    }

    /// Swap in a new render, keeping the playhead at the same musical spot.
    pub fn load(&self, r: Arc<Render>) {
        let mut slot = self.shared.render.lock().unwrap();
        if let Some(old) = slot.as_ref() {
            let scaled = self.frame() / old.step * r.step;
            self.shared.pos.store((if scaled < r.frames as f64 { scaled } else { 0.0 }).to_bits(), Relaxed);
        }
        *slot = Some(r);
    }

    pub fn playing(&self) -> bool {
        self.shared.playing.load(Relaxed)
    }

    pub fn play(&self, on: bool) {
        self.shared.playing.store(on && self.stream.is_some(), Relaxed);
    }

    /// Play a short sound once, over whatever else is going on.
    pub fn taste(&self, sound: Vec<f32>) {
        *self.shared.taste.lock().unwrap() = Some((sound, 0.0));
    }

    pub fn frame(&self) -> f64 {
        f64::from_bits(self.shared.pos.load(Relaxed))
    }

    pub fn seek(&self, frame: f64) {
        self.shared.pos.store(frame.max(0.0).to_bits(), Relaxed);
    }

    pub fn repeat(&self, range: Option<(f64, f64)>) {
        let (a, b) = range.unwrap_or((0.0, 0.0));
        self.shared.range[0].store(a as u64, Relaxed);
        self.shared.range[1].store(b as u64, Relaxed);
    }

    pub fn gains(&self, g: [f32; 5]) {
        for (slot, g) in self.shared.gains.iter().zip(g) {
            slot.store(g.to_bits(), Relaxed);
        }
    }

    pub fn peak(&self, lane: usize) -> f32 {
        if self.playing() { f32::from_bits(self.shared.peaks[lane].load(Relaxed)) } else { 0.0 }
    }
}
