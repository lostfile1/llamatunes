//! The window.

use crate::arrange::Drum;
use crate::llm::{self, Ask, Server, Started};
use crate::player::Player;
use crate::song::*;
use crate::store::{self, Export, Settings};
use crate::synth::{self, Render, RATE};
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

const STYLES: [&str; 8] =
    ["breakcore", "techno", "drum and bass", "synthwave", "chiptune", "trap", "digital hardcore", "slow and sad"];

pub fn fresh_seed() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64 >> 8).unwrap_or(1)
        & 0xFFFF_FFFF_FFFF
}

enum Msg {
    Found(Option<Server>),
    Progress(String),
    /// The music is written; the words are still to come.
    Band(Box<Song>, bool),
    Words(Vec<Vec<String>>),
    SectionWords(usize, Vec<String>),
    Finished(Result<(), String>),
    Rendered(u64, Result<Arc<Render>, String>),
    Exported(Result<PathBuf, String>),
}

#[derive(Clone, Copy, PartialEq)]
enum Job {
    Whole,
    Music,
    Words,
    Section(usize),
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
            .with_min_inner_size([960.0, 620.0])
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
        s.spacing.button_padding = Vec2::new(10.0, 5.0);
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

fn choice(ui: &mut egui::Ui, id: &str, value: &mut String, options: &[&str], width: f32) {
    egui::ComboBox::from_id_salt(id).selected_text(capital(value)).width(width).show_ui(ui, |ui| {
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
        let latest = open.clone().or_else(|| store::songs().into_iter().next().map(|s| s.0));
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

    fn begin(&mut self, job: Job, ctx: &egui::Context) {
        let Some(server) = self.server.clone() else {
            self.show_settings = true;
            return;
        };
        self.job = Some(job);
        self.on_words = matches!(job, Job::Words | Job::Section(_));
        self.job_text.clear();
        self.stop = Arc::default();
        let (tx, ctx, stop) = (self.tx.clone(), ctx.clone(), self.stop.clone());
        let old = self.song.clone();
        let prompt = if job == Job::Whole { self.prompt.clone() } else { old.prompt.clone() };
        let (style, length, seed) = (self.style.clone(), self.settings.length, fresh_seed());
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
                        send(Msg::Band(Box::new(s.clone()), true));
                        llm::write_words(&mut ask, &mut s, &style, seed)?;
                        send(Msg::Words(words(s)));
                    }
                    Job::Music => {
                        let mut s = llm::write_band(&mut ask, &prompt, &style, length, seed)?;
                        s.prompt = old.prompt.clone();
                        send(Msg::Band(Box::new(s), false));
                    }
                    Job::Words => {
                        let mut s = old.clone();
                        llm::write_words(&mut ask, &mut s, &style, seed)?;
                        send(Msg::Words(words(s)));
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
        std::thread::spawn(move || {
            let r = synth::render(&song).map(Arc::new);
            let _ = tx.send(Msg::Rendered(version, r));
            ctx.request_repaint();
        });
    }

    fn open_song(&mut self, song: Song, path: Option<PathBuf>, ctx: &egui::Context) {
        self.save();
        self.player.play(false);
        self.player.seek(0.0);
        self.selected = song.sections.iter().position(|s| s.role.sings()).unwrap_or(0);
        self.settled = song.clone();
        self.song = song;
        self.path = path;
        self.undo.clear();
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
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Found(s) => {
                    self.looking = false;
                    if let Some(s) = &s {
                        if self.server.is_none() {
                            self.say(format!("Connected to {}", s.short_name()), false);
                        }
                    }
                    self.server = s;
                }
                Msg::Progress(t) => self.job_text = t,
                Msg::Band(song, whole) => {
                    self.job_text.clear();
                    if whole {
                        let path = store::new_path(&song);
                        self.open_song(*song, Some(path), ctx);
                        self.save();
                        self.on_words = true;
                    } else {
                        // keep whatever was changed here while the model was busy
                        let mut song = *song;
                        song.title = self.song.title.clone();
                        song.sections = std::mem::take(&mut self.song.sections);
                        song.mix = self.song.mix.clone();
                        self.song = song;
                    }
                }
                Msg::Words(all) => {
                    let edited = self.song != self.settled;
                    for (s, l) in self.song.sections.iter_mut().zip(all) {
                        if s.role.sings() {
                            s.lyrics = l;
                        }
                    }
                    if self.job == Some(Job::Whole) {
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
                    }
                }
                Msg::SectionWords(i, lines) => self.set_lyrics(i, lines),
                Msg::Finished(r) => {
                    let half = self.job == Some(Job::Whole) && self.on_words;
                    self.job = None;
                    if let Err(e) = r {
                        if e != llm::STOPPED {
                            self.server = None; // look again, in case it went away
                            self.say(e, true);
                        } else if half {
                            self.say("Stopped. The music is ready; press New words for lyrics.", false);
                        }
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

    /// Choruses share their words, so set them all.
    fn set_lyrics(&mut self, index: usize, lines: Vec<String>) {
        let Some(role) = self.song.sections.get(index).map(|s| s.role) else { return };
        for (i, s) in self.song.sections.iter_mut().enumerate() {
            if i == index || (role == Role::Chorus && s.role == Role::Chorus) {
                s.lyrics = lines.clone();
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
            let doing = if self.on_words { "Writing the words" } else { "Writing the music" };
            ui.horizontal(|ui| {
                // drawn slowly on purpose: the model needs the processor more than we do
                let dots = ui.input(|i| (i.time * 2.0) as usize % 4);
                ui.add_sized([150.0, 26.0], egui::Label::new(format!("{doing}{}", ".".repeat(dots))).halign(egui::Align::LEFT));
                if ui.button("Stop").clicked() {
                    self.stop.store(true, Ordering::Relaxed);
                }
            });
            if job == Job::Whole && self.on_words {
                ui.label(RichText::new("It plays when the words are in. Press Play to hear the music now.").small().color(FADED));
            }
            let shown = preview(&self.job_text, self.on_words);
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
            for (p, title) in &self.library {
                let current = self.path.as_ref() == Some(p);
                let r = ui
                    .add_enabled(!busy, egui::Button::selectable(current, title).truncate())
                    .on_hover_text("Click to open, right-click to remove");
                if r.clicked() && !current {
                    open = Some(Some(p.clone()));
                }
                r.context_menu(|ui| {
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

    fn mixer(&mut self, ui: &mut egui::Ui) {
        ui.add_space(4.0);
        ui.label(RichText::new("Mix").heading());
        let labels = [None, Some(KITS), Some(BASSES), Some(CHORDS), Some(LEADS)];
        for lane in 0..5 {
            ui.horizontal(|ui| {
                ui.label(RichText::new(LANES[lane]).color(THREAD[lane]).strong());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().button_padding.x = 6.0;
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
                choice(ui, LANES[lane], value, labels[lane].unwrap_or(VOICES), 86.0);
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
            ui.label("Dirt").on_hover_text("Distortion on the drums, bass and lead");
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
        const VOX: f32 = 28.0;
        const ROWS: [f32; 5] = [VOX, 18.0, 11.0, 11.0, 14.0];
        let height = HEAD + ROWS.iter().sum::<f32>() + 4.0 * 2.0 + 6.0;
        let avail = ui.available_width();
        let per_row = (avail / 230.0).floor().clamp(2.0, 6.0);
        let full = (avail - GAP * (per_row - 1.0)) / per_row;
        let half = (full - GAP) / 2.0;
        let now = self.step_now();
        let render = self.render.clone();
        let starts = self.song.starts();

        // lay the panels out, wrapping like text
        let (mut x, mut y) = (0.0f32, 0.0f32);
        let mut rects = Vec::new();
        for s in &self.song.sections {
            let w = if s.bars() <= 4 { half } else { full };
            if x + w > avail + 1.0 {
                x = 0.0;
                y += height + GAP;
            }
            rects.push(Rect::from_min_size(Pos2::new(x, y), Vec2::new(w, height)));
            x += w + GAP;
        }
        let (area, _) = ui.allocate_exact_size(Vec2::new(avail, y + height), Sense::hover());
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
            p.rect_filled(cloth, 0.0, GROUND);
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
                    block(s.at, s.len as f32, roll(top, VOX, 5.0, s.midi, lo, hi), 5.0, if sung_now { WOOL } else { tint(0) });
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
                p.vline(x, r.y_range(), Stroke::new(2.0_f32, WOOL));
            }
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
            ui.label(RichText::new(format!("{} bars", role.bars())).color(FADED));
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
                if ui.add_enabled(i + 1 < self.song.sections.len(), egui::Button::new("Later")).clicked() {
                    self.song.sections.swap(i, i + 1);
                    self.selected = i + 1;
                }
                if ui.add_enabled(i > 0, egui::Button::new("Earlier")).clicked() {
                    self.song.sections.swap(i, i - 1);
                    self.selected = i - 1;
                }
                self.add_section(ui);
            });
        });
        if i >= self.song.sections.len() || self.song.sections[i].role != role {
            return; // it just moved; draw it properly next frame
        }
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            let mut text = self.song.sections[i].lyrics.join("\n");
            let hint = match role {
                Role::Drop => "Empty: Zack chops up the title.\nOr type words for him to sing.",
                _ if role.sings() => "Type words for Zack to sing, one line at a time.",
                _ => "No words here. Type some if you want them.",
            };
            let r = ui.add(
                egui::TextEdit::multiline(&mut text).hint_text(faint(hint)).desired_rows(6).desired_width(f32::INFINITY),
            );
            if r.changed() {
                self.set_lyrics(i, text.split('\n').map(str::to_string).collect());
            }
            ui.horizontal_wrapped(|ui| {
                let can = self.job.is_none() && self.server.is_some();
                let why = "Connect a model first";
                let sings = !self.song.sections[i].lyrics.iter().all(|l| l.trim().is_empty());
                if ui.add_enabled(can && sings, egui::Button::new("Rewrite these")).on_disabled_hover_text(why).clicked() {
                    self.begin(Job::Section(i), &ctx);
                }
                if ui.add_enabled(can, egui::Button::new("New words")).on_hover_text("Rewrite every lyric, keep the music").on_disabled_hover_text(why).clicked() {
                    self.begin(Job::Words, &ctx);
                }
                if ui.add_enabled(can, egui::Button::new("New music")).on_hover_text("Rewrite the music, keep every lyric").on_disabled_hover_text(why).clicked() {
                    self.begin(Job::Music, &ctx);
                }
            });
            if role == Role::Chorus {
                ui.label(RichText::new("All choruses share these words.").small().color(FADED));
            }
            self.pattern(&mut cols[1], role);
        });
    }

    fn add_section(&mut self, ui: &mut egui::Ui) {
        ui.menu_button("Add", |ui| {
            for role in Role::ALL {
                if ui.button(capital(role.name())).clicked() {
                    // a new chorus sings what the others do
                    let lyrics = self
                        .song
                        .sections
                        .iter()
                        .find(|s| role == Role::Chorus && s.role == role)
                        .map(|s| s.lyrics.clone())
                        .unwrap_or_default();
                    let at = (self.selected + 1).min(self.song.sections.len());
                    self.song.sections.insert(at, Section { role, lyrics });
                    self.selected = at;
                    ui.close();
                }
            }
        });
    }

    /// The one-bar loop, chords and melody behind this kind of section.
    fn pattern(&mut self, ui: &mut egui::Ui, role: Role) {
        let which = role.part();
        let names: Vec<String> = (1..=7).map(|d| chord_name(&self.song, d)).collect();
        let now = self.step_now();
        let playing_here = self.player.playing()
            && self
                .song
                .starts()
                .iter()
                .zip(&self.song.sections)
                .any(|(b, s)| s.role.part() == which && now >= (b * 16) as f64 && now < ((b + s.bars()) * 16) as f64);
        let part = &mut self.song.parts[which];
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            ui.label(RichText::new("Chords").color(THREAD[3]));
            for (n, c) in part.chords.iter_mut().enumerate() {
                egui::ComboBox::from_id_salt(("chord", n))
                    .selected_text(&names[(*c - 1).clamp(0, 6) as usize])
                    .width(52.0)
                    .show_ui(ui, |ui| {
                        for (d, name) in names.iter().enumerate() {
                            ui.selectable_value(c, d as i32 + 1, name);
                        }
                    });
            }
        });
        const LABEL: f32 = 48.0;
        let cell = ((ui.available_width() - LABEL) / 16.0).clamp(12.0, 26.0);
        let rows: [(&str, usize, &mut String); 5] = [
            ("Hat", 1, &mut part.hat),
            ("Snare", 1, &mut part.snare),
            ("Kick", 1, &mut part.kick),
            ("Bass", 2, &mut part.bass),
            ("Lead", 4, &mut part.lead),
        ];
        ui.spacing_mut().item_spacing.y = 2.0;
        for (name, lane, pattern) in rows {
            let (r, resp) = ui.allocate_exact_size(Vec2::new(LABEL + cell * 16.0, 19.0), Sense::click());
            let tuned = lane != 1;
            let p = ui.painter();
            p.text(r.left_center(), Align2::LEFT_CENTER, name, FontId::proportional(13.0), THREAD[lane]);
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
                if on && tuned {
                    p.text(q.center(), Align2::CENTER_CENTER, c, FontId::proportional(12.5), GROUND);
                }
            }
            if let Some(s) = hover {
                let c = &mut chars[s];
                if resp.secondary_clicked() {
                    *c = '.';
                } else if resp.clicked() {
                    *c = match (*c, tuned) {
                        ('.', false) => 'x',
                        ('.', true) => '1',
                        (_, false) | ('9', true) => '.',
                        (d, true) => (d as u8 + 1) as char,
                    };
                }
                *pattern = chars.into_iter().collect();
            }
            if tuned {
                resp.on_hover_text("Click to go up a note. Right-click to clear.");
            }
        }
        // the tune Zack follows
        ui.add_space(3.0);
        let h = 52.0;
        let (r, resp) = ui.allocate_exact_size(Vec2::new(LABEL + cell * 16.0, h), Sense::click_and_drag());
        let p = ui.painter();
        p.text(r.left_center(), Align2::LEFT_CENTER, "Melody", FontId::proportional(13.0), THREAD[0]);
        let n = part.melody.len();
        let w = cell * 16.0 / n as f32;
        for (k, d) in part.melody.iter().enumerate() {
            let x = r.left() + LABEL + k as f32 * w;
            p.rect_filled(Rect::from_min_size(Pos2::new(x, r.top()), Vec2::new(w - 2.0, h)), 2.0, PANEL);
            let f = ((*d - 1).clamp(0, 8)) as f32 / 8.0;
            p.rect_filled(Rect::from_min_size(Pos2::new(x, r.top() + (h - 6.0) * (1.0 - f)), Vec2::new(w - 2.0, 6.0)), 1.0, THREAD[0]);
        }
        if resp.dragged() || resp.clicked() {
            if let Some(q) = resp.interact_pointer_pos() {
                let k = ((q.x - r.left() - LABEL) / w).floor();
                if k >= 0.0 && (k as usize) < n {
                    part.melody[k as usize] = (9.0 - ((q.y - r.top()) / h * 9.0).floor()).clamp(1.0, 9.0) as i32;
                }
            }
        }
        resp.on_hover_text("The shape Zack sings across each line. Drag to redraw it.");
    }

    fn song_details(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.song.title)
                    .font(title_font(32.0))
                    .frame(false)
                    .char_limit(60)
                    .desired_width((ui.available_width() - 380.0).max(160.0)),
            )
            .on_hover_text("Click to rename");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add_enabled(!self.undo.is_empty(), egui::Button::new("Undo")).clicked() {
                    if let Some(s) = self.undo.pop() {
                        self.song = s.clone();
                        self.settled = s;
                        self.changed = None;
                        self.save();
                        let ctx = ui.ctx().clone();
                        self.render_now(&ctx);
                    }
                }
                let scales: Vec<&str> = SCALES.iter().map(|s| s.0).collect();
                choice(ui, "scale", &mut self.song.scale, &scales, 112.0);
                egui::ComboBox::from_id_salt("key").selected_text(&self.song.key).width(48.0).show_ui(ui, |ui| {
                    for k in KEYS {
                        ui.selectable_value(&mut self.song.key, k.to_string(), k);
                    }
                });
                ui.add(egui::DragValue::new(&mut self.song.bpm).range(60..=220).suffix(" bpm").speed(0.5));
            });
        });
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
            if self.settings.autostart && !self.settings.gguf.is_empty() && llm::find(&self.settings.server, "").is_none() {
                self.start_server();
            }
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
        if self.song != self.settled {
            let busy = ctx.input(|i| i.pointer.any_down() || i.events.iter().any(|e| matches!(e, egui::Event::Text(_))));
            if busy || self.changed.is_none() {
                self.changed = Some(Instant::now());
            } else if self.changed.is_some_and(|t| t.elapsed() > Duration::from_millis(400)) {
                let sound = |s: &Song| Song { mix: Mix::default(), prompt: String::new(), ..s.clone() };
                let audible = sound(&self.song) != sound(&self.settled);
                if self.path.is_none() {
                    // editing the built-in song makes it yours
                    self.path = Some(store::new_path(&self.song));
                }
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

        let range = self.looping.then(|| {
            let starts = self.song.starts();
            let (b, s) = (starts.get(self.selected)?, self.song.sections.get(self.selected)?);
            let step = self.render.as_ref()?.step;
            Some((*b as f64 * 16.0 * step, (b + s.bars()) as f64 * 16.0 * step))
        });
        self.player.repeat(range.flatten());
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
        egui::SidePanel::right("right").frame(edge(GROUND)).resizable(false).exact_width(244.0).show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| self.mixer(ui));
        });
        egui::CentralPanel::default().frame(edge(GROUND)).show(ctx, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                self.song_details(ui);
                ui.add_space(4.0);
                self.cloth(ui);
                ui.add_space(8.0);
                self.section_editor(ui);
            });
        });
        self.settings_window(ctx);
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.save();
        let _ = self.settings.save();
    }
}
