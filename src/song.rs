//! The song: everything the model writes and the window edits. It is plain
//! JSON on disk, and `sanitize` makes any version of it safe to render.

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const STEPS: usize = 16;

pub const KEYS: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];

pub const SCALES: &[(&str, [i32; 7])] = &[
    ("minor", [0, 2, 3, 5, 7, 8, 10]),
    ("major", [0, 2, 4, 5, 7, 9, 11]),
    ("dorian", [0, 2, 3, 5, 7, 9, 10]),
    ("phrygian", [0, 1, 3, 5, 7, 8, 10]),
    ("mixolydian", [0, 2, 4, 5, 7, 9, 10]),
    ("harmonic minor", [0, 2, 3, 5, 7, 8, 11]),
];

pub const KITS: &[&str] = &[
    "punchy", "808", "909", "trap", "electro", "garage", "breaks", "jungle", "acoustic", "lofi", "gabber", "industrial",
    "chip",
];
pub const BASSES: &[&str] = &["saw", "square", "sub", "acid", "reese", "wobble", "fuzz"];
pub const CHORDS: &[&str] = &["pad", "stab", "supersaw", "organ", "arp", "crystal"];
pub const LEADS: &[&str] = &["square", "saw", "bell", "chip", "scream", "hyper"];
pub const VOICES: &[&str] = &["zack", "robot", "elf", "giant", "granny", "alien"];
pub const DELIVERIES: &[&str] = &["melodic", "chant"];

/// Song shapes the model picks from, by length.
pub const FORMS: [(&str, &[&str]); 3] = [
    (
        "short",
        &[
            "intro verse chorus drop outro",
            "verse chorus verse chorus",
            "intro verse build chorus outro",
        ],
    ),
    (
        "medium",
        &[
            "intro verse chorus verse chorus drop outro",
            "intro verse build chorus drop verse chorus outro",
            "chorus verse chorus bridge build drop chorus outro",
        ],
    ),
    (
        "long",
        &[
            "intro verse chorus verse chorus bridge build drop chorus outro",
            "intro verse build chorus drop verse build chorus drop bridge chorus outro",
            "intro verse verse chorus drop verse chorus bridge build chorus drop outro",
        ],
    ),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Intro,
    Verse,
    Build,
    Chorus,
    Drop,
    Bridge,
    Outro,
}

impl Role {
    pub const ALL: [Role; 7] =
        [Role::Intro, Role::Verse, Role::Build, Role::Chorus, Role::Drop, Role::Bridge, Role::Outro];

    pub fn name(self) -> &'static str {
        match self {
            Role::Intro => "intro",
            Role::Verse => "verse",
            Role::Build => "build",
            Role::Chorus => "chorus",
            Role::Drop => "drop",
            Role::Bridge => "bridge",
            Role::Outro => "outro",
        }
    }

    pub fn parse(s: &str) -> Option<Role> {
        Role::ALL.into_iter().find(|r| r.name() == s.trim().to_ascii_lowercase())
    }

    pub fn bars(self) -> usize {
        match self {
            Role::Intro | Role::Build | Role::Outro => 4,
            _ => 8,
        }
    }

    /// Which of the three written parts this section plays: 0 verse, 1 chorus, 2 bridge.
    pub fn part(self) -> usize {
        match self {
            Role::Intro | Role::Verse | Role::Build => 0,
            Role::Chorus | Role::Drop | Role::Outro => 1,
            Role::Bridge => 2,
        }
    }

    pub fn sings(self) -> bool {
        matches!(self, Role::Verse | Role::Chorus | Role::Bridge)
    }
}

pub const PART_NAMES: [&str; 3] = ["verse", "chorus", "bridge"];

/// One loop's worth of music. The step strings are 16 sixteenth-notes long:
/// `x`/`.` for drums, scale degrees `1`-`9` and `.` for bass and lead.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Part {
    /// Scale degrees 1-7, one chord per bar.
    pub chords: Vec<i32>,
    pub kick: String,
    pub snare: String,
    pub hat: String,
    /// Degrees counted from the chord root.
    pub bass: String,
    /// Degrees counted from the key.
    pub lead: String,
    /// The shape of the sung line, as scale degrees.
    pub melody: Vec<i32>,
    /// A second shape for every other line. Empty means they all use `melody`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub melody2: Vec<i32>,
}

impl Default for Part {
    fn default() -> Self {
        Part {
            chords: vec![1, 6, 3, 7],
            kick: "x...x...x...x...".into(),
            snare: "....x.......x...".into(),
            hat: "..x...x...x...x.".into(),
            bass: "1..1..1.1..1..8.".into(),
            lead: "5..3..1...3..5..".into(),
            melody: vec![1, 3, 5, 5, 6, 5, 3, 1],
            melody2: Vec::new(),
        }
    }
}

impl Part {
    /// A field by name, as the model writes it.
    pub fn field(&self, name: &str) -> Value {
        match name {
            "chords" => Value::from(self.chords.clone()),
            "melody" => Value::from(self.melody.clone()),
            "melody2" => Value::from(self.melody2.clone()),
            "kick" => Value::from(self.kick.as_str()),
            "snare" => Value::from(self.snare.as_str()),
            "hat" => Value::from(self.hat.as_str()),
            "bass" => Value::from(self.bass.as_str()),
            "lead" => Value::from(self.lead.as_str()),
            _ => Value::Null,
        }
    }

    /// Set a field by name. Values of the wrong type are ignored.
    pub fn set_field(&mut self, name: &str, v: &Value) {
        let numbers = |into: &mut Vec<i32>| {
            if let Some(a) = v.as_array() {
                *into = a.iter().filter_map(Value::as_i64).map(|n| n.clamp(-99, 99) as i32).collect();
            }
        };
        let text = |into: &mut String| {
            if let Some(s) = v.as_str() {
                *into = s.to_string();
            }
        };
        match name {
            "chords" => numbers(&mut self.chords),
            "melody" => numbers(&mut self.melody),
            "melody2" => numbers(&mut self.melody2),
            "kick" => text(&mut self.kick),
            "snare" => text(&mut self.snare),
            "hat" => text(&mut self.hat),
            "bass" => text(&mut self.bass),
            "lead" => text(&mut self.lead),
            _ => {}
        }
    }

    pub fn sanitize(&mut self) {
        self.chords.truncate(4);
        for c in &mut self.chords {
            *c = (*c).clamp(1, 7);
        }
        if self.chords.is_empty() {
            self.chords.push(1);
        }
        for i in 0..4 - self.chords.len() {
            self.chords.push(self.chords[i]);
        }
        self.melody.truncate(16);
        self.melody2.truncate(16);
        for m in self.melody.iter_mut().chain(&mut self.melody2) {
            *m = (*m).clamp(-3, 12);
        }
        if self.melody.is_empty() {
            self.melody = Part::default().melody;
        }
        for d in [&mut self.kick, &mut self.snare, &mut self.hat] {
            *d = steps(&d.replace('X', "x"), |c| "x234".contains(c));
        }
        for t in [&mut self.bass, &mut self.lead] {
            *t = steps(t, |c| ('1'..='9').contains(&c));
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Section {
    pub role: Role,
    #[serde(default)]
    pub lyrics: Vec<String>,
    /// This section's own pattern. Without one it plays the shared one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub own: Option<Part>,
    /// Effects on single words.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub glitches: Vec<Glitch>,
    /// Chop the words up like a sampler instead of singing them.
    #[serde(default)]
    pub chopped: bool,
    /// Which chop pattern; 0 is the plain one, anything else is a dice roll.
    #[serde(default)]
    pub chop: u32,
    /// Length in bars, if not the usual one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length: Option<usize>,
    /// The glitch track: one letter per beat, from `fx::BEATS`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub beats: String,
    /// Keep the glitch track off the vocals.
    #[serde(default)]
    pub spare_vocals: bool,
    /// Sound effects: one letter per beat, from `fx::SOUNDS`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub sounds: String,
}

pub const LENGTHS: [usize; 4] = [2, 4, 8, 16];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Chop {
    Stutter,
    Roll,
    Reverse,
    Gate,
    Up,
    Down,
    Tape,
    Crush,
    Freeze,
    Scratch,
    Ring,
    Echo,
    /// Only on the glitch track.
    Mute,
}

impl Chop {
    /// (effect, name, what it does)
    pub const ALL: [(Chop, &'static str, &'static str); 12] = [
        (Chop::Stutter, "Stutter", "Repeat the start of the word"),
        (Chop::Roll, "Roll", "Repeat it faster and faster"),
        (Chop::Reverse, "Reverse", "Play it backwards"),
        (Chop::Gate, "Gate", "Cut it into slices"),
        (Chop::Up, "Octave up", "Jump up an octave"),
        (Chop::Down, "Octave down", "Drop an octave"),
        (Chop::Tape, "Tape stop", "Slow to a halt"),
        (Chop::Crush, "Crush", "Wreck it"),
        (Chop::Freeze, "Freeze", "Hold one instant as a buzz"),
        (Chop::Scratch, "Scratch", "Rub it back and forth"),
        (Chop::Ring, "Ring", "Turn it metallic"),
        (Chop::Echo, "Echo", "Throw it into the distance"),
    ];

    pub fn name(self) -> &'static str {
        Chop::ALL.iter().find(|c| c.0 == self).map_or("", |c| c.1)
    }
}

/// Effects on one word, found by its place in the lyrics.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Glitch {
    pub line: usize,
    pub word: usize,
    pub fx: Vec<Chop>,
}

impl Section {
    pub fn new(role: Role) -> Section {
        Section { role, lyrics: Vec::new(), own: None, glitches: Vec::new(), chopped: false, chop: 0, length: None, beats: String::new(), spare_vocals: false, sounds: String::new() }
    }

    pub fn bars(&self) -> usize {
        self.length.unwrap_or(self.role.bars())
    }

    pub fn has_words(&self) -> bool {
        self.lyrics.iter().any(|l| !l.trim().is_empty())
    }

    /// A drop with no words of its own chops up the title.
    pub fn is_chopped(&self) -> bool {
        self.chopped || (self.role == Role::Drop && !self.has_words())
    }

    pub fn fx(&self, line: usize, word: usize) -> &[Chop] {
        self.glitches.iter().find(|g| g.line == line && g.word == word).map_or(&[], |g| &g.fx)
    }

    pub fn set_fx(&mut self, line: usize, word: usize, fx: Vec<Chop>) {
        self.glitches.retain(|g| g.line != line || g.word != word);
        if !fx.is_empty() {
            self.glitches.push(Glitch { line, word, fx });
        }
    }

    /// Change the words, and keep each effect on the word it was on.
    fn reword(&mut self, lines: Vec<String>) {
        let words = |l: &str| l.split_whitespace().map(str::to_lowercase).collect::<Vec<_>>();
        let old = std::mem::replace(&mut self.lyrics, lines);
        for g in std::mem::take(&mut self.glitches) {
            let Some(before) = old.get(g.line) else { continue };
            // the line may have moved
            let line = match self.lyrics.iter().position(|l| l == before) {
                Some(_) if self.lyrics.get(g.line) == Some(before) => g.line,
                Some(n) => n,
                None => g.line,
            };
            let Some(after) = self.lyrics.get(line) else { continue };
            let (a, b) = (words(before), words(after));
            let word = if a.len() == b.len() {
                Some(g.word) // same count: a word was fixed or swapped in place
            } else {
                a.get(g.word).and_then(|w| (0..b.len()).filter(|i| b[*i] == *w).min_by_key(|i| i.abs_diff(g.word)))
            };
            if let Some(word) = word.filter(|w| *w < b.len()) {
                self.set_fx(line, word, g.fx);
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sounds {
    pub drums: String,
    pub bass: String,
    pub chords: String,
    pub lead: String,
    /// 0 clean to 10 wrecked.
    pub grit: i32,
}

impl Default for Sounds {
    fn default() -> Self {
        Sounds { drums: "punchy".into(), bass: "saw".into(), chords: "supersaw".into(), lead: "square".into(), grit: 3 }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Vocal {
    /// A Zack voice preset.
    pub voice: String,
    pub delivery: String,
    /// Zack's bit depth.
    pub bits: u8,
    /// Whole octaves up or down.
    pub octave: i32,
    /// Stack harmony voices in the chorus.
    pub harmony: bool,
    /// Zack's stutter effect on the last bar of each vocal section.
    pub stutter: bool,
}

impl Default for Vocal {
    fn default() -> Self {
        Vocal { voice: "zack".into(), delivery: "melodic".into(), bits: 6, octave: 0, harmony: true, stutter: true }
    }
}

pub const LANES: [&str; 5] = ["Vocals", "Drums", "Bass", "Chords", "Lead"];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mix {
    pub volume: [f32; 5],
    pub mute: [bool; 5],
    pub solo: [bool; 5],
}

impl Default for Mix {
    fn default() -> Self {
        Mix { volume: [1.0; 5], mute: [false; 5], solo: [false; 5] }
    }
}

impl Mix {
    pub fn gain(&self, lane: usize) -> f32 {
        let soloing = self.solo.iter().any(|s| *s);
        if self.mute[lane] || (soloing && !self.solo[lane]) {
            0.0
        } else {
            self.volume[lane]
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Song {
    pub title: String,
    pub prompt: String,
    pub bpm: i32,
    pub key: String,
    pub scale: String,
    pub sounds: Sounds,
    pub vocal: Vocal,
    /// verse, chorus, bridge
    pub parts: Vec<Part>,
    pub sections: Vec<Section>,
    pub mix: Mix,
    /// Lanes the AI must leave alone, in `LANES` order.
    pub locks: [bool; 5],
    /// Fixes every choice the arranger makes, so a song always sounds the same.
    pub seed: u64,
}

impl Default for Song {
    fn default() -> Self {
        Song {
            title: "Untitled".into(),
            prompt: String::new(),
            bpm: 140,
            key: "A".into(),
            scale: "minor".into(),
            sounds: Sounds::default(),
            vocal: Vocal::default(),
            parts: vec![Part::default(); 3],
            sections: Vec::new(),
            mix: Mix::default(),
            locks: [false; 5],
            seed: 1,
        }
    }
}

fn pick(value: &mut String, allowed: impl IntoIterator<Item = &'static str>, fallback: &str) {
    let v = value.trim().to_ascii_lowercase();
    *value = allowed.into_iter().find(|a| a.to_ascii_lowercase() == v).unwrap_or(fallback).to_string();
}

fn steps(s: &str, ok: impl Fn(char) -> bool) -> String {
    let mut v: Vec<char> = s.chars().map(|c| if ok(c) { c } else { '.' }).take(STEPS).collect();
    v.resize(STEPS, '.');
    v.into_iter().collect()
}

/// A beat track cut or padded to `n` beats. An empty one is stored as nothing.
pub fn fit(track: &str, n: usize, known: &str) -> String {
    let mut v: Vec<char> = track.chars().take(n).map(|c| if known.contains(c) { c } else { '.' }).collect();
    if v.iter().all(|c| *c == '.') {
        return String::new();
    }
    v.resize(n, '.');
    v.into_iter().collect()
}

fn hits(s: &str) -> usize {
    s.chars().filter(|c| *c != '.').count()
}

impl Song {
    /// Force every field into range. Whatever a model or a hand-edited file
    /// contains, what comes out can be played.
    pub fn sanitize(&mut self) {
        let one_line = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
        self.title = one_line(&self.title).chars().take(60).collect();
        if self.title.is_empty() {
            self.title = "Untitled".into();
        }
        self.bpm = self.bpm.clamp(60, 220);
        pick(&mut self.key, KEYS, "A");
        pick(&mut self.scale, SCALES.iter().map(|s| s.0), "minor");
        pick(&mut self.sounds.drums, KITS.iter().copied(), "punchy");
        pick(&mut self.sounds.bass, BASSES.iter().copied(), "saw");
        pick(&mut self.sounds.chords, CHORDS.iter().copied(), "supersaw");
        pick(&mut self.sounds.lead, LEADS.iter().copied(), "square");
        self.sounds.grit = self.sounds.grit.clamp(0, 10);
        pick(&mut self.vocal.voice, VOICES.iter().copied(), "zack");
        pick(&mut self.vocal.delivery, DELIVERIES.iter().copied(), "melodic");
        self.vocal.bits = self.vocal.bits.clamp(1, 16);
        self.vocal.octave = self.vocal.octave.clamp(-2, 2);
        self.parts.resize(3, Part::default());
        for p in &mut self.parts {
            p.sanitize();
        }
        for v in &mut self.mix.volume {
            *v = if v.is_finite() { v.clamp(0.0, 1.5) } else { 1.0 };
        }
        self.sections.truncate(40);
        for s in &mut self.sections {
            if let Some(p) = &mut s.own {
                p.sanitize();
            }
            s.lyrics.truncate(16);
            for l in &mut s.lyrics {
                *l = one_line(l).chars().take(160).collect();
            }
            let counts: Vec<usize> = s.lyrics.iter().map(|l| l.split_whitespace().count()).collect();
            s.glitches.retain(|g| counts.get(g.line).is_some_and(|n| g.word < *n) && !g.fx.is_empty());
            for g in &mut s.glitches {
                g.fx.truncate(12);
                g.fx.retain(|c| *c != Chop::Mute);
            }
            s.length = s.length.filter(|n| LENGTHS.contains(n) && *n != s.role.bars());
            let n = s.bars() * 4;
            for (track, known) in [
                (&mut s.beats, crate::fx::BEATS.iter().map(|b| b.0).collect::<String>()),
                (&mut s.sounds, crate::fx::SOUNDS.iter().map(|b| b.0).collect::<String>()),
            ] {
                *track = fit(track, n, &known);
            }
        }
    }

    /// Models sometimes write a silent bar or a wall of notes. Swap those for
    /// something playable. Only used on fresh model output, never on edits.
    pub fn fill_gaps(&mut self) {
        let d = Part::default();
        for p in &mut self.parts {
            for (s, fallback, max) in [
                (&mut p.kick, &d.kick, 10),
                (&mut p.snare, &d.snare, 8),
                (&mut p.bass, &d.bass, 16),
                (&mut p.lead, &d.lead, 13),
            ] {
                if hits(s) == 0 || hits(s) > max {
                    *s = fallback.clone();
                }
            }
            if hits(&p.hat) == 0 {
                p.hat = d.hat.clone();
            }
        }
    }

    /// The pattern a section plays: its own, or the one it shares.
    pub fn part_of(&self, section: usize) -> &Part {
        let s = &self.sections[section];
        s.own.as_ref().unwrap_or(&self.parts[s.role.part()])
    }

    /// Choruses share their word effects too.
    pub fn with_same_words(&mut self, index: usize, f: impl Fn(&mut Section)) {
        let Some(role) = self.sections.get(index).map(|s| s.role) else { return };
        for (i, s) in self.sections.iter_mut().enumerate() {
            if i == index || (role == Role::Chorus && s.role == Role::Chorus) {
                f(s);
            }
        }
    }

    /// Throw effects at about a quarter of the words, mostly line endings.
    pub fn sprinkle(&mut self, index: usize, seed: u64) {
        let Some(s) = self.sections.get(index) else { return };
        let mut rng = crate::arrange::Rng(seed);
        let mut out = Vec::new();
        for (line, l) in s.lyrics.iter().enumerate() {
            let n = l.split_whitespace().count();
            for word in 0..n {
                let odds = if word + 1 == n { 0.6 } else { 0.18 };
                if rng.next() < odds {
                    let mut fx = vec![Chop::ALL[rng.below(Chop::ALL.len())].0];
                    let second = Chop::ALL[rng.below(Chop::ALL.len())].0;
                    // up and down cancel out
                    let clash = [Chop::Up, Chop::Down];
                    if rng.next() < 0.25 && second != fx[0] && !(clash.contains(&fx[0]) && clash.contains(&second)) {
                        fx.push(second);
                    }
                    out.push(Glitch { line, word, fx });
                }
            }
        }
        if out.is_empty() {
            if let Some((line, l)) = s.lyrics.iter().enumerate().find(|(_, l)| !l.trim().is_empty()) {
                out.push(Glitch { line, word: l.split_whitespace().count() - 1, fx: vec![Chop::Stutter] });
            }
        }
        self.with_same_words(index, |s| s.glitches = out.clone());
    }

    /// Choruses share their words, so set them all.
    pub fn set_lyrics(&mut self, index: usize, lines: Vec<String>) {
        let Some(role) = self.sections.get(index).map(|s| s.role) else { return };
        for (i, s) in self.sections.iter_mut().enumerate() {
            if i == index || (role == Role::Chorus && s.role == Role::Chorus) {
                s.reword(lines.clone());
            }
        }
    }

    pub fn scale_steps(&self) -> [i32; 7] {
        SCALES.iter().find(|s| s.0 == self.scale).map(|s| s.1).unwrap_or(SCALES[0].1)
    }

    pub fn root(&self) -> i32 {
        KEYS.iter().position(|k| *k == self.key).unwrap_or(9) as i32
    }

    /// Scale degree (1 = root, 8 = an octave up, 0 and below go down) to semitones above the root.
    pub fn degree(&self, d: i32) -> i32 {
        let i = d - 1;
        self.scale_steps()[i.rem_euclid(7) as usize] + 12 * i.div_euclid(7)
    }

    pub fn bars(&self) -> usize {
        self.sections.iter().map(Section::bars).sum()
    }

    pub fn seconds(&self) -> f32 {
        self.bars() as f32 * 240.0 / self.bpm.max(1) as f32
    }

    /// (first bar, section) for each section.
    pub fn starts(&self) -> Vec<usize> {
        let mut at = 0;
        self.sections
            .iter()
            .map(|s| {
                let b = at;
                at += s.bars();
                b
            })
            .collect()
    }

    pub fn load(text: &str) -> Result<Song, String> {
        let mut s: Song = serde_json::from_str(text).map_err(|e| format!("not a LlamaTunes song: {e}"))?;
        s.sanitize();
        Ok(s)
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("songs are always valid JSON")
    }

    /// The song you get before any model is connected.
    pub fn demo() -> Song {
        Song::load(include_str!("../assets/demo.json")).expect("built-in demo")
    }
}
