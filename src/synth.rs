//! Score -> audio. Five stereo stems (vocals, drums, bass, chords, lead),
//! all made from scratch here except the voice, which is Zack.

use crate::arrange::{arrange, Drum, Hit, Line, Note, Rng, Score};
use crate::song::{Chop, Song};
use std::f32::consts::{PI, TAU};
use zack::Zack;

pub const RATE: u32 = 44100;
const SR: f32 = RATE as f32;

/// Interleaved stereo.
pub type Stem = Vec<i16>;

pub struct Render {
    /// In `LANES` order.
    pub stems: Vec<Stem>,
    pub frames: usize,
    /// Frames per sixteenth note.
    pub step: f64,
    pub score: Score,
}

/// How a summed frame leaves the desk: gentle glue, never clips.
pub fn master(x: f32) -> f32 {
    let x = x * 1.25;
    if x.abs() < 0.5 {
        x
    } else {
        x.signum() * (0.5 + 0.48 * ((x.abs() - 0.5) / 0.48).tanh())
    }
}

impl Render {
    pub fn seconds(&self) -> f32 {
        self.frames as f32 / SR
    }

    /// Final mix as interleaved 16-bit stereo.
    pub fn mix(&self, gains: [f32; 5]) -> Vec<i16> {
        (0..self.frames * 2)
            .map(|i| {
                let x: f32 = self.stems.iter().zip(gains).map(|(s, g)| s[i] as f32 / 32768.0 * g).sum();
                (master(x) * 32767.0) as i16
            })
            .collect()
    }
}

/// 16-bit stereo WAV.
pub fn wav(samples: &[i16]) -> Vec<u8> {
    let bytes = samples.len() as u32 * 2;
    let mut o = Vec::with_capacity(44 + bytes as usize);
    o.extend(b"RIFF");
    o.extend((36 + bytes).to_le_bytes());
    o.extend(b"WAVEfmt ");
    o.extend(16u32.to_le_bytes());
    o.extend(1u16.to_le_bytes());
    o.extend(2u16.to_le_bytes());
    o.extend(RATE.to_le_bytes());
    o.extend((RATE * 4).to_le_bytes());
    o.extend(4u16.to_le_bytes());
    o.extend(16u16.to_le_bytes());
    o.extend(b"data");
    o.extend(bytes.to_le_bytes());
    for s in samples {
        o.extend(s.to_le_bytes());
    }
    o
}

// ---------------------------------------------------------------- pieces

struct Bus {
    l: Vec<f32>,
    r: Vec<f32>,
}

impl Bus {
    fn new(n: usize) -> Bus {
        Bus { l: vec![0.0; n], r: vec![0.0; n] }
    }
    fn add(&mut self, i: usize, x: f32, pan: f32) {
        if i < self.l.len() {
            self.l[i] += x * (1.0 - pan.max(0.0));
            self.r[i] += x * (1.0 + pan.min(0.0));
        }
    }
    fn each(&mut self, mut f: impl FnMut(usize, f32) -> f32) {
        for i in 0..self.l.len() {
            self.l[i] = f(i, self.l[i]);
            self.r[i] = f(i, self.r[i]);
        }
    }
    /// Remove the constant offset narrow pulses leave behind.
    fn centre(&mut self) {
        for side in [&mut self.l, &mut self.r] {
            let (mut last, mut out) = (0.0, 0.0);
            for x in side.iter_mut() {
                out = *x - last + 0.9985 * out;
                last = *x;
                *x = out;
            }
        }
    }
    /// Scale so the parts that actually play sit at `target` RMS.
    fn level(&mut self, target: f32) {
        let block = 4410;
        let mut loud: Vec<f32> = self
            .l
            .chunks(block)
            .zip(self.r.chunks(block))
            .map(|(l, r)| l.iter().chain(r).map(|x| x * x).sum::<f32>() / (2 * l.len()) as f32)
            .filter(|p| *p > 1e-7)
            .collect();
        if loud.is_empty() {
            return;
        }
        loud.sort_by(f32::total_cmp);
        // the busier half, so quiet intros don't make the chorus blast
        let top = &loud[loud.len() / 2..];
        let rms = (top.iter().sum::<f32>() / top.len() as f32).sqrt();
        let g = target / rms.max(1e-6);
        self.each(|_, x| x * g);
    }
    fn stem(self) -> Stem {
        let q = |x: f32| (x.clamp(-1.0, 1.0) * 32767.0) as i16;
        self.l.iter().zip(&self.r).flat_map(|(l, r)| [q(*l), q(*r)]).collect()
    }
}

fn hz(midi: i32) -> f32 {
    440.0 * 2f32.powf((midi as f32 - 69.0) / 12.0)
}

/// Rounds off a saw's jump so it doesn't alias.
fn blep(p: f32, dt: f32) -> f32 {
    if p < dt {
        let t = p / dt;
        t + t - t * t - 1.0
    } else if p > 1.0 - dt {
        let t = (p - 1.0) / dt;
        t * t + t + t + 1.0
    } else {
        0.0
    }
}

#[derive(Clone, Copy)]
struct Osc {
    p: f32,
    dt: f32,
}

impl Osc {
    fn new(f: f32, p: f32) -> Osc {
        Osc { p: p.fract(), dt: (f / SR).min(0.45) }
    }
    fn step(&mut self) {
        self.p += self.dt;
        if self.p >= 1.0 {
            self.p -= 1.0;
        }
    }
    fn saw(&mut self) -> f32 {
        let x = 2.0 * self.p - 1.0 - blep(self.p, self.dt);
        self.step();
        x
    }
    fn pulse(&mut self, w: f32) -> f32 {
        let q = (self.p + 1.0 - w).fract();
        let x = (if self.p < w { 1.0 } else { -1.0 }) + blep(self.p, self.dt) - blep(q, self.dt);
        self.step();
        x
    }
    fn sine(&mut self) -> f32 {
        let x = (TAU * self.p).sin();
        self.step();
        x
    }
}

/// State-variable filter.
#[derive(Clone, Copy, Default)]
struct Svf {
    a: f32,
    b: f32,
}

impl Svf {
    /// (low, band, high)
    fn run(&mut self, x: f32, fc: f32, q: f32) -> (f32, f32, f32) {
        let g = (PI * (fc / SR).clamp(0.0005, 0.45)).tan();
        let k = 1.0 / q;
        let h = (x - (g + k) * self.a - self.b) / (1.0 + g * (g + k));
        let band = g * h + self.a;
        let low = g * band + self.b;
        self.a = g * h + band;
        self.b = g * band + low;
        (low, band, h)
    }
}

/// A small room: eight damped delay lines feeding each other.
fn reverb(bus: &mut Bus, send: f32, decay: f32) {
    const LEN: [usize; 8] = [1123, 1301, 1481, 1613, 1789, 1933, 2089, 2267];
    let mut lines: Vec<Vec<f32>> = LEN.iter().map(|n| vec![0.0; *n]).collect();
    let mut at = [0usize; 8];
    let mut damp = [0f32; 8];
    for i in 0..bus.l.len() {
        let (inl, inr) = (bus.l[i], bus.r[i]);
        let mut out = [0f32; 8];
        let mut sum = 0.0;
        for k in 0..8 {
            damp[k] += 0.45 * (lines[k][at[k]] - damp[k]);
            out[k] = damp[k];
            sum += damp[k];
        }
        for k in 0..8 {
            let x = if k % 2 == 0 { inl } else { inr };
            lines[k][at[k]] = x + decay * (out[k] - 0.25 * sum);
            at[k] = (at[k] + 1) % LEN[k];
        }
        bus.l[i] += send * (out[0] + out[2] - out[4] + out[6]);
        bus.r[i] += send * (out[1] + out[3] - out[5] + out[7]);
    }
}

/// Ping-pong echo.
fn echo(bus: &mut Bus, frames: usize, send: f32, feedback: f32) {
    let n = frames.max(1);
    let (mut a, mut b) = (vec![0.0; n], vec![0.0; n]);
    for i in 0..bus.l.len() {
        let k = i % n;
        let (ea, eb) = (a[k], b[k]);
        a[k] = 0.5 * (bus.l[i] + bus.r[i]) + feedback * eb;
        b[k] = ea * 0.9;
        bus.l[i] += send * ea;
        bus.r[i] += send * eb;
    }
}

// ---------------------------------------------------------------- drums

fn one_shot(kit: &str, drum: Drum, rng: &mut Rng) -> Vec<f32> {
    let secs = match (kit, drum) {
        ("808", Drum::Kick) => 0.7,
        ("gabber", Drum::Kick) => 0.32,
        (_, Drum::Kick) => 0.3,
        (_, Drum::Snare) => 0.24,
        (_, Drum::Hat) => 0.06,
        (_, Drum::OpenHat) => 0.28,
        (_, Drum::Tom) => 0.25,
        (_, Drum::Crash) => 1.6,
        (_, Drum::Riser) => 0.0,
    };
    let n = (secs * SR) as usize;
    let mut out = Vec::with_capacity(n);
    let mut phase = 0.0f32;
    let mut filt = Svf::default();
    let mut metal: Vec<Osc> = [263.0, 400.0, 421.0, 474.0, 587.0, 845.0].iter().map(|f| Osc::new(f * 9.3, 0.1)).collect();
    let mut hold = 0.0;
    for i in 0..n {
        let t = i as f32 / SR;
        let end = ((n - i) as f32 / 300.0).min(1.0);
        let white = 2.0 * rng.next() - 1.0;
        // the chip kit's noise is slow and steppy, like an old sound chip's
        if i % 5 == 0 {
            hold = white.signum() * 0.8;
        }
        let noise = if kit == "chip" { hold } else { white };
        let x = match drum {
            Drum::Kick => {
                let (hi, lo, drop, decay, drive) = match kit {
                    "808" => (150.0, 46.0, 38.0, 4.5, 1.4),
                    "gabber" => (330.0, 52.0, 22.0, 7.0, 9.0),
                    "breaks" => (190.0, 62.0, 40.0, 13.0, 2.2),
                    "chip" => (420.0, 50.0, 30.0, 13.0, 1.0),
                    _ => (230.0, 52.0, 34.0, 10.0, 2.4),
                };
                phase += (lo + (hi - lo) * (-t * drop).exp()) / SR;
                let s = (TAU * phase).sin();
                let s = if kit == "chip" { s.signum() * 0.8 } else { s };
                let click = white * (-t * 900.0).exp() * 0.5;
                ((s * (-t * decay).exp() + click) * drive).tanh()
            }
            Drum::Snare => {
                let body = ((TAU * 185.0 * t).sin() + 0.6 * (TAU * 331.0 * t).sin()) * (-t * 26.0).exp();
                let decay = if kit == "808" { 22.0 } else if kit == "gabber" { 13.0 } else { 17.0 };
                let (_, band, high) = filt.run(noise, if kit == "808" { 1500.0 } else { 2300.0 }, 0.9);
                // the 808 kit claps: three quick bursts before the tail
                let env = if kit == "808" && t < 0.03 { (-(t % 0.01) * 200.0).exp() } else { (-t * decay).exp() };
                let hiss = (0.8 * band + 0.55 * high) * env;
                (match kit {
                    "808" => hiss * 1.5,
                    "chip" => noise * (-t * 20.0).exp(),
                    _ => 0.8 * body + 1.1 * hiss,
                } * 1.6)
                    .tanh()
            }
            Drum::Hat | Drum::OpenHat => {
                let ring: f32 = metal.iter_mut().map(|o| o.pulse(0.5)).sum::<f32>() / 6.0;
                let (_, _, high) = filt.run(if kit == "chip" { noise } else { 0.6 * ring + 0.6 * noise }, 7500.0, 0.8);
                high * (-t * if drum == Drum::Hat { 75.0 } else { 13.0 }).exp() * 0.7
            }
            Drum::Tom => {
                phase += (95.0 + 110.0 * (-t * 22.0).exp()) / SR;
                ((TAU * phase).sin() * (-t * 13.0).exp() * 1.7).tanh()
            }
            Drum::Crash => {
                let ring: f32 = metal.iter_mut().map(|o| o.pulse(0.5)).sum::<f32>() / 6.0;
                let (_, _, high) = filt.run(0.35 * ring + 0.8 * white, 4200.0, 0.7);
                high * (-t * 3.4).exp() * 0.5
            }
            Drum::Riser => 0.0,
        };
        out.push(x * end);
    }
    out
}

fn drums(song: &Song, hits: &[Hit], n: usize, step: f64) -> Bus {
    let kit = song.sounds.drums.as_str();
    let mut rng = Rng(99);
    let kinds = [Drum::Kick, Drum::Snare, Drum::Hat, Drum::OpenHat, Drum::Tom, Drum::Crash];
    let shots: Vec<(Drum, Vec<f32>)> = kinds.iter().map(|d| (*d, one_shot(kit, *d, &mut rng))).collect();
    let mut bus = Bus::new(n);
    let mut low = Bus::new(n); // the kick stays out of the room and the grit
    for h in hits {
        let start = (h.at as f64 * step) as usize;
        if h.drum == Drum::Riser {
            let len = (h.len as f64 * step) as usize;
            let mut f = Svf::default();
            for i in 0..len {
                let p = i as f32 / len as f32;
                let (_, band, _) = f.run(2.0 * rng.next() - 1.0, 400.0 * 20f32.powf(p), 2.5);
                bus.add(start + i, band * p * p * 0.5 * h.vel, (p * 40.0).sin() * 0.4);
            }
            continue;
        }
        let Some((_, shot)) = shots.iter().find(|s| s.0 == h.drum) else { continue };
        let (gain, pan) = match h.drum {
            Drum::Kick => (0.95, 0.0),
            Drum::Snare => (0.62, 0.04),
            Drum::Hat => (0.5, 0.25),
            Drum::OpenHat => (0.42, 0.25),
            Drum::Tom => (0.6, -0.3),
            _ => (0.5, -0.15),
        };
        let target = if h.drum == Drum::Kick { &mut low } else { &mut bus };
        for (i, x) in shot.iter().enumerate() {
            target.add(start + i, x * gain * h.vel, pan);
        }
    }
    reverb(&mut bus, if kit == "breaks" { 0.10 } else { 0.05 }, 0.55);
    let grit = song.sounds.grit as f32;
    // breaks are sampled badly on purpose
    let (hold, levels) = if kit == "breaks" { (2 + song.sounds.grit as usize / 4, 90.0) } else { (1, 32768.0) };
    let (mut hl, mut hr) = (0.0, 0.0);
    for i in 0..n {
        if i % hold == 0 {
            hl = (bus.l[i] * levels).round() / levels;
            hr = (bus.r[i] * levels).round() / levels;
        }
        let d = 1.0 + 0.35 * grit;
        let soft = |x: f32| (x * d).tanh() / d.sqrt();
        bus.l[i] = soft(hl) + low.l[i];
        bus.r[i] = soft(hr) + low.r[i];
    }
    bus
}

/// Gain curve that dips on every kick, so bass and chords breathe with it.
fn ducking(hits: &[Hit], n: usize, step: f64) -> Vec<f32> {
    let mut g = vec![1.0f32; n];
    let len = (0.22 * SR) as usize;
    for h in hits.iter().filter(|h| h.drum == Drum::Kick) {
        let s = (h.at as f64 * step) as usize;
        for i in 0..len.min(n.saturating_sub(s)) {
            let p = i as f32 / len as f32;
            let attack = (i as f32 / 130.0).min(1.0);
            let dip = 1.0 - 0.72 * h.vel * attack * (1.0 - p) * (1.0 - p);
            g[s + i] = g[s + i].min(dip);
        }
    }
    g
}

// ---------------------------------------------------------------- bass

fn bass(song: &Song, notes: &[Note], n: usize, step: f64, duck: &[f32]) -> Bus {
    let kind = song.sounds.bass.as_str();
    let grit = song.sounds.grit as f32;
    let mut bus = Bus::new(n);
    let mut last = 0.0f32;
    for note in notes {
        let start = (note.at as f64 * step) as usize;
        let len = (note.len as f64 * step * 0.96) as usize;
        let tail = 500;
        let f = hz(note.midi);
        let mut o = [Osc::new(f, 0.0), Osc::new(f * 1.012, 0.3), Osc::new(f * 0.988, 0.7)];
        let mut sub = Osc::new(f, 0.0);
        let mut filt = Svf::default();
        let slide = if kind == "acid" && last > 0.0 { last / f } else { 1.0 };
        last = f;
        for i in 0..len + tail {
            let t = i as f32 / SR;
            let env = (i as f32 / 120.0).min(1.0) * if i > len { 1.0 - (i - len) as f32 / tail as f32 } else { 1.0 };
            if slide != 1.0 {
                o[0].dt = f / SR * (1.0 + (slide - 1.0) * (-t * 45.0).exp());
            }
            let x = match kind {
                "square" => {
                    let (l, _, _) = filt.run(o[0].pulse(0.5), 350.0 + 1800.0 * (-t * 14.0).exp(), 1.2);
                    0.8 * l
                }
                "sub" => (sub.sine() * (1.4 + 0.1 * grit)).tanh() * (-t * 0.8).exp(),
                "acid" => {
                    let (l, _, _) = filt.run(o[0].saw(), 180.0 + (1400.0 + 260.0 * grit) * note.vel * (-t * 11.0).exp(), 7.0);
                    (l * 1.3).tanh() * 0.8
                }
                "reese" => {
                    let mix = o[0].saw() + o[1].saw() + o[2].saw();
                    let sweep = 420.0 + 260.0 * (TAU * 1.7 * (start as f32 / SR + t)).sin() + 60.0 * grit;
                    let (l, _, _) = filt.run(mix * 0.5, sweep, 1.6);
                    (l * 1.5).tanh() * 0.75
                }
                _ => {
                    let (l, _, _) = filt.run(o[0].saw() + 0.5 * o[1].saw(), 260.0 + 1900.0 * (-t * 12.0).exp(), 1.4);
                    0.7 * l
                }
            };
            // a clean sine underneath keeps the bottom solid however dirty the top is
            let under = if kind == "sub" { 0.0 } else { 0.45 * sub.sine() };
            bus.add(start + i, (x + under) * env * note.vel, 0.0);
        }
    }
    let d = 1.0 + 0.4 * grit;
    bus.each(|i, x| (x * d).tanh() / d.sqrt() * duck[i]);
    bus
}

// ---------------------------------------------------------------- chords

fn chords(song: &Song, notes: &[Note], n: usize, step: f64, duck: &[f32]) -> Bus {
    let kind = song.sounds.chords.as_str();
    let mut bus = Bus::new(n);
    let mut rng = Rng(5);
    for note in notes {
        let start = (note.at as f64 * step) as usize;
        let hold = (note.len as f64 * step) as usize;
        let f = hz(note.midi);
        let (attack, release) = match kind {
            "pad" => (0.18, 0.5),
            "supersaw" => (0.008, 0.12),
            "organ" => (0.004, 0.05),
            _ => (0.002, 0.12),
        };
        let tail = (release * SR) as usize;
        let detune: &[f32] = match kind {
            "supersaw" => &[-0.11, -0.05, 0.0, 0.06, 0.12],
            "pad" => &[-0.08, 0.08, 0.0],
            _ => &[0.0],
        };
        let mut oscs: Vec<(Osc, f32)> = detune
            .iter()
            .enumerate()
            .map(|(i, d)| {
                let pan = if detune.len() > 1 { [-0.8, 0.8, 0.0, 0.6, -0.6][i] } else { 0.0 };
                (Osc::new(f * 2f32.powf(d / 12.0), rng.next()), pan)
            })
            .collect();
        let mut harm = [Osc::new(f, 0.0), Osc::new(f * 2.0, 0.0), Osc::new(f * 3.0, 0.0), Osc::new(f * 0.5, 0.0)];
        let (mut fl, mut fr) = (Svf::default(), Svf::default());
        for i in 0..hold + tail {
            let t = i as f32 / SR;
            let mut env = (t / attack).min(1.0);
            if i > hold {
                let r = 1.0 - (i - hold) as f32 / tail as f32;
                env *= r * r;
            }
            let (mut l, mut r) = (0.0, 0.0);
            let cutoff = match kind {
                "organ" => {
                    let x = 0.5 * harm[0].sine() + 0.35 * harm[1].sine() + 0.2 * harm[2].sine() + 0.35 * harm[3].sine();
                    (l, r) = (x, x);
                    9000.0
                }
                "stab" => {
                    let x = oscs[0].0.saw() + 0.6 * harm[1].pulse(0.5);
                    (l, r) = (x * 0.5, x * 0.5);
                    500.0 + 4200.0 * (-t * 18.0).exp()
                }
                "arp" => {
                    let x = oscs[0].0.pulse(0.3);
                    (l, r) = (x * 0.5, x * 0.5);
                    env *= (-t * 9.0).exp();
                    600.0 + 3800.0 * (-t * 22.0).exp()
                }
                _ => {
                    for (o, pan) in &mut oscs {
                        let x = o.saw() * 0.4;
                        l += x * (1.0 - pan.max(0.0));
                        r += x * (1.0 + pan.min(0.0));
                    }
                    if kind == "pad" { 900.0 + 500.0 * (TAU * 0.15 * t).sin() } else { 1200.0 + 5200.0 * note.vel }
                }
            };
            let (l, _, _) = fl.run(l, cutoff, 0.8);
            let (r, _, _) = fr.run(r, cutoff, 0.8);
            let k = start + i;
            if k < n {
                bus.l[k] += l * env * note.vel;
                bus.r[k] += r * env * note.vel;
            }
        }
    }
    // clear the bottom for the bass, then breathe and add space
    let (mut hl, mut hr) = (Svf::default(), Svf::default());
    for i in 0..n {
        bus.l[i] = hl.run(bus.l[i], 170.0, 0.7).2 * duck[i];
        bus.r[i] = hr.run(bus.r[i], 170.0, 0.7).2 * duck[i];
    }
    if kind == "arp" {
        echo(&mut bus, (3.0 * step) as usize, 0.35, 0.4);
    }
    reverb(&mut bus, if kind == "pad" { 0.22 } else { 0.12 }, 0.8);
    bus
}

// ---------------------------------------------------------------- lead

fn lead(song: &Song, notes: &[Note], n: usize, step: f64, duck: &[f32]) -> Bus {
    let kind = song.sounds.lead.as_str();
    let mut bus = Bus::new(n);
    for note in notes {
        let start = (note.at as f64 * step) as usize;
        let hold = (note.len as f64 * step * 0.92) as usize;
        let tail = if kind == "bell" { (0.5 * SR) as usize } else { (0.04 * SR) as usize };
        let f = hz(note.midi);
        let mut o = [Osc::new(f, 0.0), Osc::new(f * 1.006, 0.4), Osc::new(f * 2.0, 0.0)];
        let mut filt = Svf::default();
        let mut hold_x = 0.0;
        for i in 0..hold + tail {
            let t = i as f32 / SR;
            let rel = if i > hold { 1.0 - (i - hold) as f32 / tail as f32 } else { 1.0 };
            let env = (t / 0.003).min(1.0) * rel;
            let vib = 1.0 + 0.006 * (TAU * 5.8 * t).sin() * (t * 4.0).min(1.0);
            let dt = f / SR * vib;
            o[0].dt = dt;
            o[1].dt = dt * 1.006;
            let x = match kind {
                "saw" => {
                    let (l, _, _) = filt.run(o[0].saw() + o[1].saw(), 1200.0 + 4500.0 * (-t * 9.0).exp(), 1.3);
                    0.45 * l
                }
                "bell" => {
                    let m = (TAU * f * 3.5 * t).sin() * 2.2 * (-t * 7.0).exp();
                    (TAU * f * t + m).sin() * (-t * 4.5).exp() * 0.9
                }
                "chip" => {
                    // a flick of the octave at the start of every note
                    o[0].dt = if t < 0.022 { dt * 2.0 } else { dt };
                    let v = o[0].pulse(if note.at % 4 == 0 { 0.25 } else { 0.125 });
                    if i % 3 == 0 {
                        hold_x = (v * 7.0).round() / 7.0;
                    }
                    hold_x * 0.5 * (0.35 + 0.65 * (-t * 7.0).exp())
                }
                "scream" => {
                    let (_, b, _) = filt.run(((o[0].saw() + o[1].saw()) * 3.0).tanh(), 900.0 + 1500.0 * (TAU * 3.0 * t).sin().abs(), 3.5);
                    (b * 2.0).tanh() * 0.6
                }
                _ => {
                    let w = 0.5 + 0.2 * (TAU * 0.9 * (start as f32 / SR + t)).sin();
                    let (l, _, _) = filt.run(o[0].pulse(w), 4200.0, 0.8);
                    0.5 * l
                }
            };
            bus.add(start + i, x * env * note.vel, 0.0);
        }
    }
    for i in 0..n {
        let g = 0.4 + 0.6 * duck[i];
        bus.l[i] *= g;
        bus.r[i] *= g;
    }
    echo(&mut bus, (3.0 * step) as usize, 0.3, 0.45);
    reverb(&mut bus, 0.1, 0.75);
    bus
}

// ---------------------------------------------------------------- vocals

fn note_name(midi: i32) -> String {
    const N: [&str; 12] = ["c", "c#", "d", "d#", "e", "f", "f#", "g", "g#", "a", "a#", "b"];
    format!("{}{}", N[midi.rem_euclid(12) as usize], midi.div_euclid(12) - 1)
}

/// A line as Zack markup, which is also what you'd paste into Zack itself.
pub fn markup(line: &Line, harmony: bool) -> String {
    let mut out = String::new();
    let mut at = line.at;
    for s in &line.syllables {
        if s.at > at {
            out += &format!("<r:{}> ", (s.at - at) as f32 / 4.0);
        }
        // the next syllable may start before this one is done
        let midi = if harmony { s.harmony } else { s.midi };
        out += &format!("<{}:{}", note_name(midi.clamp(12, 108)), s.len as f32 / 4.0);
        if s.len >= 4 {
            out += " vib=0.35";
        }
        if s.stress {
            out += " acc";
        } else {
            out += " vol=0.88";
        }
        out += &format!(">[{}] ", s.phonemes);
        at = s.at + s.len;
    }
    out.trim_end().to_string()
}

/// Word effects, on a sung line's audio. None of them changes the length, so
/// the line stays in time.
fn glitch(audio: &mut [i16], line: &Line, step: f64) {
    for g in &line.glitches {
        let from = (((g.at - line.at) as f64 * step) as usize).min(audio.len());
        let to = (from + (g.len as f64 * step) as usize).min(audio.len());
        let s = &mut audio[from..to];
        let n = s.len();
        if n < 200 {
            continue;
        }
        // short fades where slices meet, so they don't click
        let edge = |i: usize, len: usize| (i.min(len.saturating_sub(i + 1)) as f32 / 60.0).min(1.0);
        let step = step as usize;
        for fx in [Chop::Tape, Chop::Reverse, Chop::Stutter, Chop::Roll, Chop::Gate, Chop::Crush] {
            if !g.fx.contains(&fx) {
                continue;
            }
            let was = s.to_vec();
            match fx {
                Chop::Tape => {
                    for (i, x) in s.iter_mut().enumerate() {
                        // speed falls from normal to nothing
                        let t = i as f32 / n as f32;
                        let p = i as f32 * (1.0 - 0.5 * t);
                        let k = (p as usize).min(n - 2);
                        let a = was[k] as f32 + (was[k + 1] as f32 - was[k] as f32) * (p - k as f32);
                        *x = (a * (1.0 - t * t * t)) as i16;
                    }
                }
                Chop::Reverse => {
                    s.reverse();
                    for (i, x) in s.iter_mut().enumerate() {
                        *x = (*x as f32 * edge(i, n)) as i16;
                    }
                }
                Chop::Stutter | Chop::Roll => {
                    let mut at = 0;
                    let mut count = 0;
                    while at < n {
                        // short words need short slices to be heard repeating
                        let whole = step.min(n / 3).max(64);
                        let slice = if fx == Chop::Roll { (whole >> (count / 2).min(2)).max(64) } else { whole };
                        let len = slice.min(n - at);
                        for i in 0..len {
                            s[at + i] = (was[i] as f32 * if at == 0 && i < 60 { 1.0 } else { edge(i, len) }) as i16;
                        }
                        at += len;
                        count += 1;
                    }
                }
                Chop::Gate => {
                    let slice = (step / 2).min(n / 4).max(64);
                    for (i, x) in s.iter_mut().enumerate() {
                        *x = if i / slice % 2 == 1 { 0 } else { (*x as f32 * edge(i % slice, slice)) as i16 };
                    }
                }
                Chop::Crush => {
                    let peak = was.iter().map(|x| x.unsigned_abs()).max().unwrap_or(1).max(1) as f32;
                    for (i, x) in s.iter_mut().enumerate() {
                        let v = was[i - i % 9] as f32 / peak;
                        *x = ((v * 1.5).round() / 1.5 * peak * 0.8) as i16;
                    }
                }
                Chop::Up | Chop::Down => {}
            }
        }
    }
}

fn singer(song: &Song) -> Zack {
    let mut z = Zack::new();
    if let Some(v) = zack::voice_preset(&song.vocal.voice) {
        z.voice = v;
    }
    z.opts.rate = RATE;
    z.opts.bits = song.vocal.bits;
    z.opts.bpm = song.bpm as f32;
    z.opts.glide = if song.vocal.delivery == "chant" { 0.0 } else { 35.0 };
    z
}

fn vocals(song: &Song, lines: &[Line], n: usize, step: f64) -> Result<Bus, String> {
    let z = singer(song);
    let mut bus = Bus::new(n);
    let place = |bus: &mut Bus, s: &[i16], at: usize, gain: f32, pan: f32| {
        for (i, x) in s.iter().enumerate() {
            bus.add(at + i, *x as f32 / 32768.0 * gain, pan);
        }
    };
    for line in lines.iter().filter(|l| !l.syllables.is_empty()) {
        let at = (line.at as f64 * step) as usize;
        let mut main = z.say(&markup(line, false))?;
        if line.stutter {
            // glitch the last word: loop a sixteenth in every beat
            let last = line.syllables.last().map(|s| s.at - line.at).unwrap_or(0) / 4 * 4;
            let from = ((last as f64 * step) as usize).min(main.len());
            let fx = zack::Fx { stutter: Some((0.25, 1.0)), ..Default::default() };
            zack::fx::apply(&mut main[from..], &fx, RATE, song.bpm as f32);
        }
        glitch(&mut main, line, step);
        place(&mut bus, &main, at, 1.0, 0.0);
        if line.harmony {
            let mut high = z.say(&markup(line, true))?;
            glitch(&mut high, line, step);
            place(&mut bus, &high, at + 350, 0.38, -0.75);
            place(&mut bus, &main, at + 800, 0.3, 0.75);
        }
    }
    let (mut hl, mut hr) = (Svf::default(), Svf::default());
    for i in 0..n {
        bus.l[i] = hl.run(bus.l[i], 130.0, 0.7).2;
        bus.r[i] = hr.run(bus.r[i], 130.0, 0.7).2;
    }
    bus.each(|_, x| (x * 1.6).tanh() * 0.8);
    echo(&mut bus, (6.0 * step) as usize, 0.13, 0.3);
    reverb(&mut bus, 0.05, 0.7);
    Ok(bus)
}

// ---------------------------------------------------------------- all of it

pub fn render(song: &Song) -> Result<Render, String> {
    let score = arrange(song, &Zack::new());
    let step = RATE as f64 * 60.0 / song.bpm as f64 / 4.0;
    // two seconds for the last echoes to die
    let frames = (score.steps as f64 * step) as usize + 2 * RATE as usize;
    let duck = ducking(&score.drums, frames, step);
    let stems = std::thread::scope(|s| {
        let (sc, duck) = (&score, &duck);
        let done = |mut b: Bus, level: f32| {
            b.centre();
            b.level(level);
            b.stem()
        };
        let v = s.spawn(move || vocals(song, &sc.vocals, frames, step).map(|b| done(b, 0.150)));
        let d = s.spawn(move || done(drums(song, &sc.drums, frames, step), 0.150));
        let b = s.spawn(move || done(bass(song, &sc.bass, frames, step, duck), 0.105));
        let c = s.spawn(move || done(chords(song, &sc.chords, frames, step, duck), 0.074));
        let l = s.spawn(move || done(lead(song, &sc.lead, frames, step, duck), 0.066));
        let gone = |_| "the synth crashed on this song".to_string();
        Ok::<_, String>(vec![
            v.join().map_err(gone)??,
            d.join().map_err(gone)?,
            b.join().map_err(gone)?,
            c.join().map_err(gone)?,
            l.join().map_err(gone)?,
        ])
    })?;
    Ok(Render { stems, frames, step, score })
}
