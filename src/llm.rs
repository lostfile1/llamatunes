//! Talking to llama.cpp: finding or starting `llama-server`, and asking the
//! model for a song. Replies are forced into shape with a JSON schema, which
//! llama.cpp enforces token by token, so even a small model can't go off
//! the rails. Any other server with an OpenAI-style API works too.

use crate::edit::{advice, refuse_silence, right_way, Place, Plan, FIELDS, SOUNDS};
use crate::song::*;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Where local servers usually listen: llama.cpp, then LM Studio, then Ollama.
pub const USUAL: [&str; 4] =
    ["http://127.0.0.1:8080", "http://127.0.0.1:8087", "http://127.0.0.1:1234", "http://127.0.0.1:11434"];

/// The port LlamaTunes uses for a server it starts itself.
const OWN: &str = "http://127.0.0.1:8087";

#[derive(Clone, Debug, PartialEq)]
pub struct Server {
    pub url: String,
    pub model: String,
    /// Everything this server can run. llama.cpp loads the chosen one on demand.
    pub models: Vec<String>,
}

impl Server {
    pub fn short_name(&self) -> String {
        short(&self.model)
    }
}

pub fn short(model: &str) -> String {
    model.rsplit(['/', '\\']).next().unwrap_or(model).trim_end_matches(".gguf").to_string()
}

fn base(url: &str) -> String {
    let u = url.trim().trim_end_matches('/').trim_end_matches("/v1").to_string();
    if u.contains("://") { u } else { format!("http://{u}") }
}

fn agent(read: u64) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(3))
        .timeout_read(Duration::from_secs(read))
        .build()
}

fn explain(e: ureq::Error) -> String {
    match e {
        ureq::Error::Status(code, r) => {
            let body = r.into_string().unwrap_or_default();
            let msg = serde_json::from_str::<Value>(&body)
                .ok()
                .and_then(|v| v["error"]["message"].as_str().or(v["error"].as_str()).map(str::to_string))
                .unwrap_or(body);
            format!("The model server answered {code}: {}", msg.chars().take(300).collect::<String>())
        }
        ureq::Error::Transport(t) => format!("Lost touch with the model server ({t})"),
    }
}

/// Is there a model at this address, and which one?
pub fn probe(url: &str, favourite: &str) -> Result<Server, String> {
    let url = base(url);
    let v: Value = agent(4)
        .get(&format!("{url}/v1/models"))
        .call()
        .map_err(|e| match e {
            ureq::Error::Status(503, _) => "The model is still loading".to_string(),
            e => explain(e),
        })?
        .into_json()
        .map_err(|_| format!("{url} is not a model server"))?;
    // llama-server lists models before it has finished loading them
    if let Err(ureq::Error::Status(503, _)) = agent(4).get(&format!("{url}/health")).call() {
        return Err("The model is still loading".into());
    }
    let list: Vec<&Value> = v["data"].as_array().map(|a| a.iter().collect()).unwrap_or_default();
    let models: Vec<String> = list.iter().filter_map(|m| m["id"].as_str()).map(str::to_string).collect();
    // the one you picked last time, else one that's already loaded, else the first
    let loaded = list.iter().find(|m| m["status"]["value"] == "loaded").and_then(|m| m["id"].as_str());
    let model = models
        .iter()
        .find(|m| *m == favourite)
        .cloned()
        .or(loaded.map(str::to_string))
        .or(models.first().cloned())
        .ok_or_else(|| format!("{url} has no model loaded"))?;
    Ok(Server { url, model, models })
}

/// Try the given address first, then the usual ones.
pub fn find(preferred: &str, favourite: &str) -> Option<Server> {
    if !preferred.trim().is_empty() {
        if let Ok(s) = probe(preferred, favourite) {
            return Some(s);
        }
    }
    USUAL.iter().find_map(|u| probe(u, favourite).ok())
}

// ---------------------------------------------------------------- starting one

/// A llama-server started by this app. It stops when this is dropped.
pub struct Started {
    child: Child,
    log: PathBuf,
}

impl Drop for Started {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Started {
    /// `Some(reason)` if it has died.
    pub fn died(&mut self) -> Option<String> {
        self.child.try_wait().ok().flatten()?;
        let log = std::fs::read_to_string(&self.log).unwrap_or_default();
        let why = log
            .lines()
            .rev()
            .find(|l| l.to_ascii_lowercase().contains("error") || l.contains("failed"))
            .or(log.lines().last())
            .unwrap_or("it gave no reason");
        Some(format!("llama-server stopped: {}", why.trim().chars().take(240).collect::<String>()))
    }
}

/// Start llama-server on a model file. It listens on this computer only.
pub fn start(program: &str, model: &Path, log: PathBuf) -> Result<(Started, String), String> {
    // the classic program first, then the newer all-in-one `llama`
    let given = program.trim();
    let tries: Vec<(&str, &[&str])> =
        if given.is_empty() { vec![("llama-server", &[]), ("llama", &["serve"])] } else { vec![(given, &[])] };
    let mut child = Err("Couldn't find llama-server".to_string());
    for (program, first) in tries {
        let out = std::fs::File::create(&log).map_err(|e| format!("Can't write {}: {e}", log.display()))?;
        let err = out.try_clone().map_err(|e| e.to_string())?;
        let mut cmd = Command::new(program);
        cmd.args(first).arg("-m").arg(model);
        cmd.args(["--host", "127.0.0.1", "--port", "8087", "-c", "8192", "-np", "1", "--jinja"]);
        match cmd.stdin(Stdio::null()).stdout(out).stderr(err).spawn() {
            Ok(c) => {
                child = Ok(c);
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                child = Err(format!(
                    "Couldn't find {program}. Install llama.cpp, or give the full path to llama-server."
                ))
            }
            Err(e) => return Err(format!("Couldn't start {program}: {e}")),
        }
    }
    let child = child?;
    Ok((Started { child, log }, OWN.to_string()))
}

/// Look for model files in the places they usually end up.
pub fn models(home: &Path) -> Vec<PathBuf> {
    fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for e in entries.flatten().take(2000) {
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_lowercase();
            if p.is_dir() {
                if depth > 0 {
                    walk(&p, depth - 1, out);
                }
            } else if name.ends_with(".gguf")
                && !name.contains("mmproj")
                && !name.contains("vocab")
                // a split model is opened by its first piece
                && (!name.contains("-of-") || name.contains("00001-of-"))
            {
                out.push(p);
            }
        }
    }
    let mut out = Vec::new();
    for (dir, depth) in [
        ("models", 3),
        ("Models", 3),
        ("llama.cpp/models", 2),
        ("Downloads", 1),
        (".cache/llama.cpp", 2),
        ("Library/Caches/llama.cpp", 2),
        ("AppData/Local/llama.cpp", 2),
        (".cache/huggingface/hub", 4),
        (".lmstudio/models", 3),
        (".cache/lm-studio/models", 3),
        (".local/share/llamatunes/models", 1),
    ] {
        walk(&home.join(dir), depth, &mut out);
    }
    out.sort();
    out.dedup();
    out
}

// ---------------------------------------------------------------- asking

pub struct Ask<'a> {
    pub server: &'a Server,
    pub stop: &'a AtomicBool,
    /// Called with everything written so far.
    pub progress: &'a mut dyn FnMut(&str),
}

pub const STOPPED: &str = "Stopped";

/// Drop thinking and code fences, and keep the outermost object. If the reply
/// was cut short, close whatever is still open.
fn extract(text: &str) -> Option<Value> {
    let text = text.rsplit("</think>").next()?;
    let s = &text[text.find('{')?..];
    if let Some(end) = s.rfind('}') {
        if let Ok(v) = serde_json::from_str(&s[..=end]) {
            return Some(v);
        }
    }
    let mut stack = Vec::new();
    let (mut quoted, mut escaped) = (false, false);
    for c in s.chars() {
        match c {
            _ if escaped => escaped = false,
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            '{' if !quoted => stack.push('}'),
            '[' if !quoted => stack.push(']'),
            '}' | ']' if !quoted => {
                stack.pop();
            }
            _ => {}
        }
    }
    let mut fixed = s.to_string();
    if quoted {
        fixed.push('"');
    }
    fixed = fixed.trim_end().trim_end_matches(',').to_string();
    fixed.extend(stack.iter().rev());
    serde_json::from_str(&fixed).ok()
}

fn chat(ask: &mut Ask, system: &str, user: &str, schema: &Value, temperature: f32, seed: u64) -> Result<Value, String> {
    let url = format!("{}/v1/chat/completions", ask.server.url);
    // The full schema first; servers that don't know it get plain JSON mode, then nothing.
    let formats = [
        json!({"type": "json_schema", "json_schema": {"name": "song", "strict": true, "schema": schema}}),
        json!({"type": "json_object"}),
        Value::Null,
    ];
    let mut last = String::new();
    for format in formats {
        let mut body = json!({
            "model": ask.server.model,
            "messages": [
                {"role": "system", "content": system},
                {"role": "user", "content": user},
            ],
            "temperature": temperature,
            "top_p": 0.95,
            "max_tokens": 2400,
            "seed": seed % 1_000_000_007,
            "stream": true,
            // thinking models would spend minutes on this first
            "chat_template_kwargs": {"enable_thinking": false},
        });
        if format.is_null() {
            body["messages"][1]["content"] =
                json!(format!("{user}\n\nReply with one JSON object only, matching this JSON schema:\n{schema}"));
        } else {
            body["response_format"] = format;
        }
        let reply = match agent(300).post(&url).send_json(body) {
            Ok(r) => r,
            Err(e @ ureq::Error::Status(400 | 422 | 500 | 501, _)) => {
                last = explain(e);
                continue;
            }
            Err(e) => return Err(explain(e)),
        };
        let mut text = String::new();
        for line in BufReader::new(reply.into_reader()).lines() {
            if ask.stop.load(Ordering::Relaxed) {
                return Err(STOPPED.into());
            }
            let line = line.map_err(|e| format!("Lost touch with the model server ({e})"))?;
            let Some(data) = line.strip_prefix("data:") else { continue };
            let Ok(v) = serde_json::from_str::<Value>(data.trim()) else { continue };
            if let Some(m) = v["error"]["message"].as_str() {
                return Err(format!("The model server reported: {m}"));
            }
            if let Some(t) = v["choices"][0]["delta"]["content"].as_str() {
                text.push_str(t);
                (ask.progress)(&text);
            }
        }
        match extract(&text) {
            Some(v) => return Ok(v),
            None => last = "The model's reply wasn't usable. Try again, or try a different model.".into(),
        }
    }
    Err(last)
}

// ---------------------------------------------------------------- the band

const BAND: &str = "You are a producer who writes catchy, energetic electronic songs. You fill in a form that a \
synthesizer plays. The singer is a crunchy 1980s robot voice.

How the form works:
- Patterns are 16 characters, one bar of sixteenth notes. In drum patterns x is a hit and . is silence.
- Bass digits are scale degrees counted from the chord root: 1 root, 3 third, 5 fifth, 8 octave. . is silence.
- Lead digits are scale degrees of the key, 1 to 9. A good lead is a short hook with gaps in it.
- Chords are four scale degrees, one per bar, such as [1,6,3,7] or [6,7,1,5] or [1,4,6,5].
- Melody is 8 scale degrees that the singer follows across one line. Move mostly in small steps, with one leap. \
The chorus melody sits higher than the verse melody.
- Melody2 is the answer to melody: the singer follows it on every second line. Give it a clearly different shape, \
and let it end nearer to 1.
- grit is distortion, from 0 clean to 10 destroyed.

Genre guide:
- breakcore, digital hardcore: 160-185 bpm, breaks or gabber drums, reese bass, chip or scream lead, grit 6-9, \
kick x..x......xx...., snare ....x..x.x..x..x
- house, techno: 120-135 bpm, 909 drums, kick x...x...x...x..., hat ..x...x...x...x.
- drum and bass, jungle: 165-176 bpm, breaks or jungle drums, reese or sub bass, kick x.........x....., snare ....x.......x...
- synthwave: 90-115 bpm, punchy drums, saw bass, supersaw or pad chords, bass 1.1.1.1.1.1.1.1.
- trap, hip hop: 130-150 bpm, trap or 808 drums, sub bass, chant delivery, snare ........x......., bell lead
- UK garage: 130-136 bpm, garage drums, kick x.........x....., snare ....x.......x..., organ or stab chords, sub bass
- industrial: 110-145 bpm, industrial drums, acid or saw bass, scream lead, phrygian, grit 7-10
- electro: 110-130 bpm, electro drums, square bass, kick x.....x...x.....
- lofi: 72-90 bpm, lofi drums, sub bass, pad chords, bell lead, grit 1-3, few notes
- punk, rock: 150-180 bpm, acoustic drums, saw bass, square lead, grit 4-7
- chiptune: 140-170 bpm, chip drums, square bass, arp chords, chip lead
- glitchcore: 150-180 bpm, trap or breaks drums, fuzz or reese bass, hyper or chip lead, crystal or supersaw chords, \
elf voice, grit 5-8, busy hats, a short sweet hook over ugly drums
- hyperpop: 140-165 bpm, trap or punchy drums, fuzz or wobble bass, hyper lead, supersaw chords, major, elf voice, grit 3-6
- dubstep: 140 bpm, trap or industrial drums, wobble bass, kick x.........x....., snare ........x.......
- slow and sad: 70-95 bpm, pad chords, bell lead, sub bass, grit 0-2

Fit every choice to the request. Make the verse, chorus and bridge clearly different from each other.";

fn one_of(v: &[&str]) -> Value {
    json!({"type": "string", "enum": v})
}

fn object(props: serde_json::Map<String, Value>) -> Value {
    let names: Vec<String> = props.keys().cloned().collect();
    json!({"type": "object", "properties": props, "required": names, "additionalProperties": false})
}

/// What the model may write for one blank in the form.
fn blank(name: &str) -> Value {
    let degrees = |n: usize, max: i32| {
        json!({"type": "array", "items": {"type": "integer", "minimum": 1, "maximum": max}, "minItems": n, "maxItems": n})
    };
    match name {
        "bpm" => json!({"type": "integer", "minimum": 70, "maximum": 190}),
        "grit" => json!({"type": "integer", "minimum": 0, "maximum": 10}),
        "key" => one_of(&KEYS),
        "scale" => one_of(&SCALES.iter().map(|s| s.0).collect::<Vec<_>>()),
        "delivery" => one_of(DELIVERIES),
        "chords" => degrees(4, 7),
        "melody" | "melody2" => degrees(8, 9),
        "kick" | "snare" | "hat" => json!({"type": "string", "pattern": "^[x.]{16}$"}),
        _ => json!({"type": "string", "pattern": "^[1-9.]{16}$"}),
    }
}

fn pattern_schema(fields: &[&str]) -> Value {
    object(fields.iter().map(|f| (f.to_string(), blank(f))).collect())
}

/// The whole form, or without a `length` only the music, minus the lanes to `keep`.
fn band_schema(length: Option<usize>, keep: [bool; 5]) -> Value {
    let mut props = serde_json::Map::new();
    if let Some(n) = length {
        props.insert("title".into(), json!({"type": "string", "pattern": "^[A-Za-z][A-Za-z' ]{2,30}$"}));
        props.insert("form".into(), one_of(FORMS[n].1));
    }
    if !keep.contains(&true) {
        for name in ["bpm", "key", "scale", "grit"] {
            props.insert(name.into(), blank(name));
        }
    }
    for (k, (name, options)) in SOUNDS.iter().enumerate() {
        if !keep[k] {
            props.insert(name.to_string(), one_of(options));
        }
    }
    if !keep[0] {
        props.insert("delivery".into(), blank("delivery"));
    }
    let fields: Vec<&str> = FIELDS.iter().filter(|f| !keep[f.1]).map(|f| f.0).collect();
    for name in PART_NAMES {
        props.insert(name.into(), pattern_schema(&fields));
    }
    object(props)
}

/// Read a model's form into a song, keeping `old` for anything missing.
fn read_band(v: &Value, old: &Song) -> Song {
    let mut s = old.clone();
    let text = |k: &str, into: &mut String| {
        if let Some(t) = v[k].as_str() {
            *into = t.to_string();
        }
    };
    text("title", &mut s.title);
    text("key", &mut s.key);
    text("scale", &mut s.scale);
    text("drums", &mut s.sounds.drums);
    text("bass", &mut s.sounds.bass);
    text("chords", &mut s.sounds.chords);
    text("lead", &mut s.sounds.lead);
    text("voice", &mut s.vocal.voice);
    text("delivery", &mut s.vocal.delivery);
    if let Some(n) = v["bpm"].as_f64() {
        s.bpm = n as i32;
    }
    if let Some(n) = v["grit"].as_f64() {
        s.sounds.grit = n as i32;
        // dirtier songs get a crunchier Zack
        s.vocal.bits = [8, 7, 6, 6, 6, 5, 5, 5, 4, 4, 4][(n as i32).clamp(0, 10) as usize];
    }
    s.parts = PART_NAMES
        .iter()
        .map(|name| serde_json::from_value(v[*name].clone()).unwrap_or_default())
        .collect();
    if let Some(form) = v["form"].as_str() {
        s.sections =
            form.split_whitespace().filter_map(Role::parse).map(Section::new).collect();
    }
    if !s.sections.iter().any(|x| x.role == Role::Chorus) {
        s.sections = FORMS[1].1[0]
            .split_whitespace()
            .filter_map(Role::parse)
            .map(Section::new)
            .collect();
    }
    s.sanitize();
    s.fill_gaps();
    s
}

fn request(prompt: &str, style: &str) -> String {
    let what = if prompt.trim().is_empty() { "surprise me" } else { prompt.trim() };
    if style.is_empty() { format!("Song request: {what}") } else { format!("Song request: {what}\nGenre: {style}") }
}

/// Write everything but the words.
pub fn write_band(ask: &mut Ask, prompt: &str, style: &str, length: usize, seed: u64) -> Result<Song, String> {
    let user = format!("{}\n\nFill in the form for this song.", request(prompt, style));
    let v = chat(ask, BAND, &user, &band_schema(Some(length.min(2)), [false; 5]), 0.8, seed)?;
    let blank = Song { prompt: prompt.trim().to_string(), seed, ..Song::default() };
    Ok(read_band(&v, &blank))
}

/// Write new music for a song that exists, leaving the lanes in `keep` alone.
/// The model is shown what stays, so the new parts can fit around it.
pub fn rewrite_band(ask: &mut Ask, song: &Song, keep: [bool; 5], style: &str, seed: u64) -> Result<Song, String> {
    let mut user = format!("{}\nTitle: {}\n", request(&song.prompt, style), song.title);
    if keep.contains(&true) {
        let fields: Vec<&str> = FIELDS.iter().filter(|f| keep[f.1]).map(|f| f.0).collect();
        user += &format!("\nThe song is {} bpm in {} {}. These parts are finished and stay as they are:\n", song.bpm, song.key, song.scale);
        for (name, p) in PART_NAMES.iter().zip(&song.parts) {
            let kept: serde_json::Map<String, Value> = fields.iter().map(|f| (f.to_string(), p.field(f))).collect();
            user += &format!("{name}: {}\n", Value::Object(kept));
        }
        let new: Vec<String> = (0..5).filter(|k| !keep[*k]).map(|k| LANES[k].to_lowercase()).collect();
        user += &format!("\nFill in the form with a fresh idea for the {}. Make it fit the finished parts.", new.join(", "));
    } else {
        user += "\nFill in the form for this song.";
    }
    let v = chat(ask, BAND, &user, &band_schema(None, keep), 0.9, seed)?;
    // blanks that weren't asked for keep their old values here, and are ignored later anyway
    let mut new = song.clone();
    new.seed = seed;
    let mut got = read_band(&v, &new);
    got.sections = song.sections.clone();
    Ok(got)
}

// ---------------------------------------------------------------- changes in plain words

const CHANGE: &str = "You edit a song by filling in a form. You are shown the current values and a request. \
Write new values that do what the request asks, clearly enough to hear. Where the request doesn't ask for a change, \
stay close to the current values.

How the form works:
- Patterns are 16 characters, one bar of sixteenth notes. In drum patterns x is a hit and . is silence. \
Characters 1, 5, 9 and 13 are the main beats.
- In drum patterns 2, 3 and 4 are fast rolls: that many hits squeezed into one step. Use them for glitchy or trap drums.
- Bass digits are scale degrees counted from the chord root: 1 root, 3 third, 5 fifth, 8 octave. . is silence.
- Lead digits are scale degrees of the key, 1 to 9. . is silence.
- Chords are four scale degrees from 1 to 7, one per bar.
- Melody is 8 scale degrees from 1 to 9 that the singer follows. Higher numbers are higher notes. Melody2 is the \
same for every second line, and answers it.
- grit is distortion, from 0 clean to 10 destroyed.
- Lyrics are short original lines of 5 to 9 syllables in plain English. Line 2 rhymes with line 4.";

/// Carry out a typed request. Returns the changed song.
pub fn change(ask: &mut Ask, song: &Song, plan: &Plan, text: &str, seed: u64) -> Result<Song, String> {
    let done = |reply: Value| {
        let mut reply = reply;
        refuse_silence(text, &mut reply);
        let mut s = song.clone();
        s.apply(plan, &reply);
        s
    };
    if !plan.needs_model() {
        return Ok(done(Value::Null));
    }
    let mut props = serde_json::Map::new();
    let mut now = serde_json::Map::new();
    for name in &plan.settings {
        props.insert(name.to_string(), blank(name));
        now.insert(name.to_string(), match *name {
            "bpm" => json!(song.bpm),
            "grit" => json!(song.sounds.grit),
            "key" => json!(song.key),
            _ => json!(song.scale),
        });
    }
    let s = &song.sounds;
    let current = [&song.vocal.voice, &s.drums, &s.bass, &s.chords, &s.lead];
    for k in &plan.sounds {
        props.insert(SOUNDS[*k].0.into(), one_of(SOUNDS[*k].1));
        now.insert(SOUNDS[*k].0.into(), json!(current[*k]));
    }
    if !plan.fields.is_empty() {
        let rolls = |v: Value| -> Value {
            // edits may use rolls; fresh songs start plain
            serde_json::from_str(&v.to_string().replace("^[x.]{16}$", "^[x.234]{16}$")).unwrap_or(v)
        };
        let each = plan.places.iter().map(|(key, _)| (key.clone(), rolls(pattern_schema(&plan.fields)))).collect();
        props.insert("patterns".into(), object(each));
        let each: serde_json::Map<String, Value> =
            plan.places.iter().map(|(key, p)| (key.clone(), song.current(p, &plan.fields))).collect();
        now.insert("patterns".into(), Value::Object(each));
    }
    if plan.words {
        let (mut shape, mut old) = (serde_json::Map::new(), serde_json::Map::new());
        for i in plan.lyric_sections(song) {
            let lines: Vec<&String> = song.sections[i].lyrics.iter().filter(|l| !l.trim().is_empty()).collect();
            let count = if lines.is_empty() { 4 } else { lines.len().min(8) };
            shape.insert(format!("section{}", i + 1), line_schema(count));
            old.insert(format!("section{}", i + 1), json!({"is": song.sections[i].role.name(), "lines": lines}));
        }
        props.insert("words".into(), object(shape));
        now.insert("words".into(), Value::Object(old));
    }
    let schema = object(props);
    let mut user = format!(
        "The song is \"{}\", {} bpm in {} {}.\nCurrent values:\n{}\n\nRequest: {}\n{}",
        song.title,
        song.bpm,
        song.key,
        song.scale,
        Value::Object(now),
        text.trim(),
        advice(text)
    );
    let first = done(chat(ask, CHANGE, &user, &schema, 0.7, seed)?);
    if right_way(text, song, &first, plan) {
        return Ok(first);
    }
    // one more go, saying what was wrong
    user += "\nYour last answer didn't do what the request asks. Make a bigger, more obvious change.";
    let second = done(chat(ask, CHANGE, &user, &schema, 1.0, seed + 1)?);
    Ok(if right_way(text, song, &second, plan) || first == *song { second } else { first })
}

// ---------------------------------------------------------------- the words

const WORDS: &str = "You write lyrics for loud, strange, catchy electronic songs sung by a robot voice. Rules:
- Write original words. Never quote an existing song.
- Every line is short: 5 to 9 syllables. Every line is a different line.
- Rhyme line 2 with line 4.
- Use plain, common English words with concrete pictures in them: things, places, bodies, machines, weather.
- The chorus is the hook. It says the song title.
- Verse two moves the story on. It does not repeat verse one.
- No numbers, no symbols, no stage directions, no section names.";

fn line_schema(lines: usize) -> Value {
    json!({
        "type": "array",
        "items": {"type": "string", "pattern": "^[A-Za-z][A-Za-z', ]{7,51}$"},
        "minItems": lines, "maxItems": lines,
    })
}

pub fn read_lines(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(|l| {
                    let l = l.trim().trim_end_matches(',');
                    // a line that hit the length limit probably ends mid-word
                    match l.rsplit_once(' ') {
                        Some((head, _)) if l.len() >= 52 => head.to_string(),
                        _ => l.to_string(),
                    }
                })
                .filter(|l| !l.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

/// Write words for every section that sings. Choruses share theirs.
pub fn write_words(ask: &mut Ask, song: &mut Song, style: &str, seed: u64) -> Result<(), String> {
    let mut props = serde_json::Map::new();
    let mut keys: Vec<Option<String>> = Vec::new();
    let mut verses = 0;
    for s in &song.sections {
        let key = match s.role {
            Role::Verse => {
                verses += 1;
                Some(format!("verse{verses}"))
            }
            Role::Chorus => Some("chorus".to_string()),
            Role::Bridge => Some("bridge".to_string()),
            _ => None,
        };
        if let Some(k) = &key {
            props.entry(k.clone()).or_insert_with(|| line_schema(4));
        }
        keys.push(key);
    }
    if props.is_empty() {
        return Ok(());
    }
    let names: Vec<String> = props.keys().cloned().collect();
    let schema = json!({"type": "object", "properties": props, "required": names, "additionalProperties": false});
    let user = format!(
        "{}\nTitle: {}\nThe music is {} bpm, in {} {}.\n\nWrite the lyrics: {}. Four lines each.",
        request(&song.prompt, style),
        song.title,
        song.bpm,
        song.key,
        song.scale,
        names.join(", ")
    );
    let v = chat(ask, WORDS, &user, &schema, 0.9, seed)?;
    for (s, key) in song.sections.iter_mut().zip(keys) {
        if let Some(k) = key {
            s.lyrics = read_lines(&v[k.as_str()]);
        }
    }
    song.sanitize();
    Ok(())
}

/// Rewrite the words of one section, with the rest of the song as context.
pub fn rewrite_section(ask: &mut Ask, song: &Song, index: usize, seed: u64) -> Result<Vec<String>, String> {
    let sheet: String = song
        .sections
        .iter()
        .filter(|s| !s.lyrics.is_empty())
        .map(|s| format!("[{}]\n{}\n\n", s.role.name(), s.lyrics.join("\n")))
        .collect();
    let role = song.sections[index].role;
    let count = song.sections[index].lyrics.len().clamp(2, 8);
    let schema = json!({"type": "object", "properties": {"lines": line_schema(count)}, "required": ["lines"],
                        "additionalProperties": false});
    let user = format!(
        "{}\nTitle: {}\n\nThe lyrics so far:\n{sheet}Write {count} new lines to replace this {}:\n{}\n\nMake them \
         better and clearly different.",
        request(&song.prompt, ""),
        song.title,
        role.name(),
        song.sections[index].lyrics.join("\n")
    );
    let v = chat(ask, WORDS, &user, &schema, 1.0, seed)?;
    let lines = read_lines(&v["lines"]);
    if lines.is_empty() { Err("The model didn't write any lines. Try again.".into()) } else { Ok(lines) }
}

// ---------------------------------------------------------------- several to choose from

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Tune,
    Words,
    Pattern,
}

/// Small models asked for the same thing three times give much the same
/// answer three times, so each idea gets a direction of its own.
fn direction(kind: Kind, n: usize) -> &'static str {
    let all: [&str; 6] = match kind {
        Kind::Tune => [
            "Start low and climb to the highest note near the end.",
            "Open on a high note and fall in steps.",
            "Hammer one note, then leap away from it.",
            "Rock back and forth between two notes, then break the pattern.",
            "Make an arch: up to the middle, then back down.",
            "Use wide jumps, like a siren.",
        ],
        Kind::Words => [
            "Build it around one odd object.",
            "Talk straight to someone. Say you.",
            "Make it funny.",
            "Make it a dare or a threat.",
            "Describe a place at night.",
            "Make it sad and very simple.",
        ],
        Kind::Pattern => [
            "Leave lots of space. Few notes, big gaps.",
            "Make it busy and driving.",
            "Put most hits off the beat.",
            "Make it dark and heavy, with low notes.",
            "Make it bouncy and bright.",
            "Make it feel half as fast, with the snare only on step 9.",
        ],
    };
    all[n % all.len()]
}

/// One alternative for a section: the song with only that part replaced.
/// `earlier` holds the ideas already made, so this one can steer clear.
pub fn idea(ask: &mut Ask, song: &Song, index: usize, kind: Kind, earlier: &[Song], seed: u64) -> Result<Song, String> {
    let role = song.sections[index].role;
    let way = direction(kind, (seed % 6) as usize + earlier.len());
    if kind == Kind::Words {
        let used: String = earlier.iter().map(|s| format!("{}\n\n", s.sections[index].lyrics.join("\n"))).collect();
        let mut from = song.clone();
        from.prompt = format!("{}\nDirection for this one: {way}", song.prompt);
        if !used.is_empty() {
            from.prompt += &format!("\nAlready written, so don't repeat any of it:\n{used}");
        }
        let lines = rewrite_section(ask, &from, index, seed + earlier.len() as u64)?;
        let mut s = song.clone();
        s.set_lyrics(index, lines);
        s.sanitize();
        return Ok(s);
    }
    let place = if song.sections[index].own.is_some() { Place::Sections(vec![index]) } else { Place::Shared(role.part()) };
    let fields: Vec<&'static str> = FIELDS
        .iter()
        .filter(|(f, lane)| !song.locks[*lane] && (kind == Kind::Pattern || f.starts_with("melody")))
        .map(|f| f.0)
        .collect();
    if fields.is_empty() {
        return Err("That part is locked. Unlock it to get ideas.".into());
    }
    let name = role.name().to_string();
    let plan = Plan { places: vec![(name.clone(), place.clone())], fields: fields.clone(), ..Plan::default() };
    let schema = json!({"type": "object", "properties": {"patterns": object([(name.clone(), pattern_schema(&fields))].into_iter().collect())},
                        "required": ["patterns"], "additionalProperties": false});
    let taken: String = std::iter::once(song).chain(earlier).map(|s| format!("{}\n", s.current(&place, &fields))).collect();
    let chords = &song.part_of(index).chords;
    let user = format!(
        "{}\nTitle: {}\nThe song is {} bpm in {} {}. This is for the {name}, over the chords {chords:?}.\nWords:\n{}\n\n\
         These versions exist already:\n{taken}\nWrite a new version that is clearly different from all of them. {way}",
        request(&song.prompt, ""),
        song.title,
        song.bpm,
        song.key,
        song.scale,
        song.sections[index].lyrics.join("\n"),
    );
    let mut best = None;
    for turn in 0..2u64 {
        let mut reply = chat(ask, CHANGE, &user, &schema, 1.0, seed + earlier.len() as u64 * 10 + turn)?;
        refuse_silence("", &mut reply);
        let mut s = song.clone();
        s.apply(&plan, &reply);
        let p = s.part_of(index);
        let notes: std::collections::BTreeSet<i32> = p.melody.iter().copied().collect();
        let flat = !song.locks[0] && notes.len() < 3;
        let same = std::iter::once(song).chain(earlier).any(|e| e.part_of(index) == p);
        best = Some(s);
        if !flat && !same {
            break; // otherwise one more try
        }
    }
    Ok(best.expect("tried at least once"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_json_from_messy_replies() {
        assert_eq!(extract("<think>{no}</think> ```json\n{\"a\": 1}\n```").unwrap()["a"], 1);
        assert_eq!(extract("{\"a\": [\"one\", \"tw").unwrap()["a"][1], "tw");
        assert_eq!(extract("{\"a\": [1, 2, ").unwrap()["a"][1], 2);
        assert!(extract("sorry, no").is_none());
    }

    #[test]
    fn bad_band_becomes_playable() {
        let v = json!({"title": "  ", "bpm": 9000, "key": "H", "verse": {"kick": "", "chords": [99], "melody": []}});
        let s = read_band(&v, &Song::default());
        assert_eq!((s.bpm, s.key.as_str(), s.title.as_str()), (220, "A", "Untitled"));
        assert_eq!(s.parts[0].chords, vec![7, 7, 7, 7]);
        assert!(s.parts[0].kick.contains('x') && s.sections.iter().any(|x| x.role == Role::Chorus));
    }

    #[test]
    fn addresses_are_forgiving() {
        assert_eq!(base("localhost:8080/v1/"), "http://localhost:8080");
    }
}
