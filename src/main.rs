//! LlamaTunes: a local model writes the song, Zack sings it.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod arrange;
mod edit;
mod fx;
mod llm;
mod midi;
mod player;
mod song;
mod store;
mod synth;
#[cfg(test)]
mod tests;

use song::Song;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

const HELP: &str = "LlamaTunes - a local model writes the song, Zack sings it

  llamatunes                              open the app
  llamatunes SONG.json                    open the app on a song
  llamatunes --write \"PROMPT\" -o OUT.wav  write a song without the window
  llamatunes --render SONG.json -o OUT.wav
  llamatunes --demo -o OUT.wav            the built-in song, no model needed

Add --glitch to any of these to Glitchify the song.

Options for --write:
  --style \"GENRE\"   --length short|medium|long   --server URL   --model NAME

Next to OUT.wav you also get OUT.mid and, for new or glitched songs, OUT.json.";

fn command_line(args: &[String]) -> Result<(), String> {
    let value = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    let has = |name: &str| args.iter().any(|a| a == name);
    let mut song = if let Some(prompt) = value("--write") {
        let settings = store::Settings::load();
        let url = value("--server").unwrap_or(settings.server);
        let model = value("--model").unwrap_or(settings.model);
        let server = if has("--server") { llm::probe(&url, &model)? } else {
            llm::find(&url, &model).ok_or("No model server found. Start llama-server first, or pass --server URL.")?
        };
        let length = match value("--length").as_deref() {
            None | Some("medium") => 1,
            Some("short") => 0,
            Some("long") => 2,
            Some(x) => return Err(format!("--length {x}: use short, medium or long")),
        };
        let style = value("--style").unwrap_or_default();
        let seed = app::fresh_seed();
        let stop = AtomicBool::new(false);
        let mut ask = llm::Ask { server: &server, stop: &stop, progress: &mut |_| {} };
        eprintln!("{} is writing the music...", server.short_name());
        let mut song = llm::write_band(&mut ask, &prompt, &style, length, seed)?;
        eprintln!("\"{}\", {} bpm, {} {}. Now the words...", song.title, song.bpm, song.key, song.scale);
        llm::write_words(&mut ask, &mut song, &style, seed)?;
        song
    } else if let Some(p) = value("--render") {
        Song::load(&std::fs::read_to_string(&p).map_err(|e| format!("{p}: {e}"))?)?
    } else {
        Song::demo()
    };
    let out = PathBuf::from(value("-o").ok_or("Say where to write it with -o OUT.wav")?);
    if has("--glitch") {
        song.glitchify(app::fresh_seed());
    }
    let r = synth::render(&song)?;
    let save = |p: &Path, d: &[u8]| std::fs::write(p, d).map_err(|e| format!("{}: {e}", p.display()));
    save(&out, &synth::wav(&r.mix(std::array::from_fn(|i| song.mix.gain(i)))))?;
    save(&out.with_extension("mid"), &midi::write(&song, &r.score))?;
    if !has("--render") || has("--glitch") {
        save(&out.with_extension("json"), song.to_json().as_bytes())?;
    }
    eprintln!("Wrote {} ({:.0} seconds)", out.display(), r.seconds());
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{HELP}");
        return;
    }
    if args.iter().any(|a| ["--write", "--render", "--demo"].contains(&a.as_str())) {
        if let Err(e) = command_line(&args) {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return;
    }
    if let Some(bad) = args.iter().find(|a| a.starts_with('-')) {
        eprintln!("Unknown option {bad}\n\n{HELP}");
        std::process::exit(2);
    }
    if let Err(e) = app::run(args.first().map(PathBuf::from)) {
        eprintln!("Couldn't open the window: {e}");
        std::process::exit(1);
    }
}
