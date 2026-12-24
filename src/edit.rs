//! Typed edits: "busier drums in the second verse". Plain code decides what a
//! request is allowed to touch; the model only fills in those blanks. That
//! keeps small models from rewriting things nobody asked about. Requests that
//! need no judgement ("120 bpm", "acid bass", "louder drums") skip the model.

use crate::song::*;
use serde_json::Value;

/// Pattern fields and the lane each belongs to.
pub const FIELDS: [(&str, usize); 8] =
    [("chords", 3), ("melody", 0), ("melody2", 0), ("kick", 1), ("snare", 1), ("hat", 1), ("bass", 2), ("lead", 4)];

/// The sound setting of each lane, by its name in the model's form.
pub const SOUNDS: [(&str, &[&str]); 5] =
    [("voice", VOICES), ("drums", KITS), ("bass", BASSES), ("chords", CHORDS), ("lead", LEADS)];

/// A pattern the edit applies to.
#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    /// One of the three shared patterns.
    Shared(usize),
    /// Just these sections, which split off from the shared pattern.
    Sections(Vec<usize>),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    /// (name the model sees, place)
    pub places: Vec<(String, Place)>,
    /// Pattern fields the model may write.
    pub fields: Vec<&'static str>,
    /// Song-wide settings the model may write: bpm, key, scale, grit.
    pub settings: Vec<&'static str>,
    /// Lanes whose sound the model may choose.
    pub sounds: Vec<usize>,
    /// Rewrite the lyrics of the places too.
    pub words: bool,
    /// Settings that are already decided, as (name, value).
    pub direct: Vec<(String, Value)>,
    /// Word effects to add: (section, line, word, effect).
    pub effects: Vec<(usize, usize, usize, Chop)>,
    /// Sections to scatter effects over.
    pub sprinkle: Vec<usize>,
    /// Sections whose glitch track gets rolled.
    pub scatter: Vec<usize>,
    /// Glitch the whole song.
    pub glitchify: bool,
    /// Sections to chop up like a sampler.
    pub chop: Vec<usize>,
    /// (lane, factor)
    pub volume: Vec<(usize, f32)>,
}

/// A field's name for people.
pub fn field_name(f: &str) -> String {
    if f == "melody2" { "second tune".into() } else { f.into() }
}

pub fn list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [a] => a.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

fn plural(role: Role) -> String {
    match role {
        Role::Chorus => "choruses".into(),
        r => format!("{}s", r.name()),
    }
}

/// "the second verse", or "the bridge" when there is only one.
fn section_label(song: &Song, i: usize) -> String {
    let role = song.sections[i].role;
    let same: Vec<usize> = (0..song.sections.len()).filter(|k| song.sections[*k].role == role).collect();
    if same.len() == 1 {
        return format!("the {}", role.name());
    }
    let n = same.iter().position(|k| *k == i).unwrap_or(0);
    match ["first", "second", "third", "fourth", "fifth"].get(n) {
        Some(word) => format!("the {word} {}", role.name()),
        None => format!("{} {}", role.name(), n + 1),
    }
}

/// Which sections a place reaches, in words.
pub fn place_label(song: &Song, place: &Place) -> String {
    match place {
        Place::Sections(v) => list(&v.iter().map(|i| section_label(song, *i)).collect::<Vec<_>>()),
        Place::Shared(k) => {
            let main = [Role::Verse, Role::Chorus, Role::Bridge][*k];
            let mut roles = vec![main];
            roles.extend(Role::ALL.into_iter().filter(|r| *r != main && r.part() == *k));
            let names: Vec<String> = roles
                .into_iter()
                .filter_map(|r| {
                    let mut hit = song.sections.iter().filter(|s| s.role == r && (s.own.is_none() || r == main));
                    let n = hit.by_ref().count();
                    (n > 0).then(|| if n == 1 { r.name().to_string() } else { plural(r) })
                })
                .collect();
            format!("the {}", list(&names))
        }
    }
}

impl Plan {
    pub fn needs_model(&self) -> bool {
        !self.fields.is_empty() || !self.settings.is_empty() || !self.sounds.is_empty() || self.words
    }

    pub fn place_text(&self, song: &Song) -> String {
        let vocal: Vec<usize> = self.effects.iter().map(|e| e.0).chain(self.sprinkle.iter().copied()).chain(self.chop.iter().chain(&self.scatter).copied()).collect();
        if !vocal.is_empty() {
            let mut v = vocal;
            v.sort_unstable();
            v.dedup();
            return place_label(song, &Place::Sections(v));
        }
        if self.fields.is_empty() && !self.words || self.places.len() == 3 {
            return "the whole song".into();
        }
        list(&self.places.iter().map(|p| place_label(song, &p.1)).collect::<Vec<_>>())
    }

    /// The sections whose words are rewritten. Choruses share theirs, so one stands for all.
    pub fn lyric_sections(&self, song: &Song) -> Vec<usize> {
        let mut chorus = false;
        (0..song.sections.len())
            .filter(|i| {
                let s = &song.sections[*i];
                let covered = self.places.iter().any(|(_, p)| match p {
                    Place::Sections(v) => v.contains(i),
                    Place::Shared(k) => s.role.part() == *k,
                });
                let again = s.role == Role::Chorus && chorus;
                chorus |= covered && s.role == Role::Chorus;
                covered && !again && (s.role.sings() || s.lyrics.iter().any(|l| !l.trim().is_empty()))
            })
            .collect()
    }
}

/// Where an edit lands, when it isn't worked out from the text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Reach {
    /// Go by what the text says.
    Text,
    Selected,
    Everything,
}

fn has(words: &[&str], any: &[&str]) -> bool {
    words.iter().any(|w| any.contains(w))
}

const MOOD: &[&str] = &[
    "darker", "dark", "sad", "sadder", "scary", "scarier", "creepy", "creepier", "evil", "moody", "happy", "happier",
    "bright", "brighter", "cheerful", "minor", "major", "scale", "key", "epic", "dreamy", "weird", "weirder",
];

pub fn plan(text: &str, song: &Song, selected: usize, reach: Reach) -> Result<Plan, String> {
    let lower = text.to_lowercase().replace("lo-fi", "lofi").replace("lo fi", "lofi").replace("hi-hat", "hat").replace("hi hat", "hat").replace("build-up", "build");
    let words: Vec<&str> =
        lower.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    if words.is_empty() {
        return Err(String::new());
    }
    let mut p = Plan::default();

    // ---- where
    let all = || PART_NAMES.iter().enumerate().map(|(k, n)| (n.to_string(), Place::Shared(k))).collect::<Vec<_>>();
    let one = |i: usize| (song.sections[i].role.name().to_string(), Place::Sections(vec![i]));
    let mut picked: Vec<(String, Place)> = Vec::new();
    match reach {
        Reach::Everything => picked = all(),
        Reach::Selected if selected < song.sections.len() => picked.push(one(selected)),
        _ => {
            for (i, w) in words.iter().enumerate() {
                let prev = if i > 0 { words[i - 1] } else { "" };
                let next = words.get(i + 1).copied().unwrap_or("");
                let after = words.get(i + 2).copied().unwrap_or("");
                if (*w == "here" || (prev == "this" && ["section", "part"].contains(w))) && selected < song.sections.len() {
                    picked.push(one(selected));
                    continue;
                }
                let role = match *w {
                    "verse" | "verses" => Role::Verse,
                    "chorus" | "choruses" => Role::Chorus,
                    "bridge" | "bridges" => Role::Bridge,
                    "intro" | "intros" | "beginning" => Role::Intro,
                    "outro" | "outros" | "ending" => Role::Outro,
                    // as verbs these mean something else: "drop the bass", "build it up"
                    "drop" | "drops" | "build" | "builds" | "buildup"
                        if ["the", "in", "a", "every", "each", "all", "both", "first", "second", "third", "last", "this", "1st", "2nd", "3rd"].contains(&prev)
                            || next.parse::<usize>().is_ok() =>
                    {
                        if w.starts_with('d') { Role::Drop } else { Role::Build }
                    }
                    _ => continue,
                };
                let same: Vec<usize> = (0..song.sections.len()).filter(|k| song.sections[*k].role == role).collect();
                if same.is_empty() {
                    return Err(format!("This song has no {}.", role.name()));
                }
                let nth = |w: &str| match w {
                    "first" | "1st" | "one" | "1" => Some(0),
                    "second" | "2nd" | "two" | "2" => Some(1),
                    "third" | "3rd" | "three" | "3" => Some(2),
                    "fourth" | "4th" | "four" | "4" => Some(3),
                    "last" | "final" => Some(same.len() - 1),
                    _ => None,
                };
                // "verse 2", but not "chorus 2 bpm faster"
                let number = nth(prev).or(if after == "bpm" { None } else { nth(next).filter(|_| !["last", "final", "one", "first", "second"].contains(&next)) });
                if prev == "this" && song.sections.get(selected).is_some_and(|s| s.role == role) {
                    picked.push(one(selected));
                } else if let Some(n) = number {
                    let at = *same.get(n).ok_or_else(|| {
                        let have = if same.len() == 1 { format!("only one {}", role.name()) } else { format!("only {} {}", same.len(), plural(role)) };
                        format!("This song has {have}.")
                    })?;
                    picked.push((format!("{}{}", role.name(), n + 1), Place::Sections(vec![at])));
                } else if role.sings() {
                    picked.push((role.name().to_string(), Place::Shared(role.part())));
                } else {
                    picked.push((role.name().to_string(), Place::Sections(same)));
                }
            }
            if picked.is_empty() {
                picked = all();
            }
        }
    }
    for x in picked {
        if !p.places.contains(&x) {
            p.places.push(x);
        }
    }
    let whole = p.places.len() == 3 && p.places.iter().all(|x| matches!(x.1, Place::Shared(_)));
    if whole {
        // no point asking for a pattern nothing plays
        p.places.retain(|(_, x)| match x {
            Place::Shared(k) => song.sections.iter().any(|s| s.role.part() == *k),
            _ => true,
        });
    }

    // ---- what
    let mut lanes = [false; 5];
    let mut fields: Vec<&'static str> = Vec::new();
    for (any, lane, f) in [
        (&["melody", "melodies", "tune", "vocal", "vocals", "singing", "singer", "sing", "voice", "zack"][..], 0, &["melody", "melody2"][..]),
        (&["drum", "drums", "beat", "beats", "percussion", "rhythm", "kit"], 1, &["kick", "snare", "hat"]),
        (&["kick", "kicks"], 1, &["kick"]),
        (&["snare", "snares", "clap", "claps"], 1, &["snare"]),
        (&["hat", "hats", "hihat", "hihats"], 1, &["hat"]),
        (&["bass", "bassline"], 2, &["bass"]),
        (&["chord", "chords", "progression", "harmony"], 3, &["chords"]),
        (&["lead", "hook", "riff", "synth"], 4, &["lead"]),
    ] {
        if has(&words, any) {
            lanes[lane] = true;
            fields.extend(f);
        }
    }
    p.words = has(&words, &["lyric", "lyrics", "word", "words", "rhyme", "rhymes", "line", "lines"])
        || (has(&words, &["about"]) && !lanes.contains(&true));
    for (k, on) in lanes.iter().enumerate() {
        let louder = has(&words, &["louder"]) || (has(&words, &["turn", "bring"]) && has(&words, &["up"]));
        let quieter = has(&words, &["quieter", "softer"]) || (has(&words, &["turn", "bring"]) && has(&words, &["down"]));
        if *on && (louder || quieter) {
            p.volume.push((k, if louder { 1.3 } else { 0.7 }));
        }
    }
    let locked: Vec<String> = (0..5).filter(|k| lanes[*k] && song.locks[*k]).map(|k| LANES[k].to_string()).collect();
    if !locked.is_empty() && p.volume.is_empty() {
        let verb = if locked.len() == 1 && ["Bass", "Lead"].contains(&locked[0].as_str()) { "is" } else { "are" };
        return Err(format!("{} {verb} locked. Unlock to change.", list(&locked)));
    }

    // ---- glitches, which need no model either
    let glitchy = has(&words, &["glitch", "glitches", "glitchy", "glitched", "glitchier", "glitchcore", "glitchify"]);
    let mix = has(&words, &["beat", "beats", "everything", "mix", "track", "band"]);
    let sections_in = |p: &Plan| -> Vec<usize> {
        (0..song.sections.len())
            .filter(|i| p.places.iter().any(|(_, x)| match x {
                Place::Sections(v) => v.contains(i),
                Place::Shared(k) => song.sections[*i].role == [Role::Verse, Role::Chorus, Role::Bridge][*k],
            }))
            .collect()
    };
    if glitchy && whole && (mix || !lanes.contains(&true)) {
        p.glitchify = true;
        return Ok(p);
    }
    if glitchy && mix {
        p.scatter = sections_in(&p);
        return Ok(p);
    }
    if !lanes[1..].contains(&true) {
        let effect = |w: &str| match w {
            "stutter" | "stutters" => Some(Chop::Stutter),
            "roll" => Some(Chop::Roll),
            "reverse" | "reversed" | "backwards" => Some(Chop::Reverse),
            "gate" | "gated" => Some(Chop::Gate),
            "crush" | "crushed" | "bitcrush" => Some(Chop::Crush),
            "tape" => Some(Chop::Tape),
            "freeze" | "frozen" => Some(Chop::Freeze),
            "scratch" => Some(Chop::Scratch),
            "echo" | "echoes" => Some(Chop::Echo),
            _ => None,
        };
        let sections = p.lyric_sections(song);
        let chops = has(&words, &["chop", "chops", "chopped"]);
        let fx = words.iter().find_map(|w| effect(w));
        if chops || glitchy || fx.is_some() {
            if song.locks[0] {
                return Err("Vocals are locked. Unlock to change.".into());
            }
            if chops {
                if whole {
                    return Err("Say which section to chop, like: chop the bridge.".into());
                }
                p.chop = sections_in(&p);
                return Ok(p);
            }
            if sections.is_empty() {
                if glitchy {
                    p.scatter = sections_in(&p);
                    return Ok(p);
                }
                return Err("There are no words there for effects.".into());
            }
            let Some(fx) = fx else {
                p.scatter = sections_in(&p);
                p.sprinkle = sections;
                return Ok(p);
            };
            // the rest of the request names the word: "stutter fire", "reverse the word night"
            const FILLER: &[&str] = &["the", "word", "words", "in", "on", "a", "every", "verse", "chorus", "bridge", "and", "stop", "last", "of", "each", "line", "up"];
            let exact = words.iter().position(|w| *w == "word").and_then(|i| words.get(i + 1));
            for i in &sections {
                for (l, line) in song.sections[*i].lyrics.iter().enumerate() {
                    for (k, w) in line.split_whitespace().enumerate() {
                        let w: String = w.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect();
                        let hit = match exact {
                            Some(e) => *e == w,
                            None => words.contains(&w.as_str()) && !FILLER.contains(&w.as_str()) && effect(&w).is_none(),
                        };
                        if hit {
                            p.effects.push((*i, l, k, fx));
                        }
                    }
                }
            }
            if p.effects.is_empty() {
                // no word named: the end of every line
                if exact.is_some() {
                    return Err("That word isn't in the lyrics there.".into());
                }
                for i in &sections {
                    for (l, line) in song.sections[*i].lyrics.iter().enumerate() {
                        if let Some(k) = line.split_whitespace().count().checked_sub(1) {
                            p.effects.push((*i, l, k, fx));
                        }
                    }
                }
            }
            return Ok(p);
        }
    }

    // a sound named outright needs no model
    let mut named = [false; 5];
    for (k, (name, options)) in SOUNDS.iter().enumerate() {
        let unique = |o: &str| SOUNDS.iter().filter(|s| s.1.contains(&o)).count() == 1;
        let fits = |o: &&&str| words.contains(*o) && (lanes[k] || (!lanes.contains(&true) && unique(o))) && **o != "zack";
        if let Some(o) = options.iter().find(fits) {
            if !song.locks[k] {
                named[k] = true;
                p.direct.push((name.to_string(), Value::from(*o)));
            }
        }
    }
    if let Some(o) = DELIVERIES.iter().find(|o| words.contains(o)) {
        if !song.locks[0] {
            named[0] = true;
            p.direct.push(("delivery".into(), Value::from(*o)));
        }
    }
    for (k, n) in named.iter().enumerate() {
        if lanes[k] && !n && has(&words, &["sound", "sounds", "instrument", "kit"]) {
            p.sounds.push(k);
        }
    }

    let any_lane = lanes.contains(&true);
    let mut settled = named.contains(&true) || !p.volume.is_empty() || !p.sounds.is_empty();
    if let Some(n) = words.iter().position(|w| *w == "bpm").and_then(|i| words[..i].last()?.parse::<i32>().ok()) {
        // "120 bpm", but "10 bpm faster" is relative
        let by = if has(&words, &["faster", "up", "quicker"]) { song.bpm + n } else if has(&words, &["slower", "down"]) { song.bpm - n } else { n };
        p.direct.push(("bpm".into(), Value::from(by)));
        settled = true;
    } else if !any_lane && has(&words, &["tempo", "bpm", "faster", "slower", "quicker", "speed"]) {
        p.settings.push("bpm");
        settled = true;
    }
    if has(&words, &["dirtier", "dirt", "dirty", "distortion", "distorted", "clean", "cleaner", "grit", "gritty", "grittier", "harsher"]) {
        p.settings.push("grit");
        settled |= !any_lane;
    }
    let mood = has(&words, MOOD);
    if mood && whole && !any_lane {
        p.settings.push("scale");
        if words.contains(&"key") {
            p.settings.push("key");
        }
    }

    // ---- which pattern fields that leaves
    p.fields = if any_lane {
        fields.into_iter().filter(|f| FIELDS.iter().any(|(n, k)| n == f && !named[*k] && !p.sounds.contains(k) && !p.volume.iter().any(|v| v.0 == *k))).collect()
    } else if (settled || p.words) && !mood {
        Vec::new()
    } else {
        FIELDS.iter().filter(|f| !song.locks[f.1]).map(|f| f.0).collect()
    };
    p.fields.dedup();
    if p.words && p.lyric_sections(song).is_empty() {
        return Err("There are no words there to change.".into());
    }
    if !p.needs_model() && p.direct.is_empty() && p.volume.is_empty() {
        return Err("Everything that would change is locked.".into());
    }
    Ok(p)
}

/// What the usual vague words mean in this app's terms.
pub fn advice(text: &str) -> String {
    let t = text.to_lowercase();
    let mut out = String::new();
    for (any, tip) in [
        (&["dark", "sad", "scar", "creep", "evil", "moody"][..], "Darker means: minor or phrygian scale, chords built around 1, 2 and 6, a lower melody, fewer lead notes."),
        (&["happ", "bright", "cheer"], "Brighter means: major scale, chords built around 1, 4 and 5, a higher melody."),
        (&["busier", "busy", "more", "fuller", "intense", "crazier", "faster"], "Busier means: clearly more x or digits in the patterns than now, including between the beats."),
        (&["simpl", "spars", "less", "calm", "fewer", "minimal", "slower", "empt"], "Calmer means: clearly fewer x or digits than now, mostly on the beats."),
        (&["heav", "hard", "aggress"], "Harder means: kick on every beat or more, strong snare on steps 5 and 13, bass mostly on 1."),
        (&["catch", "hook"], "Catchier means: a short idea that repeats within the bar, with gaps."),
        (&["weird", "strange", "glitch"], "Weirder means: hits in unexpected places and wide jumps between notes."),
    ] {
        if any.iter().any(|a| t.contains(a)) {
            out.push_str(tip);
            out.push('\n');
        }
    }
    out
}

fn hits(p: &Part, fields: &[&str]) -> usize {
    fields
        .iter()
        .filter_map(|f| match p.field(f) {
            Value::String(s) => Some(s.chars().filter(|c| *c != '.').count()),
            _ => None,
        })
        .sum()
}

/// A vague request shouldn't silence an instrument. Drop empty patterns from
/// the reply unless the request sounds like it wants something gone.
pub fn refuse_silence(text: &str, reply: &mut Value) {
    let lower = text.to_lowercase();
    let words: Vec<&str> = lower.split(|c: char| !c.is_alphanumeric()).collect();
    if has(&words, &["no", "remove", "without", "out", "silence", "silent", "stop", "mute", "empty", "cut", "kill", "drop", "delete", "off"]) {
        return;
    }
    for p in reply["patterns"].as_object_mut().into_iter().flat_map(|o| o.values_mut()).filter_map(Value::as_object_mut) {
        p.retain(|_, v| v.as_str().is_none_or(|s| s.chars().any(|c| c != '.')));
    }
}

/// Did the reply go the way it was asked to? Small models sometimes don't.
pub fn right_way(text: &str, before: &Song, after: &Song, plan: &Plan) -> bool {
    let words = text.to_lowercase();
    let count = |s: &Song| -> usize { plan.places.iter().map(|(_, p)| hits(s.part_at(p), &plan.fields)).sum() };
    let patterns = plan.fields.iter().any(|f| !["chords", "melody", "melody2"].contains(f));
    if before == after {
        return false;
    }
    if patterns && ["busier", "fuller", "more notes", "more drums"].iter().any(|w| words.contains(w)) {
        return count(after) > count(before);
    }
    if patterns && ["sparser", "simpler", "fewer", "emptier", "calmer"].iter().any(|w| words.contains(w)) {
        return count(after) < count(before);
    }
    if plan.settings.contains(&"bpm") {
        if words.contains("faster") || words.contains("quicker") {
            return after.bpm > before.bpm;
        }
        if words.contains("slower") {
            return after.bpm < before.bpm;
        }
    }
    true
}

impl Song {
    fn part_at(&self, place: &Place) -> &Part {
        match place {
            Place::Shared(k) => &self.parts[*k],
            Place::Sections(v) => self.part_of(v[0]),
        }
    }

    pub fn current(&self, place: &Place, fields: &[&str]) -> Value {
        let p = self.part_at(place);
        Value::Object(fields.iter().map(|f| (f.to_string(), p.field(f))).collect())
    }

    fn set(&mut self, name: &str, v: &Value) {
        let text = |into: &mut String| {
            if let Some(s) = v.as_str() {
                *into = s.to_string();
            }
        };
        match name {
            "voice" => text(&mut self.vocal.voice),
            "delivery" => text(&mut self.vocal.delivery),
            "drums" => text(&mut self.sounds.drums),
            "bass" => text(&mut self.sounds.bass),
            "chords" => text(&mut self.sounds.chords),
            "lead" => text(&mut self.sounds.lead),
            "key" => text(&mut self.key),
            "scale" => text(&mut self.scale),
            "bpm" => self.bpm = v.as_f64().map_or(self.bpm, |n| n as i32),
            "grit" => self.sounds.grit = v.as_f64().map_or(self.sounds.grit, |n| n as i32),
            _ => {}
        }
    }

    /// Carry out a plan with the model's reply. Anything in the reply that the
    /// plan doesn't allow is ignored.
    pub fn apply(&mut self, plan: &Plan, reply: &Value) {
        for (name, v) in &plan.direct {
            self.set(name, v);
        }
        for (i, line, word, fx) in &plan.effects {
            self.with_same_words(*i, |s| {
                let mut all = s.fx(*line, *word).to_vec();
                if !all.contains(fx) {
                    all.push(*fx);
                }
                s.set_fx(*line, *word, all);
            });
        }
        for i in &plan.sprinkle {
            self.sprinkle(*i, self.seed ^ (self.sections[*i].glitches.len() as u64 + 1) << 8 ^ *i as u64);
        }
        for i in &plan.scatter {
            // a different roll each time it's asked for
            let turn = self.sections[*i].beats.bytes().fold(7u64, |h, b| h.wrapping_mul(131).wrapping_add(b as u64));
            self.scatter(*i, 0.6, self.seed ^ turn ^ (*i as u64) << 9);
        }
        if plan.glitchify {
            let turn = self.sections.iter().flat_map(|s| s.beats.bytes()).fold(7u64, |h, b| h.wrapping_mul(131).wrapping_add(b as u64));
            self.glitchify(self.seed ^ turn);
        }
        for i in &plan.chop {
            self.sections[*i].chopped = true;
            self.sections[*i].chop += 1;
        }
        for (lane, by) in &plan.volume {
            self.mix.volume[*lane] = (self.mix.volume[*lane] * by).clamp(0.1, 1.5);
        }
        for name in &plan.settings {
            self.set(name, &reply[*name]);
        }
        for k in &plan.sounds {
            self.set(SOUNDS[*k].0, &reply[SOUNDS[*k].0]);
        }
        for (key, place) in &plan.places {
            let new = &reply["patterns"][key.as_str()];
            // only fields that really change, so a linked section never splits for nothing
            let now = self.part_at(place).clone();
            let mut next = now.clone();
            for f in &plan.fields {
                next.set_field(f, &new[*f]);
            }
            next.sanitize();
            let changed: Vec<&str> = plan.fields.iter().copied().filter(|f| next.field(f) != now.field(f)).collect();
            if changed.is_empty() {
                continue;
            }
            match place {
                Place::Shared(k) => {
                    let main = [Role::Verse, Role::Chorus, Role::Bridge][*k];
                    let split = self.sections.iter_mut().filter(|s| s.role == main).filter_map(|s| s.own.as_mut());
                    for p in std::iter::once(&mut self.parts[*k]).chain(split) {
                        for f in &changed {
                            p.set_field(f, &next.field(f));
                        }
                    }
                }
                Place::Sections(v) => {
                    for i in v {
                        let mut p = self.part_of(*i).clone();
                        for f in &changed {
                            p.set_field(f, &next.field(f));
                        }
                        self.sections[*i].own = Some(p);
                    }
                }
            }
        }
        if plan.words {
            for i in plan.lyric_sections(self) {
                let lines = crate::llm::read_lines(&reply["words"][format!("section{}", i + 1)]);
                if !lines.is_empty() {
                    self.set_lyrics(i, lines);
                }
            }
        }
        self.sanitize();
    }

    /// The values a plan covers, in the shape of a model's reply. Lets a
    /// finished edit land on a song that has moved on in other ways.
    pub fn as_reply(&self, plan: &Plan) -> Value {
        let s = &self.sounds;
        let mut o = serde_json::json!({
            "bpm": self.bpm, "key": self.key, "scale": self.scale, "grit": s.grit, "voice": self.vocal.voice,
            "drums": s.drums, "bass": s.bass, "chords": s.chords, "lead": s.lead,
            "patterns": {}, "words": {},
        });
        for (key, place) in &plan.places {
            o["patterns"][key.as_str()] = self.current(place, &plan.fields);
        }
        for i in plan.lyric_sections(self) {
            o["words"][format!("section{}", i + 1)] = Value::from(self.sections[i].lyrics.clone());
        }
        o
    }

    /// Put newly written music in place, except for the lanes in `keep`.
    /// Sections with their own pattern hold on to their kept lanes too.
    pub fn take_music(&mut self, new: &Song, keep: [bool; 5]) {
        if !keep.contains(&true) {
            // a kept lane only sounds the same at the same speed, in the same key
            self.bpm = new.bpm;
            self.key = new.key.clone();
            self.scale = new.scale.clone();
            self.sounds.grit = new.sounds.grit;
            self.vocal.bits = new.vocal.bits;
            self.seed = new.seed;
        }
        let from = [&new.vocal.voice, &new.sounds.drums, &new.sounds.bass, &new.sounds.chords, &new.sounds.lead];
        for (k, v) in from.into_iter().enumerate() {
            if !keep[k] {
                self.set(SOUNDS[k].0, &Value::from(v.as_str()));
            }
        }
        if !keep[0] {
            self.vocal.delivery = new.vocal.delivery.clone();
        }
        let blend = |old: &Part, new: &Part| {
            let mut p = new.clone();
            for (f, lane) in FIELDS {
                if keep[lane] {
                    p.set_field(f, &old.field(f));
                }
            }
            p
        };
        for (old, new) in self.parts.iter_mut().zip(&new.parts) {
            *old = blend(old, new);
        }
        for s in &mut self.sections {
            if let Some(own) = &s.own {
                let k = s.role.part();
                let p = blend(own, &new.parts[k]);
                s.own = (p != self.parts[k]).then_some(p);
            }
        }
        self.sanitize();
    }
}

/// "Changed kick and snare in the chorus", or nothing if nothing did.
pub fn describe(before: &Song, after: &Song) -> Option<String> {
    let mut settings: Vec<String> = Vec::new();
    let mut note = |name: &str, a: String, b: String| {
        if a != b {
            settings.push(format!("{name} to {b}"));
        }
    };
    note("tempo", before.bpm.to_string() + " bpm", after.bpm.to_string() + " bpm");
    note("key", before.key.clone(), after.key.clone());
    note("scale", before.scale.clone(), after.scale.clone());
    note("dirt", before.sounds.grit.to_string(), after.sounds.grit.to_string());
    note("voice", before.vocal.voice.clone(), after.vocal.voice.clone());
    note("delivery", before.vocal.delivery.clone(), after.vocal.delivery.clone());
    let sounds = |s: &Song| [s.sounds.drums.clone(), s.sounds.bass.clone(), s.sounds.chords.clone(), s.sounds.lead.clone()];
    for (name, (a, b)) in ["drum sound", "bass sound", "chord sound", "lead sound"].iter().zip(sounds(before).into_iter().zip(sounds(after))) {
        note(name, a, b);
    }
    for k in 0..5 {
        let pc = |s: &Song| format!("{:.0}%", s.mix.volume[k] * 100.0);
        note(&format!("{} volume", LANES[k].to_lowercase()), pc(before), pc(after));
    }
    // group sections by what changed in them, so the sentence stays short
    let mut groups: Vec<(Vec<String>, Vec<usize>)> = Vec::new();
    for i in 0..after.sections.len().min(before.sections.len()) {
        let (a, b) = (before.part_of(i), after.part_of(i));
        let mut what: Vec<String> = FIELDS.iter().filter(|f| a.field(f.0) != b.field(f.0)).map(|f| field_name(f.0)).collect();
        if before.sections[i].lyrics != after.sections[i].lyrics {
            what.push("words".into());
        }
        let vocal = |s: &Section| (s.glitches.clone(), s.is_chopped(), s.chop);
        if vocal(&before.sections[i]) != vocal(&after.sections[i]) {
            what.push("vocal effects".into());
        }
        let glitch = |s: &Section| (s.beats.clone(), s.spare_vocals);
        if glitch(&before.sections[i]) != glitch(&after.sections[i]) {
            what.push("glitch track".into());
        }
        if before.sections[i].sounds != after.sections[i].sounds {
            what.push("sound effects".into());
        }
        if before.sections[i].length != after.sections[i].length {
            what.push("length".into());
        }
        if what.is_empty() {
            continue;
        }
        match groups.iter_mut().find(|g| g.0 == what) {
            Some(g) => g.1.push(i),
            None => groups.push((what, vec![i])),
        }
    }
    let mut out: Vec<String> = Vec::new();
    if !settings.is_empty() {
        out.push(format!("Changed {}", list(&settings)));
    }
    for (what, at) in groups {
        let place = if at.len() == after.sections.len() { "every section".into() } else {
            let mut names: Vec<String> = Vec::new();
            for role in Role::ALL {
                let mine: Vec<usize> = at.iter().copied().filter(|i| after.sections[*i].role == role).collect();
                let total = after.sections.iter().filter(|s| s.role == role).count();
                if mine.len() == total && total > 1 {
                    names.push(format!("the {}", plural(role)));
                } else {
                    names.extend(mine.iter().map(|i| section_label(after, *i)));
                }
            }
            list(&names)
        };
        out.push(format!("Changed {} in {place}", list(&what)));
    }
    (!out.is_empty()).then(|| out.join(". "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn go(text: &str) -> Plan {
        plan(text, &Song::demo(), 1, Reach::Text).unwrap_or_else(|e| panic!("{text}: {e}"))
    }

    #[test]
    fn requests_only_reach_what_they_name() {
        // demo: intro verse chorus verse chorus drop outro
        let p = go("busier drums in the second verse");
        assert_eq!(p.places, vec![("verse2".into(), Place::Sections(vec![3]))]);
        assert_eq!(p.fields, ["kick", "snare", "hat"]);
        assert_eq!(go("busier drums in verse 2"), p);
        assert_eq!(go("less kick in the chorus").places, vec![("chorus".into(), Place::Shared(1))]);
        assert_eq!(go("less kick in the chorus").fields, ["kick"]);
        assert_eq!(go("make the drop crazier").places, vec![("drop".into(), Place::Sections(vec![5]))]);
        assert_eq!(go("drop the bass out").places.len(), 2, "a verb, and the demo has no bridge");
        assert_eq!(go("simpler chords in this section").places[0].1, Place::Sections(vec![1]));
        assert_eq!(go("make the second verse darker").fields.len(), 8);
        assert!(go("darker").settings.contains(&"scale"));
        assert!(plan("darker bridge", &Song::demo(), 0, Reach::Text).unwrap_err().contains("no bridge"));
        assert!(plan("third verse sadder", &Song::demo(), 0, Reach::Text).unwrap_err().contains("only 2 verses"));
        let words = go("make the second verse about the moon");
        assert!(words.words && words.fields.is_empty());
        assert_eq!(words.lyric_sections(&Song::demo()), [3]);
        assert_eq!(go("funnier lyrics in the chorus").lyric_sections(&Song::demo()), [2]);
    }

    #[test]
    fn plain_requests_skip_the_model() {
        for (text, check) in [
            ("120 bpm", (|s: &Song| s.bpm == 120) as fn(&Song) -> bool),
            ("10 bpm faster", |s| s.bpm == 174),
            ("make the bass acid", |s| s.sounds.bass == "acid"),
            ("gabber drums", |s| s.sounds.drums == "gabber"),
            ("lo-fi drums", |s| s.sounds.drums == "lofi"),
            ("use the 909 kit", |s| s.sounds.drums == "909"),
            ("louder drums", |s| s.mix.volume[1] > 1.2),
            ("use the robot voice", |s| s.vocal.voice == "robot"),
        ] {
            let p = go(text);
            assert!(!p.needs_model(), "{text}: {p:?}");
            let mut s = Song::demo();
            s.apply(&p, &Value::Null);
            assert!(check(&s), "{text}");
            assert_eq!(s.parts, Song::demo().parts, "{text}");
        }
        assert_eq!(go("make it faster").settings, ["bpm"]);
        assert!(go("make it faster").fields.is_empty());
    }

    #[test]
    fn replies_cannot_touch_anything_else() {
        let before = Song::demo();
        let p = go("busier drums in the second verse");
        let reply = json!({"bpm": 60, "drums": "chip", "patterns": {
            "verse2": {"kick": "xxxxxxxxxxxxxxxx", "bass": "9999999999999999", "snare": before.parts[0].snare},
            "chorus": {"kick": "................"}}});
        let mut s = before.clone();
        s.apply(&p, &reply);
        let own = s.sections[3].own.clone().unwrap();
        assert_eq!(own, Part { kick: "x".repeat(16), ..before.parts[0].clone() });
        s.sections[3].own = None;
        assert_eq!(s, before);
    }

    #[test]
    fn vocal_effects_by_name() {
        let demo = Song::demo();
        let run = |t: &str| {
            let p = go(t);
            assert!(!p.needs_model(), "{t}: {p:?}");
            let mut s = demo.clone();
            s.apply(&p, &Value::Null);
            s
        };
        // "set the fence on fire" is line 3 of the chorus, and choruses share
        let s = run("stutter fire in the chorus");
        for i in [2, 4] {
            assert_eq!(s.sections[i].glitches, vec![Glitch { line: 2, word: 4, fx: vec![Chop::Stutter] }]);
        }
        assert!(run("reverse the second verse").sections[3].glitches.iter().all(|g| g.fx == [Chop::Reverse]));
        assert!(!run("glitch the chorus").sections[2].glitches.is_empty());
        assert!(!run("glitch the beat in the drop").sections[5].beats.is_empty());
        assert!(run("glitch the beat in the drop").sections[2].beats.is_empty());
        let all = run("glitch the whole song");
        assert!(all.sections.iter().all(|s| !s.beats.is_empty()) && !all.sections[2].glitches.is_empty());
        assert!(run("chop the drop").sections[5].chop == 1);
        assert!(plan("reverse the word banana", &demo, 0, Reach::Text).unwrap_err().contains("isn't in"));
        assert!(!go("glitchier drums").fields.is_empty());
    }

    #[test]
    fn silence_must_be_asked_for() {
        let reply = json!({"patterns": {"verse": {"kick": "................", "hat": "x..............."}}});
        let (mut a, mut b) = (reply.clone(), reply.clone());
        refuse_silence("darker", &mut a);
        refuse_silence("take the kick out", &mut b);
        assert_eq!(a["patterns"]["verse"], json!({"hat": "x..............."}));
        assert_eq!(b, reply);
    }

    #[test]
    fn locks_hold() {
        let mut s = Song::demo();
        s.locks[1] = true;
        assert!(plan("busier drums", &s, 0, Reach::Text).unwrap_err().contains("locked"));
        assert!(!plan("darker", &s, 0, Reach::Text).unwrap().fields.contains(&"kick"));
        // the second verse has its own drums and lead
        s.sections[3].own = Some(Part { kick: "xx..............".into(), lead: "9...............".into(), ..s.parts[0].clone() });
        let old = s.clone();
        let new = Song { bpm: 90, key: "D".into(), parts: vec![Part::default(); 3], ..Song::default() };
        s.take_music(&new, s.locks);
        assert_eq!((s.bpm, s.key.as_str(), s.sounds.drums.as_str()), (164, "F", "breaks"));
        assert_eq!(s.parts[0].kick, old.parts[0].kick);
        assert_eq!(s.parts[0].lead, new.parts[0].lead);
        let own = s.sections[3].own.as_ref().unwrap();
        assert_eq!((own.kick.as_str(), &own.lead), ("xx..............", &new.parts[0].lead));
        // nothing kept: everything is new, and nothing stays split
        s.take_music(&new, [false; 5]);
        assert!(s.bpm == 90 && s.sections.iter().all(|x| x.own.is_none()));
        assert_eq!(s.sections[1].lyrics, old.sections[1].lyrics);
    }

    #[test]
    fn changes_are_described() {
        let a = Song::demo();
        let mut b = a.clone();
        b.parts[1].kick = "x...............".into();
        b.bpm = 120;
        assert_eq!(describe(&a, &b).unwrap(), "Changed tempo to 120 bpm. Changed kick in the choruses, the drop and the outro");
        assert_eq!(describe(&a, &a), None);
        assert_eq!(go("busier chorus").place_text(&a), "the choruses, drop and outro");
    }
}
