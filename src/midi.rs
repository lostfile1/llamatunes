//! The score as a standard MIDI file: one track per lane, with the lyrics
//! attached to the vocal notes.

use crate::arrange::{Drum, Note, Score};
use crate::song::Song;

const TPQ: usize = 480;
const TICK: usize = TPQ / 4; // per sixteenth

fn varlen(mut n: usize, out: &mut Vec<u8>) {
    let mut b = vec![(n & 0x7F) as u8];
    n >>= 7;
    while n > 0 {
        b.push((n & 0x7F) as u8 | 0x80);
        n >>= 7;
    }
    out.extend(b.iter().rev());
}

fn meta(kind: u8, data: &[u8]) -> Vec<u8> {
    let mut v = vec![0xFF, kind];
    varlen(data.len(), &mut v);
    v.extend(data);
    v
}

/// (tick, order, bytes): offs sort before lyrics, lyrics before ons.
type Event = (usize, u8, Vec<u8>);

fn track(mut events: Vec<Event>) -> Vec<u8> {
    events.sort_by_key(|e| (e.0, e.1));
    let mut body = Vec::new();
    let mut now = 0;
    for (t, _, bytes) in events {
        varlen(t - now, &mut body);
        body.extend(bytes);
        now = t;
    }
    body.extend([0, 0xFF, 0x2F, 0]);
    let mut out = b"MTrk".to_vec();
    out.extend((body.len() as u32).to_be_bytes());
    out.extend(body);
    out
}

fn note(ev: &mut Vec<Event>, ch: u8, at: usize, len: usize, midi: i32, vel: f32) {
    let k = midi.clamp(0, 127) as u8;
    let v = (vel * 110.0).clamp(1.0, 127.0) as u8;
    ev.push((at * TICK, 2, vec![0x90 | ch, k, v]));
    ev.push(((at + len) * TICK - 1, 0, vec![0x80 | ch, k, 0]));
}

pub fn write(song: &Song, sc: &Score) -> Vec<u8> {
    let named = |name: &str| vec![(0usize, 0u8, meta(3, name.as_bytes()))];
    let mut tracks = Vec::new();

    let mut head = named(&song.title);
    let us = 60_000_000u32 / song.bpm.max(1) as u32;
    head.push((0, 0, meta(0x51, &us.to_be_bytes()[1..])));
    for (s, bar) in song.sections.iter().zip(song.starts()) {
        head.push((bar * 16 * TICK, 1, meta(6, s.role.name().as_bytes())));
    }
    tracks.push(track(head));

    let mut v = named("Vocals");
    for s in sc.vocals.iter().flat_map(|l| &l.syllables) {
        v.push((s.at * TICK, 1, meta(5, s.text.as_bytes())));
        note(&mut v, 0, s.at, s.len, s.midi, if s.stress { 1.0 } else { 0.8 });
    }
    tracks.push(track(v));

    let mut d = named("Drums");
    for h in &sc.drums {
        let key = match h.drum {
            Drum::Kick => 36,
            Drum::Snare => 38,
            Drum::Hat => 42,
            Drum::OpenHat => 46,
            Drum::Tom => 45,
            Drum::Crash => 49,
            Drum::Riser => continue,
        };
        // rolls land between steps
        let t = h.at * TICK + (h.off * TICK as f32) as usize;
        let (k, v) = (key as u8, (h.vel * 110.0).clamp(1.0, 127.0) as u8);
        d.push((t, 2, vec![0x99, k, v]));
        d.push((t + TICK / 4 - 1, 0, vec![0x89, k, 0]));
    }
    tracks.push(track(d));

    let lanes: [(&str, u8, &Vec<Note>); 3] = [("Bass", 1, &sc.bass), ("Chords", 2, &sc.chords), ("Lead", 3, &sc.lead)];
    for (name, ch, notes) in lanes {
        let mut t = named(name);
        for n in notes {
            note(&mut t, ch, n.at, n.len, n.midi, n.vel);
        }
        tracks.push(track(t));
    }

    let mut out = b"MThd\0\0\0\x06\0\x01".to_vec();
    out.extend((tracks.len() as u16).to_be_bytes());
    out.extend((TPQ as u16).to_be_bytes());
    out.extend(tracks.concat());
    out
}
