//! Score -> audio. Five stereo stems (vocals, drums, bass, chords, lead),
//! all made from scratch here except the voice, which is Zack.

use crate::arrange::{arrange, BeatFx, Drum, Hit, Line, Note, Rng, Score};
use crate::fx;
use crate::song::{Chop, Song};
use std::f32::consts::{PI, TAU};
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use zack::Zack;

pub const RATE: u32 = 44100;
const SR: f32 = RATE as f32;

/// Interleaved stereo.
pub type Stem = Vec<i16>;

pub struct Render {
    /// In `LANES` order.
    pub stems: Vec<Arc<Stem>>,
    /// What each stem was made from, to tell when it can be reused.
    keys: [u64; 5],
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

/// Everything that makes one drum kit sound unlike another.
struct Kit {
    /// Kick: start and end pitch, how fast it falls, how fast it fades, drive, seconds, click.
    kick: (f32, f32, f32, f32, f32, f32, f32),
    /// Snare body: pitch, how fast it fades, level.
    body: (f32, f32, f32),
    /// Snare noise: filter, how fast it fades, level.
    hiss: (f32, f32, f32),
    snare_drive: f32,
    snare_secs: f32,
    /// Start the snare with three quick bursts, like hands.
    clap: bool,
    /// Struck metal in the snare.
    clang: f32,
    /// Hats: filter, metal, noise, how fast the closed and the open one fade.
    hat: (f32, f32, f32, f32, f32),
    tom: f32,
    /// Reverb amount and length.
    room: (f32, f32),
    /// Sampler damage: samples held, and levels. (1, 0) is clean.
    damage: (usize, f32),
    /// Everything above this is rolled off. 0 is off.
    dull: f32,
    /// How late every second sixteenth lands, as a share of a step.
    swing: f32,
    /// Square kick and steppy noise, like an old sound chip.
    chip: bool,
}

fn kit(name: &str) -> Kit {
    let punchy = Kit {
        kick: (230.0, 52.0, 34.0, 10.0, 2.4, 0.3, 0.5),
        body: (185.0, 26.0, 0.8),
        hiss: (2300.0, 17.0, 1.1),
        snare_drive: 1.6,
        snare_secs: 0.24,
        clap: false,
        clang: 0.0,
        hat: (7500.0, 0.6, 0.6, 75.0, 13.0),
        tom: 95.0,
        room: (0.05, 0.55),
        damage: (1, 0.0),
        dull: 0.0,
        swing: 0.0,
        chip: false,
    };
    match name {
        "808" => Kit {
            kick: (150.0, 46.0, 38.0, 4.5, 1.4, 0.7, 0.5),
            body: (185.0, 26.0, 0.0),
            hiss: (1500.0, 22.0, 1.5),
            clap: true,
            ..punchy
        },
        // hard, clicky kick and long sizzling hats
        "909" => Kit {
            kick: (290.0, 50.0, 48.0, 7.5, 3.0, 0.36, 1.0),
            body: (205.0, 30.0, 0.7),
            hiss: (3300.0, 14.0, 1.2),
            hat: (8200.0, 0.9, 0.35, 60.0, 8.5),
            tom: 120.0,
            ..punchy
        },
        // a kick that's half a bass line, a sharp clap, ticking hats
        "trap" => Kit {
            kick: (150.0, 40.0, 30.0, 3.0, 2.6, 0.95, 0.4),
            body: (240.0, 40.0, 0.35),
            hiss: (2700.0, 19.0, 1.5),
            clap: true,
            hat: (9000.0, 0.45, 1.7, 110.0, 16.0),
            tom: 70.0,
            ..punchy
        },
        // dry and robotic
        "electro" => Kit {
            kick: (190.0, 56.0, 70.0, 7.0, 1.2, 0.4, 0.15),
            body: (235.0, 18.0, 1.0),
            hiss: (4200.0, 28.0, 0.9),
            hat: (6800.0, 2.1, 0.1, 80.0, 18.0),
            tom: 170.0,
            room: (0.02, 0.4),
            ..punchy
        },
        // short, bouncy and late
        "garage" => Kit {
            kick: (220.0, 60.0, 50.0, 16.0, 2.0, 0.22, 0.6),
            body: (430.0, 45.0, 1.1),
            hiss: (4000.0, 32.0, 0.8),
            snare_secs: 0.16,
            hat: (8800.0, 0.5, 0.7, 85.0, 17.0),
            tom: 140.0,
            room: (0.09, 0.5),
            swing: 0.24,
            ..punchy
        },
        "breaks" => Kit {
            kick: (190.0, 62.0, 40.0, 13.0, 2.2, 0.3, 0.5),
            room: (0.10, 0.55),
            damage: (2, 90.0),
            ..punchy
        },
        // breaks sped up on a cheap sampler: everything higher and tighter
        "jungle" => Kit {
            kick: (250.0, 80.0, 48.0, 17.0, 2.0, 0.24, 0.7),
            body: (265.0, 30.0, 1.1),
            hiss: (3200.0, 21.0, 1.1),
            hat: (6200.0, 0.35, 0.9, 50.0, 12.0),
            tom: 150.0,
            room: (0.17, 0.62),
            damage: (2, 48.0),
            ..punchy
        },
        // a small room with a real drummer in it, more or less
        "acoustic" => Kit {
            kick: (125.0, 64.0, 55.0, 17.0, 1.3, 0.3, 0.3),
            body: (195.0, 17.0, 1.1),
            hiss: (1900.0, 14.0, 0.85),
            snare_drive: 1.2,
            snare_secs: 0.32,
            hat: (6400.0, 0.25, 0.85, 48.0, 9.0),
            tom: 105.0,
            room: (0.14, 0.68),
            ..punchy
        },
        // dusty, soft and behind the beat
        "lofi" => Kit {
            kick: (115.0, 56.0, 40.0, 12.0, 1.6, 0.34, 0.15),
            body: (170.0, 24.0, 0.9),
            hiss: (1500.0, 20.0, 0.9),
            hat: (5200.0, 0.2, 0.7, 70.0, 16.0),
            tom: 85.0,
            room: (0.08, 0.6),
            damage: (3, 36.0),
            dull: 4200.0,
            swing: 0.16,
            ..punchy
        },
        "gabber" => Kit {
            kick: (330.0, 52.0, 22.0, 7.0, 9.0, 0.32, 0.5),
            hiss: (2300.0, 13.0, 1.1),
            ..punchy
        },
        // sheet metal in an empty factory
        "industrial" => Kit {
            kick: (420.0, 46.0, 16.0, 6.0, 16.0, 0.42, 1.0),
            body: (128.0, 12.0, 0.7),
            hiss: (1100.0, 10.0, 0.9),
            snare_drive: 3.5,
            snare_secs: 0.42,
            clang: 0.9,
            hat: (4300.0, 2.4, 0.5, 42.0, 9.0),
            tom: 62.0,
            room: (0.2, 0.8),
            damage: (2, 30.0),
            ..punchy
        },
        "chip" => Kit { kick: (420.0, 50.0, 30.0, 13.0, 1.0, 0.3, 0.5), hiss: (2300.0, 20.0, 1.0), chip: true, ..punchy },
        _ => punchy,
    }
}

fn one_shot(k: &Kit, drum: Drum, rng: &mut Rng) -> Vec<f32> {
    let secs = match drum {
        Drum::Kick => k.kick.5,
        Drum::Snare => k.snare_secs,
        Drum::Hat => (4.5 / k.hat.3).max(0.06),
        Drum::OpenHat => (3.0 / k.hat.4).max(0.28),
        Drum::Tom => 0.25,
        Drum::Crash => 1.6,
        Drum::Riser => 0.0,
    };
    let n = (secs * SR) as usize;
    let mut out = Vec::with_capacity(n);
    let mut phase = 0.0f32;
    let mut filt = Svf::default();
    let mut metal: Vec<Osc> = [263.0, 400.0, 421.0, 474.0, 587.0, 845.0].iter().map(|f| Osc::new(f * 9.3, 0.1)).collect();
    let mut sheet: Vec<Osc> = [311.0, 447.0, 683.0, 1129.0].iter().map(|f| Osc::new(*f, 0.0)).collect();
    let mut hold = 0.0;
    for i in 0..n {
        let t = i as f32 / SR;
        let end = ((n - i) as f32 / 300.0).min(1.0);
        let white = 2.0 * rng.next() - 1.0;
        if i % 5 == 0 {
            hold = white.signum() * 0.8;
        }
        let noise = if k.chip { hold } else { white };
        let x = match drum {
            Drum::Kick => {
                let (hi, lo, drop, decay, drive, _, click) = k.kick;
                phase += (lo + (hi - lo) * (-t * drop).exp()) / SR;
                let s = (TAU * phase).sin();
                let s = if k.chip { s.signum() * 0.8 } else { s };
                let click = white * (-t * 900.0).exp() * click;
                ((s * (-t * decay).exp() + click) * drive).tanh()
            }
            Drum::Snare => {
                let (f, fade, level) = k.body;
                let body = ((TAU * f * t).sin() + 0.6 * (TAU * f * (331.0 / 185.0) * t).sin()) * (-t * fade).exp();
                let (fc, decay, amount) = k.hiss;
                let (_, band, high) = filt.run(noise, fc, 0.9);
                let env = if k.clap && t < 0.03 { (-(t % 0.01) * 200.0).exp() } else { (-t * decay).exp() };
                let hiss = (0.8 * band + 0.55 * high) * env;
                let clang = if k.clang > 0.0 {
                    k.clang * sheet.iter_mut().map(|o| o.pulse(0.5)).sum::<f32>() / 4.0 * (-t * 14.0).exp()
                } else {
                    0.0
                };
                let x = if k.chip { noise * (-t * decay).exp() } else { level * body + amount * hiss + clang };
                (x * k.snare_drive).tanh()
            }
            Drum::Hat | Drum::OpenHat => {
                let ring: f32 = metal.iter_mut().map(|o| o.pulse(0.5)).sum::<f32>() / 6.0;
                let (fc, tin, air, closed, open) = k.hat;
                let (_, _, high) = filt.run(if k.chip { noise } else { tin * ring + air * noise }, fc, 0.8);
                high * (-t * if drum == Drum::Hat { closed } else { open }).exp() * 0.7
            }
            Drum::Tom => {
                phase += (k.tom + 110.0 * (-t * 22.0).exp()) / SR;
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
    let k = kit(&song.sounds.drums);
    let mut rng = Rng(99);
    let kinds = [Drum::Kick, Drum::Snare, Drum::Hat, Drum::OpenHat, Drum::Tom, Drum::Crash];
    let shots: Vec<(Drum, Vec<f32>)> = kinds.iter().map(|d| (*d, one_shot(&k, *d, &mut rng))).collect();
    let mut bus = Bus::new(n);
    let mut low = Bus::new(n); // the kick stays out of the room and the grit
    for h in hits {
        let late = if h.at % 2 == 1 { k.swing as f64 } else { 0.0 };
        let start = ((h.at as f64 + late + h.off as f64) * step) as usize;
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
    reverb(&mut bus, k.room.0, k.room.1);
    let grit = song.sounds.grit as f32;
    // some kits are sampled badly on purpose
    let (hold, levels) = if k.damage.0 > 1 { (k.damage.0 + song.sounds.grit as usize / 4, k.damage.1) } else { (1, 32768.0) };
    let (mut hl, mut hr) = (0.0, 0.0);
    let (mut fl, mut fr) = (Svf::default(), Svf::default());
    for i in 0..n {
        if i % hold == 0 {
            hl = (bus.l[i] * levels).round() / levels;
            hr = (bus.r[i] * levels).round() / levels;
        }
        let d = 1.0 + 0.35 * grit;
        let soft = |x: f32| (x * d).tanh() / d.sqrt();
        bus.l[i] = soft(hl) + low.l[i];
        bus.r[i] = soft(hr) + low.r[i];
        if k.dull > 0.0 {
            bus.l[i] = fl.run(bus.l[i], k.dull, 0.7).0;
            bus.r[i] = fr.run(bus.r[i], k.dull, 0.7).0;
        }
    }
    bus
}

/// Gain curve that dips on every kick, so bass and chords breathe with it.
fn ducking(hits: &[Hit], n: usize, step: f64) -> Vec<f32> {
    let mut g = vec![1.0f32; n];
    let len = (0.22 * SR) as usize;
    for h in hits.iter().filter(|h| h.drum == Drum::Kick) {
        let s = ((h.at as f64 + h.off as f64) * step) as usize;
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
                // a filter that opens four times a beat, then twice
                "wobble" => {
                    let steps = (start as f64 / step + i as f64 / step) as f32;
                    let rate = if (steps / 8.0) as usize % 2 == 0 { 4.0 } else { 2.0 };
                    let open = 0.5 - 0.5 * (TAU * steps / 8.0 * rate).cos();
                    let (l, _, _) = filt.run(o[0].saw() + o[1].pulse(0.5), 130.0 + (1500.0 + 180.0 * grit) * open * open, 3.5);
                    (l * 1.4).tanh() * 0.75
                }
                // folded over on itself until it buzzes
                "fuzz" => {
                    let x = (o[0].saw() + 0.7 * o[2].saw()) * (9.0 + 1.6 * grit) * (0.5 + 0.5 * (-t * 5.0).exp());
                    let (l, _, _) = filt.run(x.sin(), 5200.0, 1.0);
                    0.7 * l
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
                // glassy bells, a different one per note
                "crystal" => {
                    let m = (TAU * f * 5.02 * t).sin() * 1.6 * (-t * 9.0).exp();
                    let x = (TAU * f * 2.0 * t + m).sin() * 0.7 + 0.3 * harm[0].sine();
                    let side = if note.midi % 2 == 0 { 0.35 } else { -0.35 };
                    (l, r) = (x * (0.6 - side), x * (0.6 + side));
                    env *= (-t * 3.0).exp();
                    12000.0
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
            o[2].dt = dt * 2.0;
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
                // supersaw and its octave, squashed: sugar and distortion
                "hyper" => {
                    let x = o[0].saw() + o[1].saw() + 0.8 * o[2].saw();
                    let (_, _, h) = filt.run((x * 1.8).tanh(), 380.0, 0.7);
                    0.5 * h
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

/// Word effects, on a sung line's audio. None of them moves anything else, so
/// the line stays in time.
fn glitch(audio: &mut Vec<i16>, line: &Line, step: f64) {
    for g in &line.glitches {
        let from = (((g.at - line.at) as f64 * step) as usize).min(audio.len());
        let to = (from + (g.len as f64 * step) as usize).min(audio.len());
        let mut s: Vec<f32> = audio[from..to].iter().map(|x| *x as f32).collect();
        // a fixed order, so it doesn't matter which was ticked first
        for fx in [Chop::Tape, Chop::Reverse, Chop::Scratch, Chop::Freeze, Chop::Stutter, Chop::Roll, Chop::Gate, Chop::Ring, Chop::Crush] {
            if g.fx.contains(&fx) {
                fx::mangle(&mut s, fx, step as usize);
            }
        }
        for (x, y) in audio[from..to].iter_mut().zip(&s) {
            *x = *y as i16;
        }
        if g.fx.contains(&Chop::Echo) {
            for k in 1..=4usize {
                let at = from + (3.0 * k as f64 * step) as usize;
                if audio.len() < at + s.len() {
                    audio.resize(at + s.len(), 0);
                }
                let gain = 0.6f32.powi(k as i32);
                for (i, y) in s.iter().enumerate() {
                    audio[at + i] = (audio[at + i] as f32 + y * gain).clamp(-32768.0, 32767.0) as i16;
                }
            }
        }
    }
}

/// The glitch track, on one finished lane. Every lane gets the same treatment
/// at the same moment, so together it sounds like the whole mix was mangled.
fn beat_glitch(bus: &mut Bus, beats: &[BeatFx], vocals: bool, step: f64) {
    for b in beats.iter().filter(|b| !vocals || b.vocals) {
        let from = ((b.at as f64 * step) as usize).min(bus.l.len());
        let to = (((b.at + b.len) as f64 * step) as usize).min(bus.l.len());
        for side in [&mut bus.l, &mut bus.r] {
            fx::mangle(&mut side[from..to], b.fx, step as usize);
        }
    }
}

/// Mix the one-shot effects in.
fn sound_effects(song: &Song, bus: &mut Bus, sounds: &[(usize, char)], step: f64) {
    for (at, kind) in sounds {
        let pan = match kind {
            'z' | 'p' | 'n' | 'g' => [-0.5, 0.5, 0.0][*at / 4 % 3],
            _ => 0.0,
        };
        let gain = match kind {
            'p' | 'g' => 0.85,
            'n' | 'w' => 0.62,
            'z' | 's' => 0.5,
            _ => 0.42,
        };
        let start = (*at as f64 * step) as usize;
        for (i, x) in fx::one_shot(song, *kind, (4.0 * step) as usize, song.seed ^ *at as u64).into_iter().enumerate() {
            bus.add(start + i, x * gain, pan);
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
            let loops = zack::Fx { stutter: Some((0.25, 1.0)), ..Default::default() };
            zack::fx::apply(&mut main[from..], &loops, RATE, song.bpm as f32);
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
    render_from(song, None)
}

/// Render, reusing the stems of `last` that would come out the same. Most
/// edits touch one lane, so this is what makes editing feel quick.
pub fn render_from(song: &Song, last: Option<&Render>) -> Result<Render, String> {
    let score = arrange(song, &Zack::new());
    let step = RATE as f64 * 60.0 / song.bpm as f64 / 4.0;
    // two seconds for the last echoes to die
    let frames = (score.steps as f64 * step) as usize + 2 * RATE as usize;
    let duck = ducking(&score.drums, frames, step);
    let kicks: Vec<(usize, f32, f32)> = score.drums.iter().filter(|h| h.drum == Drum::Kick).map(|h| (h.at, h.off, h.vel)).collect();
    let s = &song.sounds;
    let key = |lane: String| {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (lane, frames, song.bpm, format!("{:?}", score.beats)).hash(&mut h);
        h.finish()
    };
    // everything each lane's sound depends on
    let keys = [
        key(format!("{:?}{:?}", score.vocals, song.vocal)),
        key(format!("{:?}{}{}{:?}{}{}{}", score.drums, s.drums, s.grit, score.sounds, song.key, song.scale, song.seed)),
        key(format!("{:?}{}{}{kicks:?}", score.bass, s.bass, s.grit)),
        key(format!("{:?}{}{kicks:?}", score.chords, s.chords)),
        key(format!("{:?}{}{kicks:?}", score.lead, s.lead)),
    ];
    let make = |lane: usize| -> Result<Arc<Stem>, String> {
        if let Some(r) = last.filter(|r| r.keys[lane] == keys[lane]) {
            return Ok(r.stems[lane].clone());
        }
        let (mut b, level) = match lane {
            0 => (vocals(song, &score.vocals, frames, step)?, 0.150),
            1 => (drums(song, &score.drums, frames, step), 0.150),
            2 => (bass(song, &score.bass, frames, step, &duck), 0.105),
            3 => (chords(song, &score.chords, frames, step, &duck), 0.074),
            _ => (lead(song, &score.lead, frames, step, &duck), 0.066),
        };
        b.centre();
        b.level(level);
        if lane == 1 {
            sound_effects(song, &mut b, &score.sounds, step);
        }
        beat_glitch(&mut b, &score.beats, lane == 0, step);
        Ok(Arc::new(b.stem()))
    };
    let stems = std::thread::scope(|s| {
        let make = &make;
        let jobs: Vec<_> = (0..5).map(|k| s.spawn(move || make(k))).collect();
        jobs.into_iter()
            .map(|j| j.join().map_err(|_| "the synth crashed on this song".to_string())?)
            .collect::<Result<Vec<_>, String>>()
    })?;
    Ok(Render { stems, keys, frames, step, score })
}

/// A quick listen to one sound, in mono.
pub enum Taste {
    /// A bar of the current kit.
    Kit,
    Drum(Drum),
    Bass(i32),
    Lead(i32),
    Chord(i32),
    Effect(char),
}

pub fn taste(song: &Song, what: Taste) -> Vec<f32> {
    // a steady tempo, so sounds can be compared
    let step = RATE as f64 * 60.0 / 120.0 / 4.0;
    let hit = |at: usize, drum: Drum, vel: f32| Hit { at, drum, vel, len: 0, off: 0.0 };
    let n = match what {
        Taste::Kit => (18.0 * step) as usize,
        Taste::Effect(_) => (20.0 * step) as usize,
        _ => RATE as usize,
    };
    let still = vec![1.0; n];
    let note = |midi: i32| [Note { at: 0, len: 3, midi, vel: 1.0 }];
    let bus = match what {
        Taste::Kit => {
            let mut hits: Vec<Hit> = (0..16).map(|s| hit(s, if s == 14 { Drum::OpenHat } else { Drum::Hat }, [1.0, 0.5, 0.8, 0.5][s % 4])).collect();
            hits.extend([0, 7, 10].map(|s| hit(s, Drum::Kick, 1.0)));
            hits.extend([4, 12].map(|s| hit(s, Drum::Snare, 1.0)));
            drums(song, &hits, n, step)
        }
        Taste::Drum(d) => drums(song, &[hit(0, d, 1.0)], n, step),
        Taste::Bass(m) => bass(song, &note(m), n, step, &still),
        Taste::Lead(m) => lead(song, &note(m), n, step, &still),
        Taste::Chord(d) => {
            let notes: Vec<Note> = (0..3).map(|i| Note { at: 0, len: 4, midi: 57 + (song.root() + song.degree(d + 2 * i) - 57).rem_euclid(12), vel: 1.0 }).collect();
            chords(song, &notes, n, step, &still)
        }
        Taste::Effect(c) => {
            let mut b = Bus::new(n);
            sound_effects(song, &mut b, &[(0, c)], step);
            b
        }
    };
    let mono: Vec<f32> = bus.l.iter().zip(&bus.r).map(|(l, r)| 0.5 * (l + r)).collect();
    let peak = mono.iter().fold(1e-3f32, |p, x| p.max(x.abs()));
    mono.into_iter().map(|x| x * 0.5 / peak).collect()
}
