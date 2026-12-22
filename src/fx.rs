//! Glitch tools: effects that mangle a stretch of audio without changing its
//! length, one-shot sound effects, and the dice that place them.

use crate::arrange::Rng;
use crate::song::*;
use crate::synth::RATE;
use std::f32::consts::TAU;

/// Effects for the glitch track, one letter per beat: letter, effect, name, what it does.
pub const BEATS: [(char, Chop, &str, &str); 12] = [
    ('s', Chop::Stutter, "Stutter", "Repeat the start of the beat"),
    ('r', Chop::Roll, "Roll", "Repeat it faster and faster"),
    ('v', Chop::Reverse, "Reverse", "Play it backwards"),
    ('g', Chop::Gate, "Gate", "Cut it into slices"),
    ('t', Chop::Tape, "Tape stop", "Slow to a halt. Paint several beats for a longer stop"),
    ('x', Chop::Scratch, "Scratch", "Rub it back and forth"),
    ('f', Chop::Freeze, "Freeze", "Hold one instant as a buzz"),
    ('u', Chop::Up, "Double speed", "Twice as fast, an octave up"),
    ('d', Chop::Down, "Half speed", "Twice as slow, an octave down"),
    ('c', Chop::Crush, "Crush", "Wreck it"),
    ('n', Chop::Ring, "Ring", "Turn it metallic"),
    ('m', Chop::Mute, "Drop out", "Silence"),
];

/// One-shot sounds, one letter per beat: letter, name, what it is.
pub const SOUNDS: [(char, &str, &str); 10] = [
    ('b', "Boom", "A long falling sub"),
    ('i', "Impact", "A big hit with a noisy tail"),
    ('z', "Zap", "A laser"),
    ('p', "Blips", "A burst of random computer notes, in key"),
    ('n', "Static", "A beat of torn-up noise"),
    ('g', "Glass", "Something breaks"),
    ('w', "Rewind", "Tape spooling back"),
    ('s', "Siren", "A bar of alarm"),
    ('u', "Riser", "A bar of build-up"),
    ('f', "Faller", "A bar of coming down"),
];

pub fn beat_fx(c: char) -> Option<Chop> {
    BEATS.iter().find(|b| b.0 == c).map(|b| b.1)
}

fn between(was: &[f32], p: f32) -> f32 {
    let k = (p.max(0.0) as usize).min(was.len() - 2);
    was[k] + (was[k + 1] - was[k]) * (p - k as f32).clamp(0.0, 1.0)
}

/// Apply one effect in place. `step` is a sixteenth note in samples.
pub fn mangle(s: &mut [f32], fx: Chop, step: usize) {
    let n = s.len();
    if n < 200 {
        return;
    }
    // short fades where slices meet, so they don't click
    let edge = |i: usize, len: usize| (i.min(len.saturating_sub(i + 1)) as f32 / 60.0).min(1.0);
    let was = s.to_vec();
    match fx {
        Chop::Tape => {
            for (i, x) in s.iter_mut().enumerate() {
                // speed falls from normal to nothing
                let t = i as f32 / n as f32;
                *x = between(&was, i as f32 * (1.0 - 0.5 * t)) * (1.0 - t * t * t);
            }
        }
        Chop::Reverse => {
            s.reverse();
            for (i, x) in s.iter_mut().enumerate() {
                *x *= edge(i, n);
            }
        }
        Chop::Stutter | Chop::Roll => {
            let (mut at, mut count) = (0, 0);
            while at < n {
                // short words need short slices to be heard repeating
                let whole = step.min(n / 3).max(64);
                let slice = if fx == Chop::Roll { (whole >> (count / 2).min(2)).max(64) } else { whole };
                let len = slice.min(n - at);
                for i in 0..len {
                    s[at + i] = was[i] * if at == 0 && i < 60 { 1.0 } else { edge(i, len) };
                }
                at += len;
                count += 1;
            }
        }
        Chop::Gate => {
            let slice = (step / 2).min(n / 4).max(64);
            for (i, x) in s.iter_mut().enumerate() {
                *x = if i / slice % 2 == 1 { 0.0 } else { *x * edge(i % slice, slice) };
            }
        }
        Chop::Crush => {
            let peak = was.iter().fold(1e-6f32, |p, x| p.max(x.abs()));
            for (i, x) in s.iter_mut().enumerate() {
                *x = (was[i - i % 9] / peak * 1.5).round() / 1.5 * peak * 0.8;
            }
        }
        Chop::Freeze => {
            // one grain from just after the start, round and round
            let len = (step / 5).clamp(150, 1100).min(n / 2);
            let from = (n / 10).min(n - len);
            for (i, x) in s.iter_mut().enumerate() {
                let k = i % len;
                *x = was[from + k] * edge(k, len) * (1.0 - 0.35 * i as f32 / n as f32);
            }
        }
        Chop::Scratch => {
            let reach = (step as f32 * 1.4).min(n as f32 * 0.5);
            for (i, x) in s.iter_mut().enumerate() {
                let t = i as f32 / n as f32;
                // forward and back, a little quicker each time
                *x = between(&was, reach * (0.5 - 0.5 * (TAU * (1.6 * t + 1.2 * t * t)).cos())) * edge(i, n);
            }
        }
        Chop::Ring => {
            for (i, x) in s.iter_mut().enumerate() {
                let t = i as f32 / RATE as f32;
                *x *= 1.4 * (TAU * (410.0 + 90.0 * (TAU * 3.0 * t).sin()) * t).sin();
            }
        }
        Chop::Up => {
            let half = n / 2;
            for (i, x) in s.iter_mut().enumerate() {
                let k = i % half.max(1);
                *x = between(&was, 2.0 * k as f32) * edge(k, half);
            }
        }
        Chop::Down => {
            for (i, x) in s.iter_mut().enumerate() {
                *x = between(&was, 0.5 * i as f32) * edge(i, n);
            }
        }
        Chop::Mute => {
            for (i, x) in s.iter_mut().enumerate() {
                *x *= 1.0 - edge(i, n);
            }
        }
        // these reach outside the stretch, so the singer handles them
        Chop::Echo => {}
    }
}

/// A one-shot, in mono. `beat` is a beat in samples; `seed` varies the random ones.
pub fn one_shot(song: &Song, kind: char, beat: usize, seed: u64) -> Vec<f32> {
    let sr = RATE as f32;
    let mut rng = Rng(seed);
    let bar = beat * 4;
    let n = match kind {
        'b' => (1.6 * sr) as usize,
        'i' => (1.3 * sr) as usize,
        'z' => (0.3 * sr) as usize,
        'g' => (0.9 * sr) as usize,
        's' | 'u' | 'f' => bar,
        _ => beat,
    };
    let mut phase = 0.0f32;
    let mut low = 0.0f32;
    let mut held = 0.0f32;
    let mut on = true;
    let mut pitch = 440.0f32;
    let glass: Vec<(f32, f32, f32)> =
        (0..14).map(|_| (1800.0 + 6500.0 * rng.next(), 0.12 * rng.next() * rng.next(), 9.0 + 25.0 * rng.next())).collect();
    let mut out: Vec<f32> = (0..n)
        .map(|i| {
            let t = i as f32 / sr;
            let p = i as f32 / n as f32;
            let white = 2.0 * rng.next() - 1.0;
            match kind {
                'b' => {
                    phase += (30.0 + 75.0 * (-t * 3.2).exp()) / sr;
                    ((TAU * phase).sin() * 2.2).tanh() * (-t * 1.9).exp() * 0.8
                }
                'i' => {
                    phase += (38.0 + 150.0 * (-t * 14.0).exp()) / sr;
                    low += (0.03 + 0.5 * (-t * 5.0).exp()) * (white - low);
                    ((TAU * phase).sin() * (-t * 5.0).exp() * 2.0 + low * (-t * 3.0).exp() * 1.6).tanh() * 0.7
                }
                'z' => {
                    phase += (90.0 + 4200.0 * (-t * 17.0).exp()) / sr;
                    (if phase.fract() < 0.5 { 0.5 } else { -0.5 } + 0.4 * (TAU * phase).sin()) * (1.0 - p) * 0.45
                }
                'p' => {
                    // a new note every thirty-second, sometimes a rest
                    if i % (beat / 8).max(1) == 0 {
                        on = rng.next() < 0.8;
                        let d = [1, 3, 5, 8, 10, 12, 15][rng.below(7)];
                        pitch = 440.0 * 2f32.powf((72 + song.root() + song.degree(d) - 69 - 12) as f32 / 12.0);
                    }
                    phase += pitch / sr;
                    if on { (if phase.fract() < 0.25 { 0.3 } else { -0.1 }) * (1.0 - (i % (beat / 8).max(1)) as f32 / (beat / 8).max(1) as f32) } else { 0.0 }
                }
                'n' => {
                    if i % (beat / 16).max(1) == 0 {
                        on = rng.next() < 0.6;
                        pitch = 1.0 + 40.0 * rng.next() * rng.next();
                    }
                    if i % pitch as usize == 0 {
                        held = white;
                    }
                    if on { held * 0.3 } else { 0.0 }
                }
                'g' => glass.iter().filter(|g| t >= g.1).map(|(f, at, d)| (TAU * f * (t - at)).sin() * (-(t - at) * d).exp()).sum::<f32>() * 0.09,
                'w' => {
                    // a tape's worth of tones flying past, getting faster
                    let f = 300.0 + 2600.0 * p * p + 500.0 * (TAU * 11.0 * t).sin();
                    phase += f.max(60.0) / sr;
                    ((TAU * phase).sin() * (0.5 + 0.5 * (TAU * 23.0 * t).sin()) + 0.15 * white) * 0.3 * (1.0 - p * p * p)
                }
                's' => {
                    phase += (720.0 + 330.0 * (TAU * 4.0 * p).sin()) / sr;
                    ((TAU * phase).sin() * 2.5).tanh() * 0.2
                }
                _ => {
                    // riser, or the same thing upside down
                    let q = if kind == 'f' { 1.0 - p } else { p };
                    phase += 110.0 * 2f32.powf(4.0 * q) / sr;
                    low += (0.02 + 0.6 * q * q) * (white - low);
                    (0.5 * (2.0 * phase.fract() - 1.0) * (0.3 + 0.7 * q) + low) * q * q * 0.4
                }
            }
        })
        .collect();
    let len = out.len();
    for (i, x) in out.iter_mut().enumerate() {
        *x *= ((len - i) as f32 / 400.0).min(1.0) * (i as f32 / 40.0).min(1.0);
    }
    out
}

impl Song {
    /// Throw effects over a section's glitch track. `amount` is 0 to 1.
    pub fn scatter(&mut self, index: usize, amount: f32, seed: u64) {
        let Some(s) = self.sections.get_mut(index) else { return };
        let mut rng = Rng(seed);
        let n = s.bars() * 4;
        // mostly short, sharp ones; the big gestures are saved for bar ends
        let small = ['s', 's', 'r', 'g', 'c', 'x', 'u', 'n', 'v'];
        let big = ['r', 't', 'm', 'v', 'f', 's', 'd'];
        let mut out: Vec<char> = vec!['.'; n];
        for (b, c) in out.iter_mut().enumerate() {
            let turn = b % 8 == 7;
            let odds = match b % 16 {
                15 => 0.95,
                7 => 0.7,
                0 => 0.0, // let the section land first
                3 | 11 => 0.35,
                _ => 0.12,
            };
            if rng.next() < odds * (0.4 + amount) {
                *c = if turn { big[rng.below(big.len())] } else { small[rng.below(small.len())] };
            }
        }
        if out.iter().all(|c| *c == '.') {
            out[n - 1] = 's';
        }
        s.beats = out.into_iter().collect();
    }

    /// One roll of the dice over the whole song. Locked lanes keep their notes
    /// and words; the glitch track plays over everything.
    pub fn glitchify(&mut self, seed: u64) {
        let mut rng = Rng(seed);
        let count = self.sections.len();
        let mut chorus = false;
        for i in 0..count {
            let role = self.sections[i].role;
            let amount = match role {
                Role::Drop => 0.8,
                Role::Chorus => 0.55,
                Role::Verse | Role::Build => 0.4,
                Role::Bridge | Role::Outro => 0.3,
                Role::Intro => 0.1,
            };
            self.scatter(i, amount, seed.wrapping_add(1 + i as u64 * 7919));
            let next = self.sections.get(i + 1).map(|s| s.role);
            let s = &mut self.sections[i];
            let n = s.bars() * 4;
            let mut fx: Vec<char> = vec!['.'; n];
            if matches!(role, Role::Chorus | Role::Drop) {
                fx[0] = ['b', 'i'][rng.below(2)];
            }
            // the bar before something big builds up to it; Build already does
            if matches!(next, Some(Role::Chorus | Role::Drop)) && role != Role::Build && n >= 4 {
                fx[n - 4] = 'u';
            }
            for c in fx.iter_mut().skip(1) {
                if *c == '.' && rng.next() < 0.1 * amount + 0.02 {
                    *c = ['z', 'p', 'p', 'n', 'g', 'w'][rng.below(6)];
                }
            }
            s.sounds = fx.into_iter().collect();
            if self.locks[0] {
                continue;
            }
            let words = self.sections[i].has_words();
            if self.sections[i].is_chopped() {
                self.sections[i].chop = 1 + rng.below(100_000) as u32;
            } else if words && !(role == Role::Chorus && chorus) {
                self.sprinkle(i, seed ^ (i as u64 + 3) << 20);
            }
            chorus |= role == Role::Chorus;
        }
        if !self.locks[1] {
            let own = self.sections.iter_mut().filter_map(|s| s.own.as_mut());
            for p in self.parts.iter_mut().chain(own) {
                p.hat = rolls(&p.hat, 0.3, &mut rng);
                p.snare = rolls(&p.snare, 0.12, &mut rng);
            }
            self.sounds.grit = self.sounds.grit.max(6);
        }
        self.sanitize();
    }
}

/// Turn some plain hits into fast rolls.
fn rolls(pattern: &str, odds: f32, rng: &mut Rng) -> String {
    pattern
        .chars()
        .map(|c| if c != '.' { if rng.next() < odds { ['2', '3', '4'][rng.below(3)] } else { 'x' } } else { c })
        .collect()
}
