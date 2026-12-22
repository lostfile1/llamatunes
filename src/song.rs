//! The song: everything the model writes and the window edits. It is plain
//! JSON on disk, and `sanitize` makes any version of it safe to render.

use serde::{Deserialize, Serialize};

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

pub const KITS: &[&str] = &["punchy", "808", "breaks", "gabber", "chip"];
pub const BASSES: &[&str] = &["saw", "square", "sub", "acid", "reese"];
pub const CHORDS: &[&str] = &["pad", "stab", "supersaw", "organ", "arp"];
pub const LEADS: &[&str] = &["square", "saw", "bell", "chip", "scream"];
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
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Section {
    pub role: Role,
    #[serde(default)]
    pub lyrics: Vec<String>,
}

impl Section {
    pub fn bars(&self) -> usize {
        self.role.bars()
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
            p.chords.truncate(4);
            for c in &mut p.chords {
                *c = (*c).clamp(1, 7);
            }
            if p.chords.is_empty() {
                p.chords.push(1);
            }
            for i in 0..4 - p.chords.len().min(4) {
                p.chords.push(p.chords[i]);
            }
            p.melody.truncate(16);
            for m in &mut p.melody {
                *m = (*m).clamp(-3, 12);
            }
            if p.melody.is_empty() {
                p.melody = Part::default().melody;
            }
            for d in [&mut p.kick, &mut p.snare, &mut p.hat] {
                *d = steps(&d.replace('X', "x"), |c| c == 'x');
            }
            for t in [&mut p.bass, &mut p.lead] {
                *t = steps(t, |c| ('1'..='9').contains(&c));
            }
        }
        for v in &mut self.mix.volume {
            *v = if v.is_finite() { v.clamp(0.0, 1.5) } else { 1.0 };
        }
        self.sections.truncate(40);
        for s in &mut self.sections {
            s.lyrics.truncate(16);
            for l in &mut s.lyrics {
                *l = one_line(l).chars().take(160).collect();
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
