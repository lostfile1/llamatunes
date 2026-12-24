//! The window.

use crate::arrange::{root_above, Drum};
use crate::edit::{self, Plan, Reach};
use crate::llm::{self, Kind, Ask, Server, Started};
use crate::player::Player;
use crate::song::*;
use crate::store::{self, Export, Settings};
use crate::synth::{self, Render, Taste, RATE};
use crate::fx;
use eframe::egui::{self, Align2, Color32, FontFamily, FontId, Key, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

// Dyed-wool colours on a dark ground: every lane is a thread.
const GROUND: Color32 = Color32::from_rgb(0x1f, 0x16, 0x24);
const PANEL: Color32 = Color32::from_rgb(0x2a, 0x1f, 0x31);
const RAISED: Color32 = Color32::from_rgb(0x3d, 0x2f, 0x47);
const WOOL: Color32 = Color32::from_rgb(0xf3, 0xea, 0xdc);
const FADED: Color32 = Color32::from_rgb(0xb5, 0xa4, 0xb6);
const HOT: Color32 = Color32::from_rgb(0xf0, 0x3e, 0x76);
const THREAD: [Color32; 5] = [
    HOT,
    Color32::from_rgb(0xf7, 0xa8, 0x2b),
    Color32::from_rgb(0x2f, 0xbf, 0xb0),
    Color32::from_rgb(0x9a, 0x86, 0xf2),
    Color32::from_rgb(0x9a, 0xcc, 0x4a),
];

const STYLES: [&str; 14] = [
    "glitchcore", "breakcore", "hyperpop", "digital hardcore", "jungle", "techno", "UK garage", "dubstep", "trap", "synthwave",
    "chiptune", "industrial", "lofi", "slow and sad",
];

pub fn fresh_seed() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64 >> 8).unwrap_or(1)
        & 0xFFFF_FFFF_FFFF
}

enum Msg {
    Found(Option<Server>),
    Progress(String),
    /// The music is written; the words are still to come.
    Band(Box<Song>),
    /// New music for the open song, and the lanes it must not replace.
    Music(Box<Song>, [bool; 5]),
    Edited(Box<Song>, Plan),
    Idea(Box<Song>),
    /// An idea's sound: which set of ideas, which one.
    IdeaReady(u64, usize, Arc<Render>),
    Words(Vec<Vec<String>>),
    SectionWords(usize, Vec<String>),
    Finished(Result<(), String>),
    Rendered(u64, Result<Arc<Render>, String>),
    Exported(Result<PathBuf, String>),
}

#[derive(Clone, Copy, PartialEq)]
enum Job {
    Whole,
    /// Everything that isn't locked.
    Music,
    /// One instrument.
    Lane(usize),
    Words,
    Section(usize),
    /// A typed request.
    Edit,
    /// Several versions of one section to choose from.
    Ideas(Kind, usize),
}

const IDEAS: usize = 3;

/// Versions of a section being auditioned. The first is how it was.
struct Ideas {
    id: u64,
    kind: Kind,
    section: usize,
    takes: Vec<(Song, Option<Arc<Render>>)>,
    pick: usize,
    was_looping: bool,
}

/// The parts of a song you can hear, so mixer moves don't count as edits.
fn sound(s: &Song) -> Song {
    Song { mix: Mix::default(), locks: [false; 5], title: String::new(), ..s.clone() }
}

/// An AI change that can still be taken back.
struct Review {
    before: Song,
    after: Song,
    text: String,
    /// Came from Glitchify, so pressing it again replaces this one.
    dice: bool,
}

struct App {
    settings: Settings,
    saved_settings: Settings,
    show_settings: bool,
    gguf_choices: Option<Vec<PathBuf>>,

    server: Option<Server>,
    started: Option<Started>,
    looking: bool,
    last_look: Option<Instant>,

    prompt: String,
    style: String,

    song: Song,
    path: Option<PathBuf>,
    library: Vec<(PathBuf, String)>,
    selected: usize,
    /// The song as last rendered; when `song` differs, a new render is due.
    settled: Song,
    changed: Option<Instant>,
    undo: Vec<Song>,
    /// What Undo took back.
    forward: Vec<Song>,
    /// While the mouse is down: what is being painted, and the last cell it
    /// touched, so quick strokes leave no holes.
    brush: Option<(char, usize)>,
    /// Chosen effect and sound for the two beat tracks.
    pens: [char; 2],
    /// A copied pattern.
    clip: Option<Part>,

    render: Option<Arc<Render>>,
    version: u64,
    rendering: bool,
    player: Player,
    looping: bool,
    play_when_ready: bool,

    job: Option<Job>,
    job_text: String,
    /// The music of a new song is done and its words are being written.
    on_words: bool,
    stop: Arc<AtomicBool>,
    /// Each job reports on its own line, so a stopped one can simply be hung up on.
    job_rx: Option<Receiver<Msg>>,
    /// Start the model once we know no server is running.
    autostart: bool,
    /// The section last scrolled to during playback.
    followed: Option<usize>,
    /// Just opened, so show it from the top.
    fresh: bool,

    request: String,
    reach: Reach,
    review: Option<Review>,
    ideas: Option<Ideas>,

    notice: Option<(String, bool, Instant)>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
}

pub fn run(open: Option<PathBuf>) -> Result<(), String> {
    let icon = egui::IconData { rgba: llama_icon(), width: 64, height: 64 };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("LlamaTunes")
            .with_app_id("llamatunes")
            .with_inner_size([1240.0, 820.0])
            .with_min_inner_size([1000.0, 640.0])
            .with_icon(icon),
        ..Default::default()
    };
    eframe::run_native("LlamaTunes", options, Box::new(|cc| {
        dress(&cc.egui_ctx);
        Ok(Box::new(App::new(open)))
    }))
    .map_err(|e| e.to_string())
}

fn title_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("title".into()))
}

fn dress(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let mut add = |name: &str, data: &'static [u8]| {
        fonts.font_data.insert(name.into(), Arc::new(egui::FontData::from_static(data)));
    };
    add("body", include_bytes!("../assets/AtkinsonHyperlegible.ttf"));
    add("bold", include_bytes!("../assets/AtkinsonHyperlegible-Bold.ttf"));
    add("title", include_bytes!("../assets/Jersey10.ttf"));
    fonts.families.get_mut(&FontFamily::Proportional).unwrap().insert(0, "body".into());
    let rest = fonts.families[&FontFamily::Proportional].clone();
    for n in ["bold", "title"] {
        let mut v = vec![n.to_string()];
        v.extend(rest.clone());
        fonts.families.insert(FontFamily::Name(n.into()), v);
    }
    ctx.set_fonts(fonts);
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|s| {
        s.text_styles = [
            (egui::TextStyle::Heading, title_font(26.0)),
            (egui::TextStyle::Body, FontId::proportional(14.5)),
            (egui::TextStyle::Button, FontId::proportional(14.5)),
            (egui::TextStyle::Small, FontId::proportional(12.5)),
            (egui::TextStyle::Monospace, FontId::monospace(13.0)),
        ]
        .into();
        s.spacing.item_spacing = Vec2::new(8.0, 7.0);
        s.spacing.button_padding = Vec2::new(10.0, 3.0);
        s.spacing.interact_size.y = 26.0;
        let v = &mut s.visuals;
        v.panel_fill = GROUND;
        v.window_fill = PANEL;
        v.window_stroke = Stroke::new(1.0_f32, RAISED);
        v.extreme_bg_color = Color32::from_rgb(0x17, 0x10, 0x1b);
        v.override_text_color = Some(WOOL);
        v.weak_text_color = Some(FADED);
        v.selection.bg_fill = Color32::from_rgb(0x96, 0x22, 0x4c);
        v.selection.stroke = Stroke::new(1.0_f32, WOOL);
        v.hyperlink_color = THREAD[2];
        v.slider_trailing_fill = true;
        let r = egui::CornerRadius::same(3);
        for (w, fill, line) in [
            (&mut v.widgets.noninteractive, PANEL, RAISED),
            (&mut v.widgets.inactive, RAISED, RAISED),
            (&mut v.widgets.hovered, Color32::from_rgb(0x55, 0x42, 0x62), FADED),
            (&mut v.widgets.active, Color32::from_rgb(0x6a, 0x54, 0x79), WOOL),
            (&mut v.widgets.open, Color32::from_rgb(0x55, 0x42, 0x62), FADED),
        ] {
            w.bg_fill = fill;
            w.weak_bg_fill = fill;
            w.bg_stroke = Stroke::new(1.0_f32, line);
            w.corner_radius = r;
            w.expansion = 0.0;
        }
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, WOOL);
        v.widgets.inactive.fg_stroke = Stroke::new(2.0_f32, WOOL);
    });
}

/// One llama, 16 pixels square. `#` wool, `o` face, `*` eye, `=` blanket.
const LLAMA: [&str; 16] = [
    "..........#.#...",
    "..........#.#...",
    "..........####..",
    "..........#*#oo.",
    "..........##ooo.",
    "..........###...",
    "..........###...",
    ".#........###...",
    ".############...",
    "..###====####...",
    "..###=**=####...",
    "..###====####...",
    "..###########...",
    "..#.#.....#.#...",
    "..#.#.....#.#...",
    "..#.#.....#.#...",
];

fn llama_colour(c: char) -> Option<Color32> {
    Some(match c {
        '#' => WOOL,
        'o' => Color32::from_rgb(0xc9, 0xb3, 0x9a),
        '*' => HOT,
        '=' => THREAD[2],
        _ => return None,
    })
}

fn llama_icon() -> Vec<u8> {
    let mut px = Vec::with_capacity(64 * 64 * 4);
    for y in 0..64 {
        for x in 0..64 {
            let c = LLAMA[y / 4].as_bytes()[x / 4] as char;
            px.extend(llama_colour(c).unwrap_or(GROUND).to_array());
        }
    }
    px
}

/// Chord name for a scale degree, such as "Fm" or "Db".
fn chord_name(song: &Song, degree: i32) -> String {
    let (r, t, f) = (song.degree(degree), song.degree(degree + 2), song.degree(degree + 4));
    let quality = match (t - r, f - r) {
        (4, 7) => "",
        (3, 7) => "m",
        (3, 6) => "dim",
        (4, 8) => "aug",
        _ => "?",
    };
    // keys that are written with flats rather than sharps
    let minorish = song.degree(3) == 3;
    let flats = song.key == "F" || (minorish && ["C", "D", "G"].contains(&song.key.as_str()));
    let names = if flats { ["C", "Db", "D", "Eb", "E", "F", "Gb", "G", "Ab", "A", "Bb", "B"] } else { KEYS };
    format!("{}{quality}", names[(song.root() + r).rem_euclid(12) as usize])
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// Pull readable text out of half-written JSON, to show while the model works.
fn preview(text: &str, words: bool) -> String {
    let parts: Vec<&str> = text.split('"').collect();
    if !words {
        let title = parts.iter().position(|p| *p == "title").and_then(|i| parts.get(i + 2)).unwrap_or(&"");
        // the form is filled in order, so the last part named is the one being written
        let at = PART_NAMES.iter().rev().find(|n| text.contains(&format!("\"{n}\":")));
        return match at {
            Some(n) if !title.is_empty() => format!("{title}\nNow the {n}"),
            _ => title.to_string(),
        };
    }
    let lines: Vec<&str> =
        parts.iter().skip(1).step_by(2).filter(|p| p.contains(' ')).copied().collect();
    lines[lines.len().saturating_sub(5)..].join("\n")
}

fn faint(text: &str) -> RichText {
    RichText::new(text).color(Color32::from_rgb(0x84, 0x74, 0x88))
}

/// A button that stays lit while it's on.
fn toggle(ui: &mut egui::Ui, on: bool, text: impl Into<egui::WidgetText>) -> egui::Response {
    let text: egui::WidgetText = text.into();
    ui.add(egui::Button::selectable(on, text).frame_when_inactive(true))
}

/// Things to do to one row of the grid.
fn row_tools(ui: &mut egui::Ui, pattern: &mut String, tuned: bool) {
    let c: Vec<char> = pattern.chars().collect();
    let n = c.len();
    let mut dice = crate::arrange::Rng(fresh_seed());
    let mut set = |ui: &mut egui::Ui, name: &str, tip: &str, make: &mut dyn FnMut() -> Vec<char>| {
        if ui.button(name).on_hover_text(tip).clicked() {
            *pattern = make().into_iter().collect();
        }
    };
    set(ui, "Shift left", "Move everything one step earlier", &mut || (0..n).map(|i| c[(i + 1) % n]).collect());
    set(ui, "Shift right", "Move everything one step later", &mut || (0..n).map(|i| c[(i + n - 1) % n]).collect());
    set(ui, "Reverse", "Play it back to front", &mut || c.iter().rev().copied().collect());
    set(ui, "Repeat first half", "Copy steps 1 to 8 over the rest", &mut || (0..n).map(|i| c[i % (n / 2)]).collect());
    set(ui, "Double time", "Squeeze it in twice", &mut || (0..n).map(|i| c[i * 2 % n]).collect());
    set(ui, "Mutate", "Change a few steps at random", &mut || {
        let mut v = c.clone();
        for _ in 0..3 {
            let i = dice.below(n);
            v[i] = if v[i] != '.' { '.' } else if tuned { ['1', '3', '5', '8'][dice.below(4)] } else { ['x', 'x', 'x', '2', '3'][dice.below(5)] };
        }
        v
    });
    set(ui, "Clear", "Silence this row", &mut || vec!['.'; n]);
}

fn choice(ui: &mut egui::Ui, id: &str, value: &mut String, options: &[&str], width: f32) {
    egui::ComboBox::from_id_salt(id).selected_text(capital(value)).width(width).truncate().height(500.0).show_ui(ui, |ui| {
        for o in options {
            ui.selectable_value(value, o.to_string(), capital(o));
        }
    });
}

impl App {
    fn new(open: Option<PathBuf>) -> App {
        let (tx, rx) = channel();
        let settings = Settings::load();
        let mut song = Song::demo();
        let mut path = None;
        let mut notice = None;
        let last = Some(PathBuf::from(&settings.last)).filter(|p| p.is_file());
        let latest = open.clone().or(last).or_else(|| store::songs().into_iter().next().map(|s| s.0));
        if let Some(p) = latest {
            match std::fs::read_to_string(&p).map_err(|e| e.to_string()).and_then(|t| Song::load(&t)) {
                Ok(s) => {
                    song = s;
                    path = Some(p);
                }
                Err(e) if open.is_some() => {
                    notice = Some((format!("Couldn't open {}: {e}", p.display()), true, Instant::now()))
                }
                Err(_) => {}
            }
        }
        let mut app = App {
            saved_settings: settings.clone(),
            settings,
            show_settings: false,
            gguf_choices: None,
            server: None,
            started: None,
            looking: false,
            last_look: None,
            prompt: String::new(),
            style: String::new(),
            settled: song.clone(),
            selected: song.sections.iter().position(|s| s.role.sings()).unwrap_or(0),
            song,
            path,
            library: store::songs(),
            changed: None,
            undo: Vec::new(),
            forward: Vec::new(),
            brush: None,
            pens: ['s', 'b'],
            clip: None,
            render: None,
            version: 0,
            rendering: false,
            player: Player::new(),
            looping: false,
            play_when_ready: false,
            job: None,
            job_text: String::new(),
            on_words: false,
            stop: Arc::default(),
            job_rx: None,
            autostart: false,
            followed: None,
            fresh: false,
            request: String::new(),
            reach: Reach::Text,
            review: None,
            ideas: None,
            notice,
            tx,
            rx,
        };
        if let Some(p) = app.player.problem.clone() {
            app.say(p, true);
        }
        app
    }

    fn say(&mut self, text: impl Into<String>, bad: bool) {
        self.notice = Some((text.into(), bad, Instant::now()));
    }

    // ------------------------------------------------------------ work

    fn look_for_server(&mut self, ctx: &egui::Context) {
        if self.looking {
            return;
        }
        self.looking = true;
        self.last_look = Some(Instant::now());
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        let (url, model) = (self.settings.server.clone(), self.settings.model.clone());
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Found(llm::find(&url, &model)));
            ctx.request_repaint();
        });
    }

    fn start_server(&mut self) {
        self.started = None; // stops the previous one
        let log = store::data_dir().join("llama-server.log");
        let _ = std::fs::create_dir_all(store::data_dir());
        match llm::start(&self.settings.llama_server, self.settings.gguf.as_ref(), log) {
            Ok((s, _)) => {
                self.started = Some(s);
                self.server = None;
                self.last_look = None;
                self.say("Loading the model. This can take a minute.", false);
            }
            Err(e) => self.say(e, true),
        }
    }

    /// Carry out what's typed in the request box.
    fn ask_change(&mut self, plan: Plan, ctx: &egui::Context) {
        if !plan.needs_model() {
            let before = self.song.clone();
            self.song.apply(&plan, &serde_json::Value::Null);
            self.review_from(before);
            self.request.clear();
            return;
        }
        self.begin_with(Job::Edit, plan, ctx);
    }

    /// Offer to keep or undo whatever just changed.
    fn review_from(&mut self, before: Song) {
        match edit::describe(&before, &self.song) {
            Some(text) => self.review = Some(Review { before, after: self.song.clone(), text, dice: false }),
            None => self.say("Nothing changed. Try again, or word it differently.", false),
        }
    }

    fn begin(&mut self, job: Job, ctx: &egui::Context) {
        self.begin_with(job, Plan::default(), ctx);
    }

    fn begin_with(&mut self, job: Job, plan: Plan, ctx: &egui::Context) {
        let Some(server) = self.server.clone() else {
            self.show_settings = true;
            return;
        };
        self.finish_ideas();
        if let Job::Ideas(kind, section) = job {
            self.ideas = Some(Ideas {
                id: fresh_seed(),
                kind,
                section,
                takes: vec![(self.song.clone(), self.render.clone().filter(|_| !self.rendering && self.song == self.settled))],
                pick: 0,
                was_looping: self.looping,
            });
        }
        self.job = Some(job);
        self.on_words = matches!(job, Job::Words | Job::Section(_));
        self.job_text.clear();
        self.review = None;
        self.stop = Arc::default();
        let (tx, rx) = channel();
        self.job_rx = Some(rx);
        let (ctx, stop) = (ctx.clone(), self.stop.clone());
        let old = self.song.clone();
        let prompt = if job == Job::Whole { self.prompt.clone() } else { old.prompt.clone() };
        let (style, length, seed) = (self.style.clone(), self.settings.length, fresh_seed());
        let request = self.request.clone();
        std::thread::spawn(move || {
            let send = |m: Msg| {
                let _ = tx.send(m);
                ctx.request_repaint();
            };
            // the window picks these up on its next regular redraw
            let mut progress = |t: &str| {
                let _ = tx.send(Msg::Progress(t.to_string()));
            };
            let mut ask = Ask { server: &server, stop: &stop, progress: &mut progress };
            let words = |s: Song| s.sections.into_iter().map(|x| x.lyrics).collect();
            let mut work = || -> Result<(), String> {
                match job {
                    Job::Whole => {
                        let mut s = llm::write_band(&mut ask, &prompt, &style, length, seed)?;
                        send(Msg::Band(Box::new(s.clone())));
                        llm::write_words(&mut ask, &mut s, &style, seed)?;
                        send(Msg::Words(words(s)));
                    }
                    Job::Music | Job::Lane(_) => {
                        let keep = match job {
                            Job::Lane(k) => std::array::from_fn(|i| i != k),
                            _ => old.locks,
                        };
                        let s = llm::rewrite_band(&mut ask, &old, keep, &style, seed)?;
                        send(Msg::Music(Box::new(s), keep));
                    }
                    Job::Edit => {
                        let s = llm::change(&mut ask, &old, &plan, &request, seed)?;
                        send(Msg::Edited(Box::new(s), plan.clone()));
                    }
                    Job::Words => {
                        let mut s = old.clone();
                        llm::write_words(&mut ask, &mut s, &style, seed)?;
                        send(Msg::Words(words(s)));
                    }
                    Job::Ideas(kind, i) => {
                        let mut made: Vec<Song> = Vec::new();
                        for _ in 0..IDEAS {
                            let s = llm::idea(&mut ask, &old, i, kind, &made, seed)?;
                            send(Msg::Idea(Box::new(s.clone())));
                            made.push(s);
                        }
                    }
                    Job::Section(i) => {
                        let lines = llm::rewrite_section(&mut ask, &old, i, seed)?;
                        send(Msg::SectionWords(i, lines));
                    }
                }
                Ok(())
            };
            let result = work();
            send(Msg::Finished(result));
        });
    }

    fn render_now(&mut self, ctx: &egui::Context) {
        self.version += 1;
        self.rendering = true;
        let (tx, ctx, version, song) = (self.tx.clone(), ctx.clone(), self.version, self.song.clone());
        let last = self.render.clone();
        std::thread::spawn(move || {
            let r = synth::render_from(&song, last.as_deref()).map(Arc::new);
            let _ = tx.send(Msg::Rendered(version, r));
            ctx.request_repaint();
        });
    }

    /// Switch to one of the ideas and play it, round and round.
    fn try_idea(&mut self, n: usize, ctx: &egui::Context) {
        let Some(ideas) = &mut self.ideas else { return };
        let Some((song, render)) = ideas.takes.get(n).cloned() else { return };
        ideas.pick = n;
        let section = ideas.section;
        let (mix, locks, title) = (self.song.mix.clone(), self.song.locks, self.song.title.clone());
        self.song = Song { mix, locks, title, ..song };
        // listening isn't editing: nothing goes on the undo list until one is kept
        self.settled = self.song.clone();
        self.changed = None;
        match render {
            Some(r) => {
                self.version += 1; // anything still rendering is out of date
                self.rendering = false;
                self.player.load(r.clone());
                self.render = Some(r);
            }
            None => self.render_now(ctx),
        }
        self.looping = true;
        self.seek_section(section, 0.0);
        self.player.play(true);
    }

    /// Settle on the idea that's playing. One step of Undo takes it back.
    fn finish_ideas(&mut self) {
        let Some(ideas) = self.ideas.take() else { return };
        if matches!(self.job, Some(Job::Ideas(..))) {
            self.hang_up();
        }
        self.looping = ideas.was_looping;
        let (before, _) = &ideas.takes[0];
        if sound(before) != sound(&self.settled) {
            if self.path.is_none() {
                self.path = Some(store::new_path(&self.song));
            }
            self.undo.push(before.clone());
            self.forward.clear();
            self.save();
        }
    }

    /// Stop the running job. The server may be busy for a while yet, but
    /// nobody has to wait for it.
    fn hang_up(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.job_rx = None;
        self.job = None;
    }

    fn open_song(&mut self, song: Song, path: Option<PathBuf>, ctx: &egui::Context) {
        self.finish_ideas();
        self.save();
        self.player.play(false);
        self.player.seek(0.0);
        self.selected = song.sections.iter().position(|s| s.role.sings()).unwrap_or(0);
        self.settled = song.clone();
        self.song = song;
        self.path = path;
        self.followed = None;
        self.fresh = true;
        self.review = None;
        self.undo.clear();
        self.forward.clear();
        self.changed = None;
        self.looping = false;
        self.render_now(ctx);
    }

    fn save(&mut self) {
        let Some(p) = &self.path else { return };
        if let Err(e) = store::save_song(p, &self.song) {
            self.say(e, true);
        }
        self.library = store::songs();
    }

    fn receive(&mut self, ctx: &egui::Context) {
        let mut inbox: Vec<Msg> = self.rx.try_iter().collect();
        if let Some(rx) = &self.job_rx {
            inbox.extend(rx.try_iter());
        }
        for m in inbox {
            match m {
                Msg::Found(s) => {
                    self.looking = false;
                    if let Some(s) = &s {
                        if self.server.is_none() {
                            self.say(format!("Connected to {}", s.short_name()), false);
                        }
                    }
                    self.server = s;
                    if std::mem::take(&mut self.autostart) && self.server.is_none() {
                        self.start_server();
                    }
                }
                Msg::Progress(t) => self.job_text = t,
                Msg::Music(new, keep) => {
                    let before = self.song.clone();
                    self.song.take_music(&new, keep);
                    self.review_from(before);
                }
                Msg::Edited(new, plan) => {
                    // take only what was asked for, so changes made meanwhile survive
                    let before = self.song.clone();
                    self.song.apply(&plan, &new.as_reply(&plan));
                    self.review_from(before);
                    self.request.clear();
                }
                Msg::Idea(song) => {
                    self.job_text.clear();
                    let Some(ideas) = &mut self.ideas else { continue };
                    ideas.takes.push((*song.clone(), None));
                    // make its sound right away, so switching between them is instant
                    let (id, n) = (ideas.id, ideas.takes.len() - 1);
                    let (tx, ctx, last) = (self.tx.clone(), ctx.clone(), self.render.clone());
                    std::thread::spawn(move || {
                        if let Ok(r) = synth::render_from(&song, last.as_deref()) {
                            let _ = tx.send(Msg::IdeaReady(id, n, Arc::new(r)));
                            ctx.request_repaint();
                        }
                    });
                }
                Msg::IdeaReady(id, n, r) => {
                    if let Some(i) = self.ideas.as_mut().filter(|i| i.id == id) {
                        i.takes[n].1 = Some(r);
                    }
                }
                Msg::Band(song) => {
                    self.job_text.clear();
                    let path = store::new_path(&song);
                    self.open_song(*song, Some(path), ctx);
                    self.save();
                    self.on_words = true;
                }
                Msg::Words(all) => {
                    let edited = self.song != self.settled;
                    let before = self.song.clone();
                    for (s, l) in self.song.sections.iter_mut().zip(all) {
                        if s.role.sings() {
                            s.lyrics = l;
                            s.glitches.clear(); // they were on words that are gone
                        }
                    }
                    if self.job == Some(Job::Whole) {
                        if self.style == "glitchcore" {
                            self.song.glitchify(fresh_seed());
                        }
                        // The song is only finished now, so this is when it plays, from the top.
                        // If someone is already listening to the music, leave them be.
                        if edited {
                            self.undo.push(self.settled.clone());
                        }
                        self.settled = self.song.clone();
                        self.changed = None;
                        self.save();
                        self.play_when_ready = !self.player.playing();
                        self.render_now(ctx);
                    } else {
                        self.review_from(before);
                    }
                }
                Msg::SectionWords(i, lines) => {
                    let before = self.song.clone();
                    self.song.set_lyrics(i, lines);
                    self.review_from(before);
                }
                Msg::Finished(r) => {
                    self.job = None;
                    self.job_rx = None;
                    if self.ideas.as_ref().is_some_and(|i| i.takes.len() < 2) {
                        self.ideas = None; // none arrived
                    }
                    if let Err(e) = r {
                        self.server = None; // look again, in case it went away
                        self.say(e, true);
                    }
                }
                Msg::Rendered(v, r) if v == self.version => {
                    self.rendering = false;
                    match r {
                        Ok(r) => {
                            self.player.load(r.clone());
                            self.render = Some(r);
                            if std::mem::take(&mut self.play_when_ready) && !self.player.playing() {
                                self.player.seek(0.0);
                                self.player.play(true);
                            }
                        }
                        Err(e) => self.say(format!("Couldn't make the sound: {e}"), true),
                    }
                }
                Msg::Rendered(..) => {}
                Msg::Exported(Ok(p)) => self.say(format!("Saved {}", p.display()), false),
                Msg::Exported(Err(e)) => self.say(e, true),
            }
        }
    }

    fn export(&mut self, what: Export, ctx: &egui::Context) {
        let Some(r) = self.render.clone() else { return };
        let (tx, ctx, song, dir) =
            (self.tx.clone(), ctx.clone(), self.song.clone(), self.settings.export_dir.clone());
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Exported(store::export(what, &dir, &song, &r)));
            ctx.request_repaint();
        });
    }

    fn seek_section(&self, index: usize, offset: f64) {
        if let Some(r) = &self.render {
            let bar = self.song.starts().get(index).copied().unwrap_or(0);
            self.player.seek((bar as f64 * 16.0 + offset) * r.step);
        }
    }

    fn step_now(&self) -> f64 {
        self.render.as_ref().map(|r| self.player.frame() / r.step).unwrap_or(0.0)
    }

    // ------------------------------------------------------------ pieces of the window

    fn header(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            // the llama nods along
            let px = 3.0;
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(16.0 * px), Sense::hover());
            let nod = self.player.playing() && self.step_now() % 4.0 < 1.3;
            for (y, row) in LLAMA.iter().enumerate() {
                for (x, c) in row.chars().enumerate() {
                    let dip = if nod && y < 7 && x > 8 { px } else { 0.0 };
                    if let Some(col) = llama_colour(c) {
                        let at = rect.min + Vec2::new(x as f32 * px, y as f32 * px + dip);
                        ui.painter().rect_filled(Rect::from_min_size(at, Vec2::splat(px)), 0.0, col);
                    }
                }
            }
            ui.label(RichText::new("LlamaTunes").font(title_font(40.0)));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (dot, text) = match (&self.server, &self.started) {
                    (Some(s), _) => (THREAD[4], s.short_name()),
                    (None, Some(_)) => (THREAD[1], "Loading model...".into()),
                    (None, None) => (THREAD[1], "Connect a model".into()),
                };
                let b = ui.button(format!("      {text}")).on_hover_text("Model settings");
                ui.painter().circle_filled(b.rect.left_center() + Vec2::new(16.0, 0.0), 5.0, dot);
                if b.clicked() {
                    self.show_settings = !self.show_settings;
                }
            });
        });
    }

    fn writer(&mut self, ui: &mut egui::Ui) {
        ui.add_space(4.0);
        ui.label(RichText::new("New song").heading());
        ui.add(
            egui::TextEdit::multiline(&mut self.prompt)
                .hint_text(faint("What's it about? How should it feel?"))
                .desired_rows(4)
                .desired_width(f32::INFINITY),
        );
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(5.0, 5.0);
            for s in STYLES {
                let on = self.style == s;
                if toggle(ui, on, RichText::new(capital(s)).small()).clicked() {
                    self.style = if on { String::new() } else { s.to_string() };
                }
            }
        });
        ui.horizontal(|ui| {
            for (i, (name, _)) in FORMS.iter().enumerate() {
                if toggle(ui, self.settings.length == i, capital(name)).clicked() {
                    self.settings.length = i;
                }
            }
        });
        let ctx = ui.ctx().clone();
        if let Some(job) = self.job {
            let doing = match job {
                Job::Edit => "Changing it".into(),
                Job::Ideas(..) => format!("Writing idea {}", self.ideas.as_ref().map_or(1, |i| i.takes.len())),
                Job::Lane(k) => format!("New {}", LANES[k].to_lowercase()),
                _ if self.on_words => "Writing the words".into(),
                _ => "Writing the music".into(),
            };
            ui.horizontal(|ui| {
                // drawn slowly on purpose: the model needs the processor more than we do
                let dots = ui.input(|i| (i.time * 2.0) as usize % 4);
                ui.add_sized([150.0, 26.0], egui::Label::new(format!("{doing}{}", ".".repeat(dots))).halign(egui::Align::LEFT));
                if ui.button("Stop").clicked() {
                    self.hang_up();
                    if self.ideas.as_ref().is_some_and(|i| i.takes.len() < 2) {
                        self.ideas = None;
                    }
                    if job == Job::Whole && self.on_words {
                        self.say("Stopped. The music is ready; press New words for lyrics.", false);
                    }
                }
            });
            if job == Job::Whole && self.on_words {
                ui.label(RichText::new("It plays when the words are in. Press Play to hear the music now.").small().color(FADED));
            }
            let shown = if job == Job::Edit || matches!(job, Job::Ideas(k, _) if k != Kind::Words) { String::new() } else { preview(&self.job_text, self.on_words || matches!(job, Job::Ideas(..))) };
            if !shown.is_empty() {
                ui.label(RichText::new(shown).color(FADED).italics());
            }
        } else {
            let ready = self.server.is_some();
            let label = if ready { "Write the song" } else { "Connect a model to write" };
            let b = egui::Button::new(RichText::new(label).font(title_font(24.0)).color(Color32::WHITE))
                .fill(Color32::from_rgb(0xc2, 0x25, 0x59))
;
            if ui.add_sized([ui.available_width(), 40.0], b).clicked() {
                self.begin(Job::Whole, &ctx);
            }
        }
        ui.add_space(10.0);
        ui.label(RichText::new("Your songs").heading());
        egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
            let busy = self.job.is_some();
            let mut open: Option<Option<PathBuf>> = None;
            let mut remove = None;
            let mut copy = None;
            for (p, title) in &self.library {
                let current = self.path.as_ref() == Some(p);
                let r = ui
                    .add_enabled(!busy, egui::Button::selectable(current, title).truncate())
                    .on_hover_text("Click to open, right-click to duplicate or remove");
                if r.clicked() && !current {
                    open = Some(Some(p.clone()));
                }
                r.context_menu(|ui| {
                    if ui.button("Duplicate").clicked() {
                        copy = Some(p.clone());
                        ui.close();
                    }
                    if ui.button("Remove from the list").clicked() {
                        remove = Some(p.clone());
                        ui.close();
                    }
                });
            }
            let r = ui.add_enabled(!busy, egui::Button::selectable(self.path.is_none(), "Wool and Wire (built in)"));
            if r.clicked() && self.path.is_some() {
                open = Some(None);
            }
            if let Some(which) = open {
                match which {
                    None => self.open_song(Song::demo(), None, &ctx),
                    Some(p) => {
                        match std::fs::read_to_string(&p).map_err(|e| e.to_string()).and_then(|t| Song::load(&t)) {
                            Ok(s) => self.open_song(s, Some(p), &ctx),
                            Err(e) => self.say(format!("Couldn't open it: {e}"), true),
                        }
                    }
                }
            }
            if let Some(p) = copy {
                self.save(); // so the copy has the latest edits
                let made = std::fs::read_to_string(&p).map_err(|e| e.to_string()).and_then(|t| Song::load(&t)).and_then(|mut s| {
                    s.title = format!("{} copy", s.title).chars().take(60).collect();
                    let to = store::new_path(&s);
                    store::save_song(&to, &s).map(|_| (s, to))
                });
                match made {
                    Ok((s, to)) => {
                        self.open_song(s, Some(to), &ctx);
                        self.library = store::songs();
                    }
                    Err(e) => self.say(format!("Couldn't copy it: {e}"), true),
                }
            }
            if let Some(p) = remove {
                match store::remove_song(&p) {
                    Ok(()) => {
                        if self.path.as_ref() == Some(&p) {
                            self.path = None;
                            self.open_song(Song::demo(), None, &ctx);
                        }
                        self.library = store::songs();
                        self.say("Moved to the songs/removed folder", false);
                    }
                    Err(e) => self.say(e, true),
                }
            }
        });
    }

    /// Play one sound, unless the song is already playing.
    fn hear(&self, what: Taste) {
        if !self.player.playing() {
            self.player.taste(synth::taste(&self.song, what));
        }
    }

    /// Step back or forward through edits.
    fn travel(&mut self, back: bool, ctx: &egui::Context) {
        if self.job.is_some() {
            return;
        }
        self.finish_ideas();
        // an edit that hasn't settled yet counts as a step of its own
        if self.song != self.settled {
            self.forward.clear();
            self.undo.push(std::mem::replace(&mut self.settled, self.song.clone()));
        }
        let (from, to) = if back { (&mut self.undo, &mut self.forward) } else { (&mut self.forward, &mut self.undo) };
        let Some(s) = from.pop() else { return };
        to.push(std::mem::replace(&mut self.song, s.clone()));
        self.review = None;
        self.settled = s;
        self.changed = None;
        self.save();
        self.render_now(ctx);
    }

    fn mixer(&mut self, ui: &mut egui::Ui) {
        ui.add_space(4.0);
        ui.label(RichText::new("Mix").heading());
        let labels = [None, Some(KITS), Some(BASSES), Some(CHORDS), Some(LEADS)];
        let mut redo = None;
        let mut hear = None;
        for lane in 0..5 {
            ui.horizontal(|ui| {
                ui.label(RichText::new(LANES[lane]).color(THREAD[lane]).strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().button_padding.x = 5.0;
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let can = self.job.is_none() && self.server.is_some() && !self.song.locks[lane];
                    let what = LANES[lane].to_lowercase();
                    if ui
                        .add_enabled(can, egui::Button::new(RichText::new("New").small()))
                        .on_hover_text(if lane == 0 { "Have the AI write a new tune. The words stay.".into() } else { format!("Have the AI write new {what}. Everything else stays.") })
                        .on_disabled_hover_text(if self.song.locks[lane] { "Unlock it first" } else { "Needs a connected model that isn't busy" })
                        .clicked()
                    {
                        redo = Some(lane);
                    }
                    let lock = &mut self.song.locks[lane];
                    if ui
                        .add_enabled_ui(self.job.is_none(), |ui| toggle(ui, *lock, RichText::new("Lock").small()))
                        .inner
                        .on_hover_text("Keep the AI from changing this. You still can.")
                        .clicked()
                    {
                        *lock = !*lock;
                    }
                    let m = &mut self.song.mix;
                    for (name, on) in [("Solo", &mut m.solo[lane]), ("Mute", &mut m.mute[lane])] {
                        if toggle(ui, *on, RichText::new(name).small()).clicked() {
                            *on = !*on;
                        }
                    }
                });
            });
            ui.horizontal(|ui| {
                let s = &mut self.song.sounds;
                let value = match lane {
                    0 => &mut self.song.vocal.voice,
                    1 => &mut s.drums,
                    2 => &mut s.bass,
                    3 => &mut s.chords,
                    _ => &mut s.lead,
                };
                let was = value.clone();
                choice(ui, LANES[lane], value, labels[lane].unwrap_or(VOICES), 102.0);
                if *value != was {
                    // hear what you picked
                    let bass = root_above(&self.song, 40);
                    hear = match lane {
                        1 => Some(Taste::Kit),
                        2 => Some(Taste::Bass(bass)),
                        3 => Some(Taste::Chord(1)),
                        4 => Some(Taste::Lead(bass + 24)),
                        _ => None,
                    };
                }
                ui.spacing_mut().slider_width = ui.available_width() - 4.0;
                ui.visuals_mut().selection.bg_fill = THREAD[lane].gamma_multiply(0.75);
                ui.add(egui::Slider::new(&mut self.song.mix.volume[lane], 0.0..=1.5).show_value(false))
                    .on_hover_text("Volume. Double-click to reset.")
                    .double_clicked()
                    .then(|| self.song.mix.volume[lane] = 1.0);
            });
            let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 3.0), Sense::hover());
            ui.painter().rect_filled(r, 0.0, PANEL);
            let peak = (self.player.peak(lane) * 1.6).min(1.0);
            ui.painter().rect_filled(Rect::from_min_size(r.min, Vec2::new(r.width() * peak, 3.0)), 0.0, THREAD[lane]);
        }
        if let Some(t) = hear {
            self.hear(t);
        }
        if let Some(k) = redo {
            let ctx = ui.ctx().clone();
            self.begin(Job::Lane(k), &ctx);
        }
        ui.add_space(8.0);
        ui.label(RichText::new("Zack").heading());
        let v = &mut self.song.vocal;
        egui::Grid::new("zack").num_columns(2).spacing([10.0, 7.0]).show(ui, |ui| {
            ui.label("Delivery");
            choice(ui, "delivery", &mut v.delivery, DELIVERIES, 110.0);
            ui.end_row();
            ui.label("Octave");
            ui.horizontal(|ui| {
                ui.spacing_mut().button_padding.x = 7.0;
                for o in -1..=1 {
                    if toggle(ui, v.octave == o, ["Low", "Mid", "High"][(o + 1) as usize]).clicked() {
                        v.octave = o;
                    }
                }
            });
            ui.end_row();
            ui.label("Crunch").on_hover_text("Zack's bit depth. Fewer bits, more crunch.");
            ui.spacing_mut().slider_width = 70.0;
            ui.add(egui::Slider::new(&mut v.bits, 1..=16).suffix(" bit"));
            ui.end_row();
            ui.label("Dirt").on_hover_text("Distortion on the drums and bass");
            ui.add(egui::Slider::new(&mut self.song.sounds.grit, 0..=10));
            ui.end_row();
        });
        ui.checkbox(&mut v.harmony, "Stack harmonies in the chorus");
        ui.checkbox(&mut v.stutter, "Stutter the last word");
    }

    /// The song as cloth: one panel per section, one thread per note.
    fn cloth(&mut self, ui: &mut egui::Ui) {
        const GAP: f32 = 10.0;
        const HEAD: f32 = 20.0;
        const VOX: f32 = 24.0;
        const ROWS: [f32; 5] = [VOX, 18.0, 9.0, 11.0, 12.0];
        let height = HEAD + ROWS.iter().sum::<f32>() + 4.0 * 2.0 + 6.0;
        let avail = ui.available_width();
        let now = self.step_now();
        let render = self.render.clone();
        let starts = self.song.starts();

        // lay the panels out, wrapping like text
        let lay = |per_row: f32| {
            let full = (avail - GAP * (per_row - 1.0)) / per_row;
            let (mut x, mut y) = (0.0f32, 0.0f32);
            let mut rects = Vec::new();
            for s in &self.song.sections {
                let w = if s.bars() <= 4 { (full - GAP) / 2.0 } else { full };
                if x + w > avail + 1.0 {
                    x = 0.0;
                    y += height + GAP;
                }
                rects.push(Rect::from_min_size(Pos2::new(x, y), Vec2::new(w, height)));
                x += w + GAP;
            }
            (rects, y + height)
        };
        // longer songs get narrower panels, to stay within two rows if they can
        let (wide, narrow) = ((avail / 205.0).floor().max(2.0) as usize, (avail / 140.0).floor().max(2.0) as usize);
        let two = 2.0 * height + GAP + 1.0;
        let (rects, tall) = (wide..=narrow.max(wide)).map(|n| lay(n as f32)).find(|l| l.1 <= two).unwrap_or_else(|| lay(narrow as f32));
        let (area, _) = ui.allocate_exact_size(Vec2::new(avail, tall), Sense::hover());
        for (i, r) in rects.into_iter().enumerate() {
            let r = r.translate(area.min.to_vec2());
            let resp = ui.interact(r, ui.id().with(("panel", i)), Sense::click());
            let steps = self.song.sections[i].bars() * STEPS;
            let from = starts[i] * STEPS;
            let cloth = Rect::from_min_max(r.min + Vec2::new(5.0, HEAD), r.max - Vec2::new(5.0, 5.0));
            let cell = cloth.width() / steps as f32;
            if resp.clicked() {
                self.selected = i;
                if let Some(p) = resp.interact_pointer_pos() {
                    // clicks land on the nearest beat
                    let step = ((p.x - cloth.left()) / cell).clamp(0.0, steps as f32 - 1.0);
                    self.seek_section(i, (step as f64 / 4.0).floor() * 4.0);
                }
            }
            let p = ui.painter();
            let chosen = self.selected == i;
            p.rect_filled(r, 3.0, if chosen { RAISED } else { PANEL });
            let line = if chosen { WOOL } else if resp.hovered() { FADED } else { RAISED };
            p.rect_stroke(r, 3.0, Stroke::new(if chosen { 1.5_f32 } else { 1.0_f32 }, line), egui::StrokeKind::Inside);
            p.text(r.min + Vec2::new(7.0, 1.0), Align2::LEFT_TOP, capital(self.song.sections[i].role.name()), title_font(18.0), WOOL);
            if self.song.sections[i].own.is_some() {
                p.text(r.right_top() + Vec2::new(-7.0, 3.0), Align2::RIGHT_TOP, "own pattern", FontId::proportional(11.5), FADED);
            }
            p.rect_filled(cloth, 0.0, GROUND);
            // where the glitch track and the sound effects strike
            for (track, y, c) in [(&self.song.sections[i].beats, -5.0, THREAD[0]), (&self.song.sections[i].sounds, -3.0, THREAD[1])] {
                for (b, _) in track.chars().enumerate().filter(|(_, c)| *c != '.') {
                    let at = Pos2::new(cloth.left() + (b * 4) as f32 * cell, cloth.top() + y);
                    p.rect_filled(Rect::from_min_size(at, Vec2::new((4.0 * cell - 1.0).max(1.0), 2.0)), 0.0, c);
                }
            }
            for bar in 1..steps / STEPS {
                let bx = cloth.left() + (bar * STEPS) as f32 * cell;
                p.vline(bx, cloth.y_range(), Stroke::new(1.0_f32, PANEL));
            }
            // only draw notes that belong to the song as it is now
            if let Some(r) = render.as_ref().filter(|r| r.score.steps == self.song.bars() * STEPS) {
                let sc = &r.score;
                let gains: [f32; 5] = std::array::from_fn(|k| self.song.mix.gain(k));
                let tint = |lane: usize| if gains[lane] > 0.0 { THREAD[lane] } else { THREAD[lane].gamma_multiply(0.25) };
                let block = |at: usize, len: f32, top: f32, h: f32, c: Color32| {
                    let x = cloth.left() + (at - from) as f32 * cell;
                    let w = (len * cell - 0.6).max(1.0).min(cloth.right() - x);
                    p.rect_filled(Rect::from_min_size(Pos2::new(x, top), Vec2::new(w, h)), 0.0, c);
                };
                let inside = |at: usize| at >= from && at < from + steps;
                let mut top = cloth.top();
                // vocals and lead are little piano rolls
                let roll = |top: f32, h: f32, t: f32, midi: i32, lo: i32, hi: i32| {
                    let f = (midi - lo) as f32 / (hi - lo).max(1) as f32;
                    top + (h - t) * (1.0 - f)
                };
                let syl: Vec<_> = sc.vocals.iter().flat_map(|l| &l.syllables).collect();
                let lo = syl.iter().map(|s| s.midi).min().unwrap_or(0);
                let hi = syl.iter().map(|s| s.midi).max().unwrap_or(1);
                for s in syl.iter().filter(|s| inside(s.at)) {
                    let sung_now = self.player.playing() && now >= s.at as f64 && now < (s.at + s.len) as f64;
                    let odd = sc.vocals.iter().flat_map(|l| &l.glitches).any(|g| s.at >= g.at && s.at < g.at + g.len);
                    let c = if sung_now { WOOL } else if odd && gains[0] > 0.0 { Color32::from_rgb(0xff, 0xb8, 0xd0) } else { tint(0) };
                    block(s.at, s.len as f32, roll(top, VOX, 5.0, s.midi, lo, hi), 5.0, c);
                }
                top += ROWS[0] + 2.0;
                for h in sc.drums.iter().filter(|h| inside(h.at)) {
                    let row = match h.drum {
                        Drum::Hat | Drum::OpenHat | Drum::Crash => 0.0,
                        Drum::Snare | Drum::Tom => 1.0,
                        Drum::Kick => 2.0,
                        Drum::Riser => continue,
                    };
                    block(h.at, 1.0, top + row * 6.0, 5.0, tint(1).gamma_multiply(0.45 + 0.55 * h.vel.min(1.0)));
                }
                top += ROWS[1] + 2.0;
                for n in sc.bass.iter().filter(|n| inside(n.at)) {
                    block(n.at, n.len as f32, top + 1.0, ROWS[2] - 2.0, tint(2).gamma_multiply(0.6 + 0.4 * ((n.midi % 12) as f32 / 11.0)));
                }
                top += ROWS[2] + 2.0;
                for n in sc.chords.iter().filter(|n| inside(n.at)) {
                    let row = ((n.midi - 57).rem_euclid(12) / 4) as f32;
                    block(n.at, n.len as f32, top + row * 3.7, 3.0, tint(3).gamma_multiply(0.45 + 0.55 * n.vel));
                }
                top += ROWS[3] + 2.0;
                let lo = sc.lead.iter().map(|s| s.midi).min().unwrap_or(0);
                let hi = sc.lead.iter().map(|s| s.midi).max().unwrap_or(1);
                for n in sc.lead.iter().filter(|n| inside(n.at)) {
                    block(n.at, n.len as f32, roll(top, ROWS[4], 3.0, n.midi, lo, hi), 3.0, tint(4).gamma_multiply(0.5 + 0.5 * n.vel));
                }
            }
            if now >= from as f64 && now < (from + steps) as f64 {
                let x = cloth.left() + (now - from as f64) as f32 * cell;
                p.vline(x, cloth.y_range(), Stroke::new(2.0_f32, WOOL));
                // keep the part that's playing in view
                if self.player.playing() && self.followed != Some(i) {
                    self.followed = Some(i);
                    ui.scroll_to_rect(r, None);
                }
            }
        }
    }

    /// Type a change in plain words; keep it or put it back.
    fn request_bar(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        // once the song moves on, "put back" would undo more than it says
        if self.review.as_ref().is_some_and(|r| sound(&r.after) != sound(&self.song)) {
            self.review = None;
        }
        let mut plan = edit::plan(&self.request, &self.song, self.selected, self.reach);
        ui.add_enabled_ui(self.job.is_none(), |ui| {
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let ready = plan.as_ref().is_ok_and(|p| !p.needs_model() || self.server.is_some());
                    let why = if self.server.is_none() { "Connect a model first" } else { "Say what to change first" };
                    let mut go = ui.add_enabled(ready, egui::Button::new("Change it")).on_disabled_hover_text(why).clicked();
                    let names = [(Reach::Text, "Where I say"), (Reach::Selected, "Selected section"), (Reach::Everything, "Whole song")];
                    let shown = names.iter().find(|n| n.0 == self.reach).map_or("", |n| n.1);
                    egui::ComboBox::from_id_salt("reach").selected_text(shown).width(130.0).show_ui(ui, |ui| {
                        for (r, name) in names {
                            ui.selectable_value(&mut self.reach, r, name);
                        }
                    });
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut self.request)
                            .hint_text(faint("Ask for a change, like: busier drums in the chorus"))
                            .margin(egui::Margin::symmetric(8, 5))
                            .desired_width(ui.available_width()),
                    );
                    // typing and Enter can arrive together, so look at the text as it is now
                    if r.changed() {
                        plan = edit::plan(&self.request, &self.song, self.selected, self.reach);
                    }
                    let ready = plan.as_ref().is_ok_and(|p| !p.needs_model() || self.server.is_some());
                    go |= ready && r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    if let (true, Ok(p)) = (go, &plan) {
                        self.ask_change(p.clone(), &ctx);
                    }
                });
            });
        });
        // This strip is always the same height, so nothing below it moves
        // under the mouse when a message comes or goes.
        let (strip, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 32.0), Sense::hover());
        let ui = &mut ui.new_child(egui::UiBuilder::new().max_rect(strip));
        if self.ideas.is_some() {
            self.idea_strip(ui);
            return;
        }
        let mut answer = None;
        if let Some(r) = &self.review {
            egui::Frame::new().fill(PANEL).stroke(Stroke::new(1.0_f32, THREAD[4])).corner_radius(3).inner_margin(egui::Margin::symmetric(10, 3)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Put it back").clicked() {
                            answer = Some(false);
                        }
                        if ui.button("Keep").clicked() {
                            answer = Some(true);
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.add(egui::Label::new(&r.text).truncate()).on_hover_text(&r.text);
                        });
                    });
                });
            });
        }
        let showing = self.review.is_some();
        if let (Some(keep), Some(r)) = (answer, self.review.take_if(|_| answer.is_some())) {
            if !keep {
                let title = self.song.title.clone();
                let locks = self.song.locks;
                self.song = Song { title, locks, ..r.before };
            }
        }
        if !showing && self.job.is_none() && self.request.trim().is_empty() {
            let tips = "You can also type: 120 bpm, acid bass, louder drums, glitch the drop, new words about rain in verse 2";
            ui.add(egui::Label::new(RichText::new(tips).small().color(Color32::from_rgb(0x84, 0x74, 0x88))).truncate());
        }
        match &plan {
            _ if showing || self.job.is_some() || self.request.trim().is_empty() => {}
            Ok(p) => {
                let mut what: Vec<String> = p.fields.iter().map(|f| edit::field_name(f)).collect();
                what.extend(p.settings.iter().map(|s| match *s { "bpm" => "tempo".into(), "grit" => "dirt".into(), s => s.to_string() }));
                what.extend(p.sounds.iter().map(|k| format!("{} sound", LANES[*k].to_lowercase())));
                what.extend(p.direct.iter().map(|(n, v)| match n.as_str() {
                    "bpm" => format!("tempo ({v})"),
                    _ => format!("{n} ({})", v.as_str().unwrap_or("")),
                }));
                what.extend(p.volume.iter().map(|(k, _)| format!("{} volume", LANES[*k].to_lowercase())));
                if p.words {
                    what.push("words".into());
                }
                if let Some(e) = p.effects.first() {
                    what.push(format!("{} on {} word{}", e.3.name().to_lowercase(), p.effects.len(), if p.effects.len() == 1 { "" } else { "s" }));
                }
                if !p.sprinkle.is_empty() {
                    what.push("effects on a few words".into());
                }
                if !p.scatter.is_empty() {
                    what.push("glitch track".into());
                }
                if p.glitchify {
                    what.push("glitches, sound effects, drum rolls and vocal effects".into());
                }
                if !p.chop.is_empty() {
                    what.push("vocals into chops".into());
                }
                let text = format!("Can change: {}. Where: {}.", what.join(", "), p.place_text(&self.song));
                ui.add(egui::Label::new(RichText::new(&text).small().color(FADED)).truncate()).on_hover_text(&text);
            }
            Err(e) => {
                ui.label(RichText::new(e).small().color(THREAD[1]));
            }
        }
    }

    /// The ideas, side by side: click to hear one, then keep it.
    fn idea_strip(&mut self, ui: &mut egui::Ui) {
        let Some(ideas) = &self.ideas else { return };
        let ctx = ui.ctx().clone();
        let (kind, section, pick) = (ideas.kind, ideas.section, ideas.pick);
        let ready: Vec<bool> = (0..=IDEAS).map(|n| n == 0 || ideas.takes.get(n).is_some_and(|t| t.1.is_some())).collect();
        let role = self.song.sections.get(section).map_or("", |s| s.role.name());
        let what = match kind {
            Kind::Tune => "tune",
            Kind::Words => "words",
            Kind::Pattern => "pattern",
        };
        let (mut go, mut keep, mut more) = (None, false, false);
        egui::Frame::new().fill(PANEL).stroke(Stroke::new(1.0_f32, THREAD[4])).corner_radius(3).inner_margin(egui::Margin::symmetric(10, 2)).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                ui.label(format!("{} {what}", capital(role)));
                for (n, ready) in ready.iter().enumerate() {
                    let name = if n == 0 { "Original".to_string() } else { n.to_string() };
                    let b = egui::Button::selectable(pick == n, name).frame_when_inactive(true);
                    if ui.add_enabled(*ready, b).on_hover_text("Play this one").on_disabled_hover_text("Not written yet").clicked() {
                        go = Some(n);
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let label = if pick == 0 { "Keep original".to_string() } else { format!("Keep {pick}") };
                    keep = ui.button(label).clicked();
                    more = ui
                        .add_enabled(self.job.is_none() && self.server.is_some(), egui::Button::new("3 more"))
                        .on_hover_text("Keep this one for now, and write three more to compare it with")
                        .clicked();
                });
            });
        });
        if let Some(n) = go {
            self.try_idea(n, &ctx);
        }
        if keep {
            self.finish_ideas(); // and the song plays on from here
        } else if more {
            self.begin(Job::Ideas(kind, section), &ctx);
        }
    }

    fn section_editor(&mut self, ui: &mut egui::Ui) {
        if self.song.sections.is_empty() {
            ui.horizontal(|ui| {
                ui.label("This song has no sections.");
                self.add_section(ui);
            });
            return;
        }
        self.selected = self.selected.min(self.song.sections.len() - 1);
        let i = self.selected;
        let role = self.song.sections[i].role;
        let ctx = ui.ctx().clone();
        ui.horizontal(|ui| {
            ui.label(RichText::new(capital(role.name())).heading());
            let tight = ui.available_width() < 440.0;
            let mut bars = self.song.sections[i].bars();
            egui::ComboBox::from_id_salt("bars").selected_text(format!("{bars} bars")).width(76.0).show_ui(ui, |ui| {
                for n in LENGTHS {
                    ui.selectable_value(&mut bars, n, format!("{n} bars"));
                }
            });
            if bars != self.song.sections[i].bars() {
                self.song.sections[i].length = Some(bars);
                self.song.sanitize();
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                // new words are addressed to a section by its place, so hold still
                if self.job.is_some() {
                    ui.disable();
                }
                if ui.button("Delete").clicked() {
                    self.song.sections.remove(i);
                }
                if ui.button("Copy").on_hover_text("Add another one like this after it").clicked() {
                    let s = self.song.sections[i].clone();
                    self.song.sections.insert(i + 1, s);
                    self.selected = i + 1;
                }
                if ui.add_enabled(i + 1 < self.song.sections.len(), egui::Button::new(if tight { ">" } else { "Later" })).on_hover_text("Move it later in the song").clicked() {
                    self.song.sections.swap(i, i + 1);
                    self.selected = i + 1;
                }
                if ui.add_enabled(i > 0, egui::Button::new(if tight { "<" } else { "Earlier" })).on_hover_text("Move it earlier in the song").clicked() {
                    self.song.sections.swap(i, i - 1);
                    self.selected = i - 1;
                }
                self.add_section(ui);
            });
        });
        if i >= self.song.sections.len() || self.song.sections[i].role != role {
            return; // it just moved; draw it properly next frame
        }
        self.beat_tracks(ui, i);
        ui.add_space(4.0);
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            let mut text = self.song.sections[i].lyrics.join("\n");
            let hint = match role {
                Role::Drop => "Empty: Zack chops up the title.\nOr type words for him to sing.",
                _ if role.sings() => "Type words for Zack to sing, one line at a time.",
                _ => "No words here. Type some if you want them.",
            };
            let r = ui.add_enabled(
                self.job != Some(Job::Edit),
                egui::TextEdit::multiline(&mut text).hint_text(faint(hint)).desired_rows(6).desired_width(f32::INFINITY),
            );
            if r.changed() {
                self.song.set_lyrics(i, text.split('\n').map(str::to_string).collect());
            }
            ui.horizontal_wrapped(|ui| {
                let can = self.job.is_none() && self.server.is_some();
                let free = self.song.locks.contains(&false);
                let why = "Connect a model first";
                let sings = !self.song.sections[i].lyrics.iter().all(|l| l.trim().is_empty());
                if ui.add_enabled(can && sings, egui::Button::new("Rewrite these")).on_disabled_hover_text(why).clicked() {
                    self.begin(Job::Section(i), &ctx);
                }
                if ui.add_enabled(can, egui::Button::new("New words")).on_hover_text("Rewrite every lyric, keep the music").on_disabled_hover_text(why).clicked() {
                    self.begin(Job::Words, &ctx);
                }
                if ui.add_enabled(can && free, egui::Button::new("New music")).on_hover_text("Rewrite the music, keep every lyric and anything locked").on_disabled_hover_text(why).clicked() {
                    self.begin(Job::Music, &ctx);
                }
            });
            ui.horizontal(|ui| {
                let can = self.job.is_none() && self.server.is_some();
                let free = self.song.locks.contains(&false);
                let sings = self.song.sections[i].has_words();
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.label(RichText::new("Pick from 3:").color(FADED));
                for (kind, name, tip, ok) in [
                    (Kind::Tune, "Tunes", "The AI writes three tunes for this section. Listen, then keep the best.", sings && !self.song.locks[0]),
                    (Kind::Words, "Words", "The AI writes three sets of lyrics for this section", sings),
                    (Kind::Pattern, "Patterns", "Three versions of the beat, chords, bass, lead and tune. Locked lanes stay.", free),
                ] {
                    let why = if !can { "Needs a connected model that isn't busy" } else { "Locked, or there's nothing to sing here" };
                    if ui.add_enabled(can && ok, egui::Button::new(name)).on_hover_text(tip).on_disabled_hover_text(why).clicked() {
                        self.begin(Job::Ideas(kind, i), &ctx);
                    }
                }
            });
            if role == Role::Chorus {
                ui.label(RichText::new("All choruses share these words and their effects.").small().color(FADED));
            }
            self.glitch_words(ui, i);
            // a running request answers for the song as it was, so patterns hold still
            if matches!(self.job, Some(Job::Edit)) {
                cols[1].disable();
            }
            self.pattern(&mut cols[1], i);
        });
    }

    /// Click a word to mangle it, or chop the whole section up.
    fn glitch_words(&mut self, ui: &mut egui::Ui, i: usize) {
        let s = &self.song.sections[i];
        let (worded, chopped, drop) = (s.has_words(), s.is_chopped(), s.role == Role::Drop);
        if !worded && !drop {
            return;
        }
        if self.job == Some(Job::Edit) {
            ui.disable();
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Words").color(THREAD[0])).on_hover_text("Click a word below to give it effects");
            if worded {
                if toggle(ui, chopped, RichText::new("Chop it up").small())
                    .on_hover_text("Play the words like a sampler instead of singing them")
                    .clicked()
                {
                    self.song.sections[i].chopped = !chopped;
                }
            } else {
                ui.label(RichText::new("Zack chops up the title").small().color(FADED));
            }
            if chopped {
                if ui.button(RichText::new("New chop").small()).on_hover_text("Roll a different pattern").clicked() {
                    self.song.sections[i].chop = 1 + (fresh_seed() % 1_000_000) as u32;
                }
            } else {
                if ui.button(RichText::new("Surprise me").small()).on_hover_text("Throw effects at a few words").clicked() {
                    self.song.sprinkle(i, fresh_seed());
                }
                if !self.song.sections[i].glitches.is_empty() && ui.button(RichText::new("Clear").small()).clicked() {
                    self.song.with_same_words(i, |s| s.glitches.clear());
                }
            }
        });
        if chopped {
            return;
        }
        let lines = self.song.sections[i].lyrics.clone();
        let mut set = None;
        for (l, line) in lines.iter().enumerate() {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(4.0, 3.0);
                ui.spacing_mut().button_padding = Vec2::new(5.0, 1.0);
                ui.spacing_mut().interact_size.y = 20.0;
                for (w, word) in line.split_whitespace().enumerate() {
                    let fx = self.song.sections[i].fx(l, w).to_vec();
                    let mut b = egui::Button::new(RichText::new(word).small());
                    if !fx.is_empty() {
                        b = b.fill(Color32::from_rgb(0x96, 0x22, 0x4c));
                    }
                    let stay = egui::containers::menu::MenuConfig::new()
                        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
                    let (r, _) = egui::containers::menu::MenuButton::from_button(b).config(stay).ui(ui, |ui| {
                        for (c, name, what) in Chop::ALL {
                            let mut on = fx.contains(&c);
                            if ui.checkbox(&mut on, name).on_hover_text(what).changed() {
                                let mut fx = fx.clone();
                                if on { fx.push(c) } else { fx.retain(|x| *x != c) }
                                set = Some((l, w, fx));
                            }
                        }
                    });
                    if !fx.is_empty() {
                        r.on_hover_text(edit::list(&fx.iter().map(|f| f.name().to_string()).collect::<Vec<_>>()));
                    }
                }
            });
        }
        if let Some((l, w, fx)) = set {
            self.song.with_same_words(i, |s| s.set_fx(l, w, fx.clone()));
        }
    }

    fn add_section(&mut self, ui: &mut egui::Ui) {
        ui.menu_button("Add", |ui| {
            for role in Role::ALL {
                if ui.button(capital(role.name())).clicked() {
                    // a new chorus sings what the others do
                    let (lyrics, glitches) = self
                        .song
                        .sections
                        .iter()
                        .find(|s| role == Role::Chorus && s.role == role)
                        .map(|s| (s.lyrics.clone(), s.glitches.clone()))
                        .unwrap_or_default();
                    let at = (self.selected + 1).min(self.song.sections.len());
                    self.song.sections.insert(at, Section { lyrics, glitches, ..Section::new(role) });
                    self.selected = at;
                    ui.close();
                }
            }
        });
    }

    /// The one-bar loop, chords and melody behind this kind of section.
    fn pattern(&mut self, ui: &mut egui::Ui, index: usize) {
        let which = self.song.sections[index].role.part();
        let own = self.song.sections[index].own.is_some();
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            let shared = edit::place_label(&self.song, &edit::Place::Shared(which));
            if toggle(ui, !own, RichText::new("Shared").small())
                .on_hover_text(format!("Edits here change {shared} together.\nChoosing this drops the section's own pattern."))
                .clicked()
            {
                self.song.sections[index].own = None;
            }
            if toggle(ui, own, RichText::new("Just this one").small())
                .on_hover_text("Give this section its own pattern, so edits leave the others alone")
                .clicked()
                && !own
            {
                self.song.sections[index].own = Some(self.song.parts[which].clone());
            }
            if ui.button(RichText::new("Copy").small()).on_hover_text("Copy this pattern").clicked() {
                self.clip = Some(self.song.part_of(index).clone());
            }
            if ui
                .add_enabled(self.clip.is_some(), egui::Button::new(RichText::new("Paste").small()))
                .on_hover_text("Replace this pattern with the copied one")
                .on_disabled_hover_text("Copy a pattern first")
                .clicked()
            {
                if let Some(p) = self.clip.clone() {
                    match &mut self.song.sections[index].own {
                        Some(own) => *own = p,
                        None => self.song.parts[which] = p,
                    }
                }
            }
        });
        if !own {
            let shared = edit::place_label(&self.song, &edit::Place::Shared(which));
            ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.label(RichText::new(format!("Edits change {shared}.")).small().color(FADED));
            });
        }
        let own = self.song.sections[index].own.is_some();
        let names: Vec<String> = (1..=7).map(|d| chord_name(&self.song, d)).collect();
        let (bass_root, lead_root) = (root_above(&self.song, 28), root_above(&self.song, 60));
        let tuning: Vec<i32> = (0..=20).map(|d| self.song.degree(d)).collect();
        let mut hear: Option<Taste> = None;
        let mut brush = self.brush;
        let now = self.step_now();
        let playing_here = self.player.playing()
            && self
                .song
                .starts()
                .iter()
                .zip(&self.song.sections)
                .enumerate()
                .any(|(i, (b, s))| (if own { i == index } else { s.own.is_none() && s.role.part() == which }) && now >= (b * 16) as f64 && now < ((b + s.bars()) * 16) as f64);
        let Song { sections, parts, .. } = &mut self.song;
        let part = sections[index].own.as_mut().unwrap_or(&mut parts[which]);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            let (tag, _) = ui.allocate_exact_size(Vec2::new(43.0, 24.0), Sense::hover());
            ui.painter().text(tag.left_center(), Align2::LEFT_CENTER, "Chords", FontId::proportional(13.0), THREAD[3]);
            for (n, c) in part.chords.iter_mut().enumerate() {
                egui::ComboBox::from_id_salt(("chord", n))
                    .selected_text(&names[(*c - 1).clamp(0, 6) as usize])
                    .width(52.0)
                    .show_ui(ui, |ui| {
                        for (d, name) in names.iter().enumerate() {
                            if ui.selectable_value(c, d as i32 + 1, name).clicked() {
                                hear = Some(Taste::Chord(d as i32 + 1));
                            }
                        }
                    });
            }
        });
        const LABEL: f32 = 48.0;
        let cell = ((ui.available_width() - LABEL) / 16.0).clamp(12.0, 44.0);
        let rows: [(&str, usize, &mut String); 5] = [
            ("Hat", 1, &mut part.hat),
            ("Snare", 1, &mut part.snare),
            ("Kick", 1, &mut part.kick),
            ("Bass", 2, &mut part.bass),
            ("Lead", 4, &mut part.lead),
        ];
        ui.spacing_mut().item_spacing.y = 2.0;
        for (name, lane, pattern) in rows {
            let (r, resp) = ui.allocate_exact_size(Vec2::new(LABEL + cell * 16.0, 19.0), Sense::click_and_drag());
            let tuned = lane != 1;
            let p = ui.painter();
            let mut chars: Vec<char> = pattern.chars().collect();
            let hover = resp
                .hover_pos()
                .map(|h| ((h.x - r.left() - LABEL) / cell).floor())
                .filter(|s| (0.0..16.0).contains(s))
                .map(|s| s as usize);
            for (s, c) in chars.iter().enumerate() {
                let q = Rect::from_min_size(
                    Pos2::new(r.left() + LABEL + s as f32 * cell, r.top()),
                    Vec2::new(cell - 2.0, r.height()),
                );
                let on = *c != '.';
                let here = playing_here && (now as usize) % 16 == s;
                let fill = match (on, here) {
                    (true, true) => WOOL,
                    (true, false) => THREAD[lane],
                    (false, true) => Color32::from_rgb(0x6a, 0x54, 0x79),
                    (false, false) if s / 4 % 2 == 0 => RAISED,
                    _ => PANEL,
                };
                p.rect_filled(q, 2.0, fill);
                if hover == Some(s) {
                    p.rect_stroke(q, 2.0, Stroke::new(1.0_f32, WOOL), egui::StrokeKind::Inside);
                }
                if on && (tuned || *c != 'x') {
                    p.text(q.center(), Align2::CENTER_CENTER, c, FontId::proportional(12.5), GROUND);
                }
            }
            let (pressed, down, erase, shift) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_down(), i.pointer.secondary_down(), i.modifiers.shift));
            let mut touched = false;
            if let Some(s) = hover {
                let c = &mut chars[s];
                if erase && resp.contains_pointer() {
                    *c = '.';
                } else if !tuned && shift && pressed && resp.contains_pointer() {
                    // rolls: 2, 3 or 4 hits in one step
                    *c = match *c {
                        '2' => '3',
                        '3' => '4',
                        '4' => 'x',
                        _ => '2',
                    };
                    touched = true;
                } else if !tuned && !shift && pressed && resp.contains_pointer() {
                    // press sets, and dragging on paints the same thing
                    *c = if *c == '.' { 'x' } else { '.' };
                    brush = Some((*c, s));
                    touched = *c != '.';
                } else if !tuned && down && resp.is_pointer_button_down_on() {
                    if let Some((b, from)) = brush {
                        chars[from.min(s)..=from.max(s)].fill(b);
                        brush = Some((b, s));
                    }
                } else if tuned && resp.clicked() && shift {
                    *c = match *c {
                        '.' => '9',
                        '1' => '.',
                        d => (d as u8 - 1) as char,
                    };
                    touched = *c != '.';
                } else if tuned && resp.clicked() {
                    touched = *c != '9';
                    *c = match (*c, tuned) {
                        ('9', _) => '.',
                        ('.', _) => '1',
                        (d, _) => (d as u8 + 1) as char,
                    };
                }
                if touched {
                    let d = chars[s].to_digit(10).unwrap_or(1) as usize;
                    hear = Some(match name {
                        "Hat" => Taste::Drum(Drum::Hat),
                        "Snare" => Taste::Drum(Drum::Snare),
                        "Kick" => Taste::Drum(Drum::Kick),
                        "Bass" => Taste::Bass(bass_root + tuning[d]),
                        _ => Taste::Lead(lead_root + tuning[d]),
                    });
                }
                *pattern = chars.into_iter().collect();
            }
            // the name is a menu of things to do to the whole row
            let label = Rect::from_min_size(r.min, Vec2::new(LABEL - 4.0, r.height()));
            let tag = ui.interact(label, ui.id().with(("row", name)), Sense::click()).on_hover_text("Click for row tools");
            let ink = if tag.hovered() { WOOL } else { THREAD[lane] };
            ui.painter().text(label.left_center(), Align2::LEFT_CENTER, name, FontId::proportional(13.0), ink);
            egui::Popup::menu(&tag).show(|ui| row_tools(ui, pattern, tuned));
            resp.on_hover_text(if tuned {
                "Click to go up a note, Shift-click to go down. Right-click clears."
            } else {
                "Click or drag to paint. Shift-click for a roll of 2, 3 or 4. Right-click clears."
            });
        }
        // the tune Zack follows
        ui.add_space(3.0);
        let h = 40.0;
        for second in [false, true] {
            let (r, resp) = ui.allocate_exact_size(Vec2::new(LABEL + cell * 16.0, h), Sense::click_and_drag());
            let label = Rect::from_min_size(r.min, Vec2::new(LABEL - 4.0, h));
            let grid = Rect::from_min_max(Pos2::new(r.left() + LABEL, r.top()), r.max);
            if second && part.melody2.is_empty() {
                ui.painter().text(label.left_center(), Align2::LEFT_CENTER, "Tune 2", FontId::proportional(13.0), FADED);
                ui.painter().rect_stroke(grid, 2.0, Stroke::new(1.0_f32, RAISED), egui::StrokeKind::Inside);
                let ink = if resp.hovered() { WOOL } else { FADED };
                ui.painter().text(grid.center(), Align2::CENTER_CENTER, "Add a tune for every other line", FontId::proportional(12.5), ink);
                if resp.clicked() {
                    // a starting point that answers the first: backwards, and home at the end
                    part.melody2 = part.melody.iter().rev().copied().collect();
                    if let Some(end) = part.melody2.last_mut() {
                        *end = 1;
                    }
                }
                continue;
            }
            let name = if second { "Tune 2" } else { "Tune" };
            let tag = ui.interact(label, ui.id().with(("tune", second)), Sense::click()).on_hover_text("Click for tune tools");
            let ink = if tag.hovered() { WOOL } else { THREAD[0] };
            ui.painter().text(label.left_center(), Align2::LEFT_CENTER, name, FontId::proportional(13.0), ink);
            let other = if second { part.melody.clone() } else { part.melody2.clone() };
            let tune = if second { &mut part.melody2 } else { &mut part.melody };
            let n = tune.len();
            let w = grid.width() / n as f32;
            for (k, d) in tune.iter().enumerate() {
                let x = grid.left() + k as f32 * w;
                let p = ui.painter();
                p.rect_filled(Rect::from_min_size(Pos2::new(x, r.top()), Vec2::new(w - 2.0, h)), 2.0, PANEL);
                let f = ((*d - 1).clamp(0, 8)) as f32 / 8.0;
                p.rect_filled(Rect::from_min_size(Pos2::new(x, r.top() + (h - 5.0) * (1.0 - f)), Vec2::new(w - 2.0, 5.0)), 1.0, THREAD[0]);
            }
            if resp.dragged() || resp.clicked() {
                if let Some(q) = resp.interact_pointer_pos() {
                    let k = ((q.x - grid.left()) / w).floor();
                    if k >= 0.0 && (k as usize) < n {
                        tune[k as usize] = (9.0 - ((q.y - r.top()) / h * 9.0).floor()).clamp(1.0, 9.0) as i32;
                    }
                }
            }
            egui::Popup::menu(&tag).show(|ui| {
                if ui.button("Upside down").clicked() {
                    let (lo, hi) = (tune.iter().min().copied().unwrap_or(1), tune.iter().max().copied().unwrap_or(9));
                    tune.iter_mut().for_each(|d| *d = lo + hi - *d);
                }
                if ui.button("Backwards").clicked() {
                    tune.reverse();
                }
                if ui.button("Higher").clicked() {
                    tune.iter_mut().for_each(|d| *d = (*d + 1).min(9));
                }
                if ui.button("Lower").clicked() {
                    tune.iter_mut().for_each(|d| *d = (*d - 1).max(1));
                }
                if !other.is_empty() && ui.button("Copy the other one").clicked() {
                    *tune = other.clone();
                }
                if second && ui.button("Remove").clicked() {
                    tune.clear();
                }
            });
            resp.on_hover_text(match (second, other.is_empty()) {
                (true, _) => "Zack sings this on every second line. Drag to redraw it.",
                (false, true) => "The shape Zack sings on each line. Drag to redraw it.",
                (false, false) => "Zack sings this on lines 1, 3, 5... Drag to redraw it.",
            });
        }
        self.brush = brush.filter(|_| ui.input(|i| i.pointer.primary_down()));
        if let Some(t) = hear {
            self.hear(t);
        }
    }

    /// The two rows of beats over a section: effects on the whole mix, and
    /// one-shot sounds.
    fn beat_tracks(&mut self, ui: &mut egui::Ui, i: usize) {
        let n = self.song.sections[i].bars() * 4;
        let now = self.step_now() - (self.song.starts()[i] * 16) as f64;
        let playing = self.player.playing();
        let mut hear = None;
        let mut brush = self.brush;
        ui.spacing_mut().item_spacing.y = 4.0;
        for row in 0..2 {
            // (letter, name, tip)
            let all: Vec<(char, &str, &str)> =
                if row == 0 { fx::BEATS.iter().map(|b| (b.0, b.2, b.3)).collect() } else { fx::SOUNDS.to_vec() };
            let colour = THREAD[if row == 0 { 0 } else { 1 }];
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let (tag, _) = ui.allocate_exact_size(Vec2::new(44.0, 24.0), Sense::hover());
                ui.painter().text(tag.left_center(), Align2::LEFT_CENTER, ["Glitch", "Sounds"][row], FontId::proportional(13.0), colour);
                let pen = self.pens[row];
                let name = all.iter().find(|a| a.0 == pen).map_or("", |a| a.1);
                egui::ComboBox::from_id_salt(("pen", row)).selected_text(name).width(108.0).height(380.0).show_ui(ui, |ui| {
                    for (c, name, tip) in &all {
                        if ui.selectable_value(&mut self.pens[row], *c, *name).on_hover_text(*tip).clicked() && row == 1 {
                            hear = Some(Taste::Effect(*c));
                        }
                    }
                });
                let track = if row == 0 { &mut self.song.sections[i].beats } else { &mut self.song.sections[i].sounds };
                let mut cells: Vec<char> = track.chars().collect();
                cells.resize(n, '.');
                let w = (ui.available_width() - 2.0) / n as f32;
                let (r, resp) = ui.allocate_exact_size(Vec2::new(w * n as f32, 24.0), Sense::click_and_drag());
                let hover = resp
                    .hover_pos()
                    .map(|h| ((h.x - r.left()) / w).floor())
                    .filter(|b| (0.0..n as f32).contains(b))
                    .map(|b| b as usize);
                let p = ui.painter();
                for (b, c) in cells.iter().enumerate() {
                    // a wider gap between bars
                    let gap = if b % 4 == 3 { 3.0 } else { 1.5 };
                    let q = Rect::from_min_size(Pos2::new(r.left() + b as f32 * w, r.top()), Vec2::new((w - gap).max(2.0), 24.0));
                    let here = playing && now >= (b * 4) as f64 && now < (b * 4 + 4) as f64;
                    let fill = match (*c != '.', here) {
                        (true, true) => WOOL,
                        (true, false) => colour,
                        (false, true) => Color32::from_rgb(0x6a, 0x54, 0x79),
                        _ if b / 4 % 2 == 0 => RAISED,
                        _ => PANEL,
                    };
                    p.rect_filled(q, 2.0, fill);
                    if hover == Some(b) {
                        p.rect_stroke(q, 2.0, Stroke::new(1.0_f32, WOOL), egui::StrokeKind::Inside);
                    }
                    if *c != '.' && w > 9.0 {
                        let mark = all.iter().find(|a| a.0 == *c).map_or("", |a| &a.1[..if w > 13.0 { 2 } else { 1 }]);
                        p.text(q.center(), Align2::CENTER_CENTER, mark, FontId::proportional(if w > 17.0 { 11.5 } else { 10.0 }), GROUND);
                    }
                }
                let (pressed, down, erase) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_down(), i.pointer.secondary_down()));
                if let (Some(b), true) = (hover, resp.contains_pointer()) {
                    let old = cells[b];
                    if erase {
                        cells[b] = '.';
                    } else if pressed {
                        cells[b] = if old == pen { '.' } else { pen };
                        brush = Some((cells[b], b));
                        if row == 1 && cells[b] != '.' {
                            hear = Some(Taste::Effect(pen));
                        }
                    } else if down && resp.is_pointer_button_down_on() {
                        if let Some((c, from)) = brush {
                            cells[from.min(b)..=from.max(b)].fill(c);
                            brush = Some((c, b));
                        }
                    }
                    if erase || pressed || down {
                        *track = fit(&cells.iter().collect::<String>(), n, &all.iter().map(|a| a.0).collect::<String>());
                    }
                }
                let tip = match hover.map(|b| cells[b]).and_then(|c| all.iter().find(|a| a.0 == c)) {
                    Some((_, name, tip)) => format!("{name}: {tip}"),
                    None => "Click or drag to paint, one cell per beat. Right-click clears.".to_string(),
                };
                resp.on_hover_text(tip);
            });
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.add_space(50.0);
            if ui.button(RichText::new("Roll the dice").small()).on_hover_text("Random glitches for this section").clicked() {
                self.song.scatter(i, 0.6, fresh_seed());
            }
            let s = &mut self.song.sections[i];
            if ui.add_enabled(!s.beats.is_empty() || !s.sounds.is_empty(), egui::Button::new(RichText::new("Clear").small())).clicked() {
                s.beats.clear();
                s.sounds.clear();
            }
            if toggle(ui, !s.spare_vocals, RichText::new("Vocals too").small()).on_hover_text("Whether the glitch track hits Zack as well as the band").clicked() {
                s.spare_vocals = !s.spare_vocals;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let b = egui::Button::new(RichText::new(if ui.available_width() < 170.0 { "Glitchify it all" } else { "Glitchify the whole song" }).small()).fill(Color32::from_rgb(0xc2, 0x25, 0x59));
                if ui
                    .add_enabled(self.job.is_none(), b)
                    .on_hover_text("Glitches, sound effects, drum rolls and vocal effects everywhere.\nClick again for a different roll. Locked lanes keep their notes and words.")
                    .clicked()
                {
                    // rolling again starts from the song as it was, not on top of the last roll
                    let before = match self.review.take() {
                        Some(r) if r.dice => r.before, // it's only still here if nothing else changed
                        _ => self.song.clone(),
                    };
                    self.song = Song { mix: self.song.mix.clone(), locks: self.song.locks, ..before.clone() };
                    self.song.glitchify(fresh_seed());
                    self.review_from(before);
                    if let Some(r) = &mut self.review {
                        r.dice = true;
                        r.text = "Glitched the whole song. Press again for another roll.".into();
                    }
                }
            });
        });
        if self.brush != brush {
            self.brush = brush;
        }
        if let Some(t) = hear {
            self.hear(t);
        }
    }

    fn song_controls(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let free = self.job.is_none();
        if ui.add_enabled(!self.forward.is_empty() && free, egui::Button::new("Redo")).on_hover_text("Ctrl+Shift+Z").clicked() {
            self.travel(false, &ctx);
        }
        if ui.add_enabled(!self.undo.is_empty() && free, egui::Button::new("Undo")).on_hover_text("Ctrl+Z").clicked() {
            self.travel(true, &ctx);
        }
        let scales: Vec<&str> = SCALES.iter().map(|s| s.0).collect();
        choice(ui, "scale", &mut self.song.scale, &scales, 112.0);
        egui::ComboBox::from_id_salt("key").selected_text(&self.song.key).width(48.0).show_ui(ui, |ui| {
            for k in KEYS {
                ui.selectable_value(&mut self.song.key, k.to_string(), k);
            }
        });
        ui.add(egui::DragValue::new(&mut self.song.bpm).range(60..=220).suffix(" bpm").speed(0.5));
    }

    fn song_details(&mut self, ui: &mut egui::Ui) {
        // in a narrow window the title gets a line to itself
        let narrow = ui.available_width() < 600.0;
        ui.horizontal(|ui| {
            let room = ui.available_width() - if narrow { 0.0 } else { 390.0 };
            ui.add(
                egui::TextEdit::singleline(&mut self.song.title)
                    .font(title_font(32.0))
                    .frame(false)
                    .margin(egui::Margin::symmetric(0, 2))
                    .char_limit(60)
                    .desired_width(room),
            )
            .on_hover_text("Click to rename");
            if !narrow {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| self.song_controls(ui));
            }
        });
        if narrow {
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| self.song_controls(ui));
            });
        }
        if !self.song.prompt.is_empty() {
            ui.add(egui::Label::new(RichText::new(&self.song.prompt).color(FADED)).truncate());
        }
    }

    fn transport(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        ui.horizontal(|ui| {
            let ready = self.render.is_some() && self.player.problem.is_none();
            let label = if self.player.playing() { "Pause" } else { "Play" };
            let b = egui::Button::new(RichText::new(label).font(title_font(24.0))).min_size(Vec2::new(92.0, 36.0));
            if ui.add_enabled(ready, b).on_hover_text("Space").clicked() {
                self.player.play(!self.player.playing());
            }
            if ui.add_enabled(ready, egui::Button::new("Start over")).clicked() {
                self.player.seek(0.0);
            }
            if toggle(ui, self.looping, "Loop section").clicked() {
                self.looping = !self.looping;
                let starts = self.song.starts();
                let inside = starts.get(self.selected).zip(self.song.sections.get(self.selected)).is_some_and(|(b, s)| {
                    let at = self.step_now() / 16.0;
                    at >= *b as f64 && at < (b + s.bars()) as f64
                });
                if self.looping && !inside {
                    self.seek_section(self.selected, 0.0);
                }
            }
            let secs = self.player.frame() as f32 / RATE as f32;
            let clock = |s: f32| format!("{}:{:02}", s as u32 / 60, s as u32 % 60);
            ui.label(RichText::new(format!("{} / {}", clock(secs), clock(self.song.seconds()))).font(title_font(22.0)));
            if self.rendering {
                ui.label(RichText::new("Playing it in...").color(FADED));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let can = self.render.is_some() && !self.rendering && self.changed.is_none();
                for (name, what, tip) in [
                    ("MIDI", Export::Midi, "Every part as notes, with the lyrics"),
                    ("Stems", Export::Stems, "One WAV per instrument"),
                    ("Export WAV", Export::Mix, "The whole song, as you hear it"),
                ] {
                    let tip = format!("{tip}. Goes to {}", self.settings.export_dir);
                    if ui.add_enabled(can, egui::Button::new(name)).on_hover_text(tip).clicked() {
                        self.export(what, &ctx);
                    }
                }
                if let Some((text, bad, at)) = &self.notice {
                    if at.elapsed() < Duration::from_secs(if *bad { 14 } else { 6 }) {
                        let c = if *bad { THREAD[1] } else { FADED };
                        ui.add(egui::Label::new(RichText::new(text).color(c)).truncate()).on_hover_text(text);
                    }
                }
            });
        });
    }

    fn settings_window(&mut self, ctx: &egui::Context) {
        let mut open = self.show_settings;
        egui::Window::new("Model").open(&mut open).default_width(470.0).collapsible(false).anchor(Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            match self.server.clone() {
                Some(s) => {
                    ui.label(format!("Connected to llama.cpp or a compatible server at {}", s.url));
                    if s.models.len() > 1 {
                        egui::ComboBox::from_label("Model").selected_text(s.short_name()).width(300.0).show_ui(ui, |ui| {
                            for m in &s.models {
                                if ui.selectable_label(*m == s.model, llm::short(m)).clicked() {
                                    self.settings.model = m.clone();
                                    self.server = Some(Server { model: m.clone(), ..s.clone() });
                                }
                            }
                        });
                    } else {
                        ui.label(RichText::new(s.short_name()).strong());
                    }
                }
                None => {
                    ui.label("LlamaTunes writes songs with a model running on this computer. Start llama-server and it connects by itself, or start one from here.");
                }
            }
            ui.separator();
            ui.label(RichText::new("Start a model from here").strong());
            if self.gguf_choices.is_none() {
                self.gguf_choices = Some(llm::models(&store::home()));
            }
            let found = self.gguf_choices.clone().unwrap_or_default();
            if !found.is_empty() {
                egui::ComboBox::from_id_salt("found").selected_text(format!("{} found on this computer", found.len())).width(430.0).show_ui(ui, |ui| {
                    for p in &found {
                        let name = p.file_name().unwrap_or_default().to_string_lossy().to_string();
                        if ui.selectable_label(self.settings.gguf == p.display().to_string(), name).on_hover_text(p.display().to_string()).clicked() {
                            self.settings.gguf = p.display().to_string();
                        }
                    }
                });
            }
            ui.add(egui::TextEdit::singleline(&mut self.settings.gguf).hint_text(faint("Path to a .gguf model file")).desired_width(430.0));
            ui.add(egui::TextEdit::singleline(&mut self.settings.llama_server).hint_text(faint("Path to llama-server (leave empty if it's installed)")).desired_width(430.0));
            ui.horizontal(|ui| {
                if self.started.is_some() {
                    if ui.button("Stop it").clicked() {
                        self.started = None;
                        self.server = None;
                    }
                } else if ui.add_enabled(!self.settings.gguf.trim().is_empty(), egui::Button::new("Start")).clicked() {
                    self.start_server();
                }
                ui.checkbox(&mut self.settings.autostart, "Do this when LlamaTunes opens");
            });
            ui.separator();
            ui.label(RichText::new("Use a server somewhere else").strong());
            let r = ui.add(egui::TextEdit::singleline(&mut self.settings.server).hint_text(faint("http://127.0.0.1:8080")).desired_width(430.0));
            if r.lost_focus() && self.job.is_none() {
                self.server = None;
                self.last_look = None;
            }
            ui.separator();
            ui.label(RichText::new("Save exports in").strong());
            ui.add(egui::TextEdit::singleline(&mut self.settings.export_dir).desired_width(430.0));
        });
        self.show_settings = open;
    }

    /// Everything that happens without being clicked.
    fn upkeep(&mut self, ctx: &egui::Context) {
        if self.version == 0 {
            self.render_now(ctx);
            self.autostart = self.settings.autostart && !self.settings.gguf.trim().is_empty();
        }
        if let Some(why) = self.started.as_mut().and_then(Started::died) {
            self.started = None;
            self.say(why, true);
        }
        let wait = if self.started.is_some() { 1 } else { 4 };
        if self.server.is_none()
            && self.job.is_none()
            && self.last_look.is_none_or(|t| t.elapsed() > Duration::from_secs(wait))
        {
            self.look_for_server(ctx);
        }

        // Mixer moves are heard at once; anything else needs a new render,
        // a moment after the last change.
        self.player.gains(std::array::from_fn(|i| self.song.mix.gain(i)));
        if self.ideas.is_some() && self.song != self.settled {
            if sound(&self.song) == sound(&self.settled) {
                self.settled = self.song.clone(); // only the mixer moved
            } else {
                self.finish_ideas(); // editing one means you've chosen it
            }
        }
        if self.song != self.settled {
            let busy = ctx.input(|i| i.pointer.any_down() || i.events.iter().any(|e| matches!(e, egui::Event::Text(_))));
            if busy || self.changed.is_none() {
                self.changed = Some(Instant::now());
            } else if self.changed.is_some_and(|t| t.elapsed() > Duration::from_millis(250)) {
                let sound = |s: &Song| Song { mix: Mix::default(), locks: [false; 5], prompt: String::new(), ..s.clone() };
                let audible = sound(&self.song) != sound(&self.settled);
                if self.path.is_none() {
                    // editing the built-in song makes it yours
                    self.path = Some(store::new_path(&self.song));
                }
                self.forward.clear();
                self.undo.push(std::mem::replace(&mut self.settled, self.song.clone()));
                if self.undo.len() > 60 {
                    self.undo.remove(0);
                }
                self.changed = None;
                self.save();
                if audible {
                    self.render_now(ctx);
                }
            }
        } else {
            self.changed = None;
        }
        if self.settings != self.saved_settings && !ctx.wants_keyboard_input() {
            self.saved_settings = self.settings.clone();
            if let Err(e) = self.settings.save() {
                self.say(e, true);
            }
        }

        let at = self.ideas.as_ref().map_or(self.selected, |i| i.section);
        let range = self.looping.then(|| {
            let starts = self.song.starts();
            let (b, s) = (starts.get(at)?, self.song.sections.get(at)?);
            let step = self.render.as_ref()?.step;
            Some((*b as f64 * 16.0 * step, (b + s.bars()) as f64 * 16.0 * step))
        });
        self.player.repeat(range.flatten());
        // text boxes have their own undo; a button that happens to have focus doesn't count
        let typing = ctx.memory(|m| m.focused()).is_some_and(|id| egui::TextEdit::load_state(ctx, id).is_some());
        if !typing {
            // go by the modifiers of the key press itself, so quick taps count
            use egui::Modifiers as M;
            let (again, back) = ctx.input_mut(|i| {
                let again = i.consume_key(M::COMMAND | M::SHIFT, Key::Z) || i.consume_key(M::COMMAND, Key::Y);
                (again, i.consume_key(M::COMMAND, Key::Z))
            });
            if back || again {
                self.travel(back, ctx);
            }
        }
        if !ctx.wants_keyboard_input() && ctx.input(|i| i.key_pressed(Key::Space)) {
            self.player.play(!self.player.playing() && self.render.is_some());
        }
        ctx.request_repaint_after(Duration::from_millis(if self.player.playing() { 33 } else { 200 }));
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.receive(ctx);
        self.upkeep(ctx);
        let edge = |fill| egui::Frame::new().fill(fill).inner_margin(egui::Margin::symmetric(14, 8));
        egui::TopBottomPanel::top("top").frame(edge(GROUND)).show(ctx, |ui| self.header(ui));
        egui::TopBottomPanel::bottom("bottom").frame(edge(PANEL)).show(ctx, |ui| self.transport(ui));
        egui::SidePanel::left("left").frame(edge(GROUND)).resizable(false).exact_width(262.0).show(ctx, |ui| self.writer(ui));
        egui::SidePanel::right("right").frame(edge(GROUND)).resizable(false).exact_width(278.0).show(ctx, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
                ui.set_max_width(ui.available_width() - 10.0);
                self.mixer(ui)
            });
        });
        egui::CentralPanel::default().frame(edge(GROUND)).show(ctx, |ui| {
            // The song on top and the section below scroll separately, so a long
            // song never pushes the editor out of the window.
            const BAR: f32 = 10.0; // room for the scroll bars
            let inner = ui.available_width() - BAR;
            ui.scope(|ui| {
                ui.set_max_width(inner);
                self.song_details(ui);
            });
            // whole rows, plus a peek at the next one
            let rows = (ui.available_height() * 0.42 / 118.0).floor().max(1.0);
            let share = rows * 118.0 + 6.0;
            let mut song = egui::ScrollArea::vertical().id_salt("song").max_height(share).auto_shrink([false, true]);
            if std::mem::take(&mut self.fresh) {
                song = song.vertical_scroll_offset(0.0);
            }
            song.show(ui, |ui| {
                ui.set_max_width(inner);
                self.cloth(ui);
            });
            ui.scope(|ui| {
                ui.set_max_width(inner);
                self.request_bar(ui);
            });
            egui::ScrollArea::vertical().id_salt("section").auto_shrink([false, false]).show(ui, |ui| {
                ui.set_max_width(inner);
                self.section_editor(ui);
            });
        });
        self.settings_window(ctx);
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.finish_ideas();
        self.save();
        self.settings.last = self.path.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
        let _ = self.settings.save();
    }
}
