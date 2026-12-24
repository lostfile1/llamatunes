//! Song -> score. Turns the model's loops, chords and lyrics into timed
//! notes: which instruments play in which section, fills, build-ups, and
//! where every sung syllable lands.

use crate::song::{Chop, Role, Song, STEPS};
use zack::phonemes::PHONEMES;
use zack::{Token, Zack};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Drum {
    Kick,
    Snare,
    Hat,
    OpenHat,
    Tom,
    Crash,
    Riser,
}

/// Times and lengths are in sixteenth-note steps from the start of the song.
#[derive(Clone, Debug)]
pub struct Hit {
    pub at: usize,
    pub drum: Drum,
    pub vel: f32,
    /// Only used by `Riser`.
    pub len: usize,
    /// How far past `at` it lands, in steps. Rolls use this.
    pub off: f32,
}

#[derive(Clone, Debug)]
pub struct Note {
    pub at: usize,
    pub len: usize,
    pub midi: i32,
    pub vel: f32,
}

#[derive(Clone, Debug)]
pub struct Syllable {
    pub text: String,
    /// Zack phonemes, without the brackets.
    pub phonemes: String,
    pub at: usize,
    pub len: usize,
    pub midi: i32,
    /// A third above, inside the scale.
    pub harmony: i32,
    pub stress: bool,
}

#[derive(Clone, Debug)]
pub struct Line {
    pub at: usize,
    pub syllables: Vec<Syllable>,
    pub harmony: bool,
    pub stutter: bool,
    pub glitches: Vec<Glitched>,
}

/// Effects on a stretch of a sung line. Octave jumps are already in the notes.
#[derive(Clone, Debug)]
pub struct Glitched {
    pub at: usize,
    pub len: usize,
    pub fx: Vec<Chop>,
}

#[derive(Clone, Debug, Default)]
pub struct Score {
    pub steps: usize,
    pub drums: Vec<Hit>,
    pub bass: Vec<Note>,
    pub chords: Vec<Note>,
    pub lead: Vec<Note>,
    pub vocals: Vec<Line>,
    pub beats: Vec<BeatFx>,
    /// (step, letter from `fx::SOUNDS`)
    pub sounds: Vec<(usize, char)>,
}

/// An effect over the whole mix.
#[derive(Clone, Debug)]
pub struct BeatFx {
    pub at: usize,
    pub len: usize,
    pub fx: Chop,
    pub vocals: bool,
}

/// splitmix64
pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        (z >> 40) as f32 / (1u64 << 24) as f32
    }
    pub fn below(&mut self, n: usize) -> usize {
        ((self.next() * n as f32) as usize).min(n.saturating_sub(1))
    }
}

/// A sung syllable before it has a place or a pitch.
#[derive(Clone, Debug, PartialEq)]
pub struct Bare {
    pub text: String,
    pub phonemes: String,
    pub stress: bool,
    /// Which word of the line it belongs to.
    pub word: usize,
}

const WEAK: &[&str] = &[
    "a", "an", "the", "and", "or", "but", "of", "to", "in", "on", "at", "is", "it", "its", "it's", "my", "your", "his",
    "her", "our", "their", "with", "for", "from", "as", "i", "i'm", "i'll", "we", "you", "he", "she", "they", "was",
    "are", "be", "am", "that", "this", "by", "so", "if", "me", "us", "them", "has", "had", "have", "do", "can", "will",
];

fn can_start(a: &str, b: &str) -> bool {
    match b {
        "R" => ["P", "B", "T", "D", "K", "G", "F", "TH", "SH"].contains(&a),
        "L" => ["P", "B", "K", "G", "F", "S"].contains(&a),
        "W" => ["T", "D", "K", "S", "TH"].contains(&a),
        "P" | "T" | "K" | "M" | "N" => a == "S",
        _ => false,
    }
}

/// Split a lyric line into syllables using Zack's own pronunciation, so the
/// count always matches what will be heard, whatever the spelling.
pub fn syllables(zack: &Zack, line: &str) -> Vec<Bare> {
    let mut out: Vec<Bare> = Vec::new();
    // consonants with no vowel of their own, waiting for the next syllable
    let mut loose: Vec<String> = Vec::new();
    let clean: String = line.chars().map(|c| if "[]<>".contains(c) { ' ' } else { c }).collect();
    let pieces = clean.split_whitespace().enumerate().flat_map(|(i, w)| {
        w.split(['-', '\u{2014}']).filter(|p| !p.is_empty()).map(move |p| (i, p))
    });
    for (index, word) in pieces {
        let Ok(tokens) = zack.tokens(word) else { continue };
        let ph: Vec<(&str, bool, bool)> = tokens
            .iter()
            .filter_map(|t| match t {
                Token::Phon { id, stress } => Some((PHONEMES[*id].name, PHONEMES[*id].vowel, *stress)),
                _ => None,
            })
            .collect();
        let vowels: Vec<usize> = (0..ph.len()).filter(|i| ph[*i].1).collect();
        if vowels.is_empty() {
            let names = ph.iter().map(|p| p.0.to_string());
            match out.last_mut() {
                Some(last) => {
                    for n in names {
                        last.phonemes.push(' ');
                        last.phonemes.push_str(&n);
                    }
                }
                None => loose.extend(names),
            }
            continue;
        }
        // where each syllable begins
        let mut cuts = vec![0];
        for v in vowels.windows(2) {
            let (a, b) = (v[0] + 1, v[1]);
            cuts.push(match b - a {
                0 => b,
                1 if ph[a].0 == "NG" => b,
                1 => a,
                _ if can_start(ph[b - 2].0, ph[b - 1].0) => b - 2,
                _ => b - 1,
            });
        }
        cuts.push(ph.len());
        let letters: Vec<char> = word.chars().filter(|c| c.is_alphanumeric() || *c == '\'').collect();
        let bare: String = letters.iter().collect::<String>().to_lowercase();
        let n = vowels.len();
        for (i, c) in cuts.windows(2).enumerate() {
            let mut names: Vec<String> = loose.drain(..).collect();
            names.extend(ph[c[0]..c[1]].iter().map(|p| p.0.to_string()));
            let from = i * letters.len() / n;
            let to = (i + 1) * letters.len() / n;
            let mut text: String = letters[from..to].iter().collect();
            if i + 1 < n {
                text.push('-');
            }
            let stress = if n == 1 { !WEAK.contains(&bare.as_str()) } else { ph[vowels[i]].2 };
            out.push(Bare { text, phonemes: names.join(" "), stress, word: index });
        }
    }
    out
}

/// Choose a step for every syllable: stressed ones like strong beats, gaps
/// like to be even, and `groove` (shared by all lines of a section) makes
/// lines rhyme rhythmically.
fn place(stress: &[bool], width: usize, groove: &[f32; STEPS]) -> Vec<usize> {
    let n = stress.len();
    if n == 0 {
        return Vec::new();
    }
    let last = width - 2;
    if n > last {
        return (0..n).map(|i| i * width / n).collect(); // more syllables than steps: just cram them in
    }
    let target = (0.8 * width as f32 / n as f32).clamp(1.0, 4.0);
    let beat = |s: usize, st: bool| {
        let strength = match s % 16 {
            0 => 1.0,
            8 => 0.9,
            4 | 12 => 0.75,
            x if x % 2 == 0 => 0.4,
            _ => 0.0,
        };
        groove[s % STEPS] + if st { 1.6 * (1.0 - strength) } else { 0.5 * strength + if s % 2 == 1 { 0.5 } else { 0.0 } }
    };
    const BIG: f32 = 1e9;
    let mut cost = vec![vec![BIG; last + 1]; n];
    let mut from = vec![vec![0usize; last + 1]; n];
    for s in 0..=last.min(4) {
        cost[0][s] = beat(s, stress[0]) + 0.35 * s as f32;
    }
    for i in 1..n {
        for s in i..=last {
            for prev in s.saturating_sub(8)..s {
                let gap = (s - prev) as f32;
                let c = cost[i - 1][prev] + 0.55 * (gap - target).powi(2) + beat(s, stress[i]);
                if c < cost[i][s] {
                    cost[i][s] = c;
                    from[i][s] = prev;
                }
            }
        }
    }
    let mut s = (0..=last).min_by(|a, b| cost[n - 1][*a].total_cmp(&cost[n - 1][*b])).unwrap_or(0);
    let mut out = vec![0; n];
    for i in (0..n).rev() {
        out[i] = s;
        s = from[i][s];
    }
    out
}

/// Nearest scale degree to `d` that belongs to the triad on `chord`.
fn chord_tone(d: i32, chord: i32) -> i32 {
    for off in [0, -1, 1, -2, 2] {
        if [0, 2, 4].contains(&(d + off - chord).rem_euclid(7)) {
            return d + off;
        }
    }
    d
}

/// Which line slot each lyric line takes, and how many steps a slot has.
fn slots(lines: usize, steps: usize) -> (usize, Vec<usize>) {
    match lines {
        0 => (steps, Vec::new()),
        1 => (steps / 4, vec![0]),
        2 => (steps / 4, vec![0, 2]),
        3..=4 => (steps / 4, (0..lines).collect()),
        5..=8 => (steps / 8, (0..lines).collect()),
        _ => (steps / 16, (0..lines.min(16)).collect()),
    }
}

/// Lowest MIDI note at or above `floor` with the pitch class of the key.
pub fn root_above(song: &Song, floor: i32) -> i32 {
    floor + (song.root() - floor).rem_euclid(12)
}

pub fn vocal_root(song: &Song) -> i32 {
    let preset = if ["elf", "granny"].contains(&song.vocal.voice.as_str()) { 12 } else { 0 };
    root_above(song, 41) + preset + 12 * song.vocal.octave
}

fn digits(s: &str) -> Vec<Option<i32>> {
    s.chars().map(|c| c.to_digit(10).map(|d| d as i32)).collect()
}

fn on(s: &str, step: usize) -> bool {
    roll(s, step) > 0
}

/// Hits in a drum step: 0 for none, 1 for a plain one, up to 4 for a roll.
fn roll(s: &str, step: usize) -> usize {
    match s.as_bytes().get(step) {
        Some(b'x') => 1,
        Some(n @ b'2'..=b'4') => (n - b'0') as usize,
        _ => 0,
    }
}

/// A rolled chop pattern: a two-bar idea, repeated with its ending changed.
fn chop(out: &mut Vec<Line>, song: &Song, index: usize, bare: &[Bare], t0: usize, root: i32) {
    let section = &song.sections[index];
    let part = song.part_of(index);
    let mut rng = Rng(song.seed ^ (section.chop as u64).wrapping_mul(0x9E37_79B9));
    let grids: [&[usize]; 6] = [
        &[0, 3, 6, 8, 11, 14],
        &[0, 2, 3, 6, 8, 10, 11, 14],
        &[0, 1, 2, 4, 8, 9, 10, 12],
        &[0, 4, 6, 7, 10, 12, 14, 15],
        &[2, 3, 6, 10, 11, 14],
        &[0, 3, 4, 7, 8, 11, 12, 14],
    ];
    // a chop hangs on one or two syllables, not the whole lyric
    let first = rng.below(bare.len());
    let hook = [first, first, (first + 1) % bare.len(), rng.below(bare.len())];
    let mut idea: Vec<(usize, usize, i32)> = Vec::new(); // step, syllable, melody index
    for bar in 0..2 {
        for s in grids[rng.below(grids.len())] {
            idea.push((bar * STEPS + s, hook[rng.below(4)], rng.below(part.melody.len()) as i32));
        }
    }
    let fx = [Chop::Stutter, Chop::Roll, Chop::Reverse, Chop::Gate, Chop::Tape, Chop::Crush];
    let spots: Vec<(usize, Chop)> = (0..2 + rng.below(3)).map(|_| (rng.below(idea.len()), fx[rng.below(fx.len())])).collect();
    for half in 0..section.bars() / 2 {
        let at = t0 + half * 2 * STEPS;
        let turn = half % 2 == 1; // every other time, jump up at the end
        let mut syllables = Vec::new();
        for (i, (s, which, m)) in idea.iter().enumerate() {
            let next = idea.get(i + 1).map_or(2 * STEPS, |n| n.0);
            let chord = part.chords[(half * 2 + s / STEPS) % part.chords.len()];
            let d = chord_tone(part.melody[*m as usize], chord);
            let jump = if turn && *s >= 24 { 12 } else { 0 };
            let b = &bare[*which];
            syllables.push(Syllable {
                text: b.text.clone(),
                phonemes: b.phonemes.clone(),
                at: at + s,
                len: (next - s).clamp(1, 3),
                midi: root + song.degree(d) + jump,
                harmony: root + song.degree(d + 2) + jump,
                stress: s % 4 == 0,
            });
        }
        let glitches = spots.iter().map(|(i, c)| Glitched { at: syllables[*i].at, len: syllables[*i].len, fx: vec![*c] }).collect();
        out.push(Line { at, syllables, harmony: false, stutter: false, glitches });
    }
}

pub fn arrange(song: &Song, zack: &Zack) -> Score {
    let mut sc = Score { steps: song.bars() * STEPS, ..Score::default() };
    let mut verses = 0;
    for (index, (section, start)) in song.sections.iter().zip(song.starts()).enumerate() {
        let role = section.role;
        if role == Role::Verse {
            verses += 1;
        }
        let part = song.part_of(index);
        let bars = section.bars();
        let mut rng = Rng(song.seed ^ (role as u64 + 1).wrapping_mul(0x1234_5678_9ABC));
        let t0 = start * STEPS;
        let chord_at = |bar: usize| part.chords[bar % part.chords.len()];

        // ---- drums
        let before = sc.drums.len();
        let mut hit = |at: usize, drum: Drum, vel: f32| sc.drums.push(Hit { at: t0 + at, drum, vel, len: 0, off: 0.0 });
        if matches!(role, Role::Chorus | Role::Drop) || (role == Role::Verse && index > 0) {
            hit(0, Drum::Crash, if role == Role::Verse { 0.5 } else { 0.9 });
        }
        let ghosts: Vec<bool> = (0..STEPS).map(|_| rng.next() < 0.3).collect();
        for bar in 0..bars {
            let b = bar * STEPS;
            let fill = bar + 1 == bars && matches!(role, Role::Verse | Role::Chorus | Role::Drop | Role::Bridge);
            for s in 0..STEPS {
                let accent = [1.0, 0.55, 0.8, 0.55][s % 4];
                if role == Role::Build {
                    let every = [4, 2, 1, 1][(bar * 4 / bars).min(3)];
                    let grow = 0.35 + 0.6 * (b + s) as f32 / (bars * STEPS) as f32;
                    let stop = bar + 1 == bars && s >= 12;
                    if s % every == 0 && !stop {
                        hit(b + s, Drum::Snare, grow);
                    }
                    if s % 4 == 0 && bar + 1 < bars {
                        hit(b + s, Drum::Kick, 0.9);
                    }
                    continue;
                }
                if fill && s >= 12 {
                    let d = if song.seed & 1 == 0 { Drum::Snare } else { [Drum::Snare, Drum::Tom][s % 2] };
                    hit(b + s, d, 0.6 + 0.12 * (s - 12) as f32);
                    if s == 12 {
                        hit(b + s, Drum::Kick, 0.9);
                    }
                    continue;
                }
                let (k, sn, h) = match role {
                    Role::Intro => (bar >= bars / 2, false, true),
                    Role::Outro => (bar < bars / 2, bar < bars / 2, true),
                    _ => (true, true, true),
                };
                if k && on(&part.kick, s) {
                    hit(b + s, Drum::Kick, if s % 4 == 0 { 1.0 } else { 0.85 });
                }
                if sn && on(&part.snare, s) {
                    hit(b + s, Drum::Snare, if s % 8 == 4 { 1.0 } else { 0.7 });
                } else if sn && ["breaks", "jungle"].contains(&song.sounds.drums.as_str()) && ghosts[s] && s % 4 != 0 && role != Role::Bridge {
                    hit(b + s, Drum::Snare, 0.22);
                }
                if h && on(&part.hat, s) {
                    let open = matches!(role, Role::Chorus | Role::Drop) && s % 4 == 2 && s % 8 == 6;
                    hit(b + s, if open { Drum::OpenHat } else { Drum::Hat }, accent * if role == Role::Intro { 0.7 } else { 1.0 });
                }
            }
        }
        // the hits above are where rolls start; add the rest of each
        let mut extra = Vec::new();
        for h in &sc.drums[before..] {
            let p = match h.drum {
                Drum::Kick => &part.kick,
                Drum::Snare => &part.snare,
                Drum::Hat | Drum::OpenHat => &part.hat,
                _ => continue,
            };
            let n = if role == Role::Build { 1 } else { roll(p, h.at % STEPS) };
            for k in 1..n {
                extra.push(Hit { off: k as f32 / n as f32, vel: h.vel * (1.0 - 0.15 * k as f32), ..h.clone() });
            }
        }
        sc.drums.extend(extra);

        // ---- glitch track and sound effects
        let mut last: Option<(usize, char)> = None;
        for (b, c) in section.beats.chars().enumerate() {
            let at = t0 + b * 4;
            if let Some(fx) = crate::fx::beat_fx(c) {
                // a tape stop painted over several beats is one long one
                match sc.beats.last_mut() {
                    Some(f) if fx == Chop::Tape && last == Some((b.wrapping_sub(1), 't')) => f.len += 4,
                    _ => sc.beats.push(BeatFx { at, len: 4, fx, vocals: !section.spare_vocals }),
                }
            }
            last = Some((b, c));
        }
        sc.sounds.extend(section.sounds.chars().enumerate().filter(|(_, c)| *c != '.').map(|(b, c)| (t0 + b * 4, c)));

        if role == Role::Build {
            sc.drums.push(Hit { at: t0, drum: Drum::Riser, vel: 0.8, len: bars * STEPS, off: 0.0 });
        }

        // ---- bass
        let bass_root = root_above(song, 28);
        let bass = digits(&part.bass);
        for bar in 0..bars {
            let chord = chord_at(bar);
            let plays = match role {
                Role::Intro | Role::Build => false,
                Role::Outro => bar < bars / 2,
                _ => true,
            };
            if !plays {
                continue;
            }
            for s in 0..STEPS {
                let Some(d) = bass[s] else { continue };
                let gap = (1..=STEPS - s).find(|g| s + g == STEPS || bass[s + g].is_some()).unwrap_or(1);
                let max = if role == Role::Bridge || song.sounds.bass == "sub" { STEPS } else { 4 };
                let mut midi = bass_root + song.degree(chord + d - 1);
                while midi > bass_root + 19 {
                    midi -= 12;
                }
                sc.bass.push(Note { at: t0 + bar * STEPS + s, len: gap.min(max), midi, vel: if s % 4 == 0 { 1.0 } else { 0.85 } });
            }
        }

        // ---- chords
        let hold: Vec<(usize, usize)> = vec![(0, STEPS)];
        let rhythm: Vec<(usize, usize)> = match (song.sounds.chords.as_str(), role) {
            (_, Role::Intro | Role::Bridge | Role::Outro) => hold,
            ("pad", _) => hold,
            ("supersaw", Role::Verse) => hold,
            ("supersaw", Role::Build) => (0..8).map(|i| (i * 2, 1)).collect(),
            ("supersaw", _) => {
                [vec![(0, 3), (3, 3), (6, 4), (10, 3), (13, 3)], vec![(0, 6), (6, 6), (12, 4)], vec![(0, 3), (3, 3), (6, 2), (8, 3), (11, 3), (14, 2)]]
                    [(song.seed % 3) as usize]
                    .clone()
            }
            ("organ", _) => vec![(2, 2), (6, 2), (10, 2), (14, 2)],
            _ => vec![(0, 2), (3, 2), (6, 2), (10, 2), (13, 1)],
        };
        let level = match role {
            Role::Verse => 0.6,
            Role::Intro | Role::Outro => 0.75,
            Role::Bridge => 0.8,
            _ => 1.0,
        };
        for bar in 0..bars {
            let chord = chord_at(bar);
            let b = t0 + bar * STEPS;
            let mut tones: Vec<i32> = (0..3)
                .map(|i| 57 + (song.root() + song.degree(chord + 2 * i) - 57).rem_euclid(12))
                .collect();
            tones.sort_unstable();
            if song.sounds.chords == "arp" {
                let ladder = [tones[0], tones[1], tones[2], tones[0] + 12, tones[1] + 12, tones[0] + 12, tones[2], tones[1]];
                for s in 0..STEPS {
                    sc.chords.push(Note { at: b + s, len: 1, midi: ladder[s % 8], vel: level * [1.0, 0.7, 0.85, 0.7][s % 4] });
                }
            } else {
                for (s, len) in &rhythm {
                    for m in &tones {
                        sc.chords.push(Note { at: b + s, len: *len, midi: *m, vel: level });
                    }
                }
            }
        }

        // ---- lead
        let lead_root = root_above(song, 60);
        let lead = digits(&part.lead);
        for bar in 0..bars {
            let (plays, vel) = match role {
                Role::Intro => (true, 0.6),
                Role::Verse => (verses > 1 && bar % 2 == 1 || bar % 4 == 3, 0.45),
                Role::Build => (bar >= bars / 2, 0.5),
                Role::Chorus => (true, 0.6),
                Role::Drop => (true, 1.0),
                Role::Bridge => (true, 0.6),
                Role::Outro => (true, 0.6 - 0.4 * bar as f32 / bars as f32),
            };
            if !plays {
                continue;
            }
            let up = if role == Role::Drop && bar >= 4 { 7 } else { 0 };
            for s in 0..STEPS {
                let Some(d) = lead[s] else { continue };
                let d = if s % 4 == 0 { chord_tone(d, chord_at(bar)) } else { d };
                let gap = (1..=STEPS - s).find(|g| s + g == STEPS || lead[s + g].is_some()).unwrap_or(1);
                sc.lead.push(Note { at: t0 + bar * STEPS + s, len: gap.min(4), midi: lead_root + song.degree(d + up), vel });
            }
        }

        // ---- vocals
        let vroot = vocal_root(song);
        let mut groove = [0.0; STEPS];
        for g in &mut groove {
            *g = 0.7 * rng.next();
        }
        let sung: Vec<(usize, &String)> = section.lyrics.iter().enumerate().filter(|(_, l)| !l.trim().is_empty()).collect();
        if section.is_chopped() {
            // sampler style, on this section's words or the title
            let source = if sung.is_empty() { song.title.clone() } else { sung.iter().map(|l| l.1.as_str()).collect::<Vec<_>>().join(" ") };
            let bare = syllables(zack, &source);
            if section.chop > 0 && !bare.is_empty() {
                chop(&mut sc.vocals, song, index, &bare, t0, vroot);
            } else if !bare.is_empty() {
                let pattern = [[0, 2, 4, 7, 10, 12, 14], [0, 3, 6, 8, 11, 14, 15], [0, 1, 2, 4, 8, 11, 14]][rng.below(3)];
                for half in 0..bars / 2 {
                    let at = t0 + half * 2 * STEPS;
                    let mut syl = Vec::new();
                    for bar in 0..2 {
                        for (i, s) in pattern.iter().enumerate() {
                            // stutter the first syllable, then let the phrase out in the second bar
                            let which = if bar == 0 { i / 4 } else { i };
                            let b = &bare[which % bare.len()];
                            let next = pattern.get(i + 1).copied().unwrap_or(STEPS);
                            let d = chord_tone(part.melody[(bar * 4 + i / 2) % part.melody.len()], chord_at(half * 2 + bar));
                            syl.push(Syllable {
                                text: b.text.clone(),
                                phonemes: b.phonemes.clone(),
                                at: at + bar * STEPS + s,
                                len: (next - s).min(2),
                                midi: vroot + song.degree(d),
                                harmony: vroot + song.degree(d + 2),
                                stress: i == 0,
                            });
                        }
                    }
                    sc.vocals.push(Line { at, syllables: syl, harmony: false, stutter: false, glitches: Vec::new() });
                }
            }
            continue;
        }
        let (width, taken) = slots(sung.len(), bars * STEPS);
        let count = taken.len();
        for (n, ((row, text), slot)) in sung.into_iter().zip(taken).enumerate() {
            let bare = syllables(zack, text);
            if bare.is_empty() {
                continue;
            }
            let at = t0 + slot * width;
            let stress: Vec<bool> = bare.iter().map(|b| b.stress).collect();
            let spots = place(&stress, width, &groove);
            let end = spots.last().copied().unwrap_or(0) + 1;
            let closing = n % 4 == 3 || n + 1 == count;
            let mut syl: Vec<Syllable> = Vec::new();
            for (i, b) in bare.iter().enumerate() {
                let s = spots[i];
                let chord = chord_at((slot * width + s) / STEPS);
                let mel = if n % 2 == 1 && !part.melody2.is_empty() { &part.melody2 } else { &part.melody };
                let final_one = i + 1 == bare.len();
                let mut d = if song.vocal.delivery == "chant" {
                    if final_one { mel[mel.len() - 1].clamp(mel[0] - 2, mel[0] + 2) } else { mel[0] }
                } else {
                    mel[(s * mel.len() / end).min(mel.len() - 1)]
                };
                if final_one || (b.stress && s % 4 == 0) {
                    d = chord_tone(d, chord);
                }
                if final_one && closing && [1, 4, 6].contains(&chord) && song.vocal.delivery != "chant" {
                    d = if (d - 1).abs() <= 4 { 1 } else { 8 };
                }
                let next = spots.get(i + 1).copied().unwrap_or(width);
                let len = (next - s).min(if final_one { 8 } else { 6 }).max(1);
                let fx = section.fx(row, b.word);
                let jump = 12 * (fx.contains(&Chop::Up) as i32 - fx.contains(&Chop::Down) as i32);
                syl.push(Syllable {
                    text: b.text.clone(),
                    phonemes: b.phonemes.clone(),
                    at: at + s,
                    len,
                    midi: vroot + song.degree(d) + jump,
                    harmony: vroot + song.degree(d + 2) + jump,
                    stress: b.stress,
                });
            }
            let mut glitches: Vec<Glitched> = Vec::new();
            for g in section.glitches.iter().filter(|g| g.line == row) {
                let mine = || syl.iter().zip(&bare).filter(|(_, b)| b.word == g.word).map(|(s, _)| s);
                if let (Some(a), Some(z)) = (mine().next(), mine().last()) {
                    glitches.push(Glitched { at: a.at, len: z.at + z.len - a.at, fx: g.fx.clone() });
                }
            }
            let last_word = bare.last().map(|b| section.fx(row, b.word).is_empty());
            sc.vocals.push(Line {
                glitches,
                at,
                syllables: syl,
                harmony: song.vocal.harmony && role == Role::Chorus,
                stutter: song.vocal.stutter && n + 1 == count && last_word == Some(true),
            });
        }
    }
    sc
}
