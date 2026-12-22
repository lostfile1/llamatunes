//! Whole-engine checks.

use crate::arrange::{arrange, syllables, Rng};
use crate::song::*;
use crate::{midi, synth};
use zack::Zack;

fn text(s: &Zack, line: &str) -> Vec<String> {
    syllables(s, line).into_iter().map(|b| b.phonemes).collect()
}

#[test]
fn syllables_follow_the_sound_not_the_spelling() {
    let z = Zack::new();
    for (line, n) in [("electricity", 5), ("fire and wire", 5), ("the moon", 2), ("rhythm", 2), ("hmm 7 !!", 2), ("", 0)] {
        assert_eq!(text(&z, line).len(), n, "{line}: {:?}", text(&z, line));
    }
    // nothing a person types can break the markup
    assert_eq!(text(&z, "a <b [c> ]").len(), 3);
}

#[test]
fn demo_is_in_time_and_in_key() {
    let song = Song::demo();
    let sc = arrange(&song, &Zack::new());
    let scale: Vec<i32> = (1..=7).map(|d| (song.root() + song.degree(d)).rem_euclid(12)).collect();
    let notes = sc.bass.iter().chain(&sc.chords).chain(&sc.lead);
    for n in notes {
        assert!(scale.contains(&n.midi.rem_euclid(12)) && n.at + n.len <= sc.steps + STEPS);
    }
    assert!(!sc.vocals.is_empty());
    for l in &sc.vocals {
        for w in l.syllables.windows(2) {
            assert!(w[0].at + w[0].len <= w[1].at, "syllables overlap");
        }
        for s in &l.syllables {
            assert!(scale.contains(&s.midi.rem_euclid(12)) && s.at + s.len <= sc.steps);
        }
    }
}

#[test]
fn same_song_same_sound() {
    let song = Song::demo();
    let (a, b) = (synth::render(&song).unwrap(), synth::render(&song).unwrap());
    assert!(a.stems == b.stems);
}

#[test]
fn every_effect_is_heard_and_stays_in_time() {
    let plain = synth::render(&Song::demo()).unwrap();
    // "fire", the last word of line 3 in the first chorus, bars 13 to 20
    for (fx, name, _) in Chop::ALL {
        let mut s = Song::demo();
        s.with_same_words(2, |x| x.set_fx(2, 4, vec![fx]));
        let r = synth::render(&s).unwrap();
        assert_eq!(r.frames, plain.frames);
        assert!(r.stems[1] == plain.stems[1], "{name} touched the drums");
        let bar = (16.0 * r.step) as usize * 2;
        let (a, b) = (&plain.stems[0], &r.stems[0]);
        let off = |x: usize| a[x * bar..(x + 1) * bar].iter().zip(&b[x * bar..]).map(|(p, q)| (*p as i64 - *q as i64).abs()).sum::<i64>() / bar as i64;
        // the word is in both choruses; elsewhere only the automatic level may move, a hair
        let loud = |x: usize| a[x * bar..(x + 1) * bar].iter().map(|p| (*p as i64).abs()).sum::<i64>() / bar as i64;
        for x in [17, 33] {
            assert!(off(x) * 8 > loud(x), "{name}: {} of {}", off(x), loud(x));
        }
        for x in [5, 12, 22] {
            assert!(off(x) * 25 < loud(x), "{name} leaked: {} of {}", off(x), loud(x));
        }
    }
}

#[test]
fn effects_follow_their_word() {
    let mut s = Song::demo();
    s.with_same_words(2, |x| x.set_fx(2, 4, vec![Chop::Roll]));
    let mut l = s.sections[2].lyrics.clone();
    l[2] = "set the whole fence on fire".into();
    l.insert(0, "hey".into());
    s.set_lyrics(2, l.clone());
    l[3] = "set the whole fence on fire".into();
    s.set_lyrics(2, l);
    for i in [2, 4] {
        assert!(s.sections[i].glitches.len() <= 1);
    }
    let mut s = Song::demo();
    s.with_same_words(2, |x| x.set_fx(2, 4, vec![Chop::Roll]));
    let mut l = s.sections[2].lyrics.clone();
    l[2] = "set the whole fence on fire".into();
    s.set_lyrics(2, l.clone());
    assert_eq!(s.sections[4].fx(2, 5), [Chop::Roll]);
    l.insert(0, "hey".into());
    s.set_lyrics(2, l);
    assert_eq!(s.sections[4].fx(3, 5), [Chop::Roll]);
}

#[test]
fn junk_songs_still_play() {
    let mut rng = Rng(3);
    let junk = ["", "x", "<c4:9>", "[QQ]", "ZZZZ bcdf", "caf\u{e9} \u{1F999} 1999", "supercalifragilistic ".repeat(9).leak(), "- - -"];
    for round in 0..40u64 {
        let any = |v: &[&str], r: &mut Rng| v[r.below(v.len())].to_string();
        let mut s = Song { bpm: [60, 137, 220][rng.below(3)], seed: round, ..Song::default() };
        s.title = any(&junk, &mut rng);
        s.key = any(&KEYS, &mut rng);
        s.sounds = Sounds {
            drums: any(KITS, &mut rng),
            bass: any(BASSES, &mut rng),
            chords: any(CHORDS, &mut rng),
            lead: any(LEADS, &mut rng),
            grit: rng.below(11) as i32,
        };
        s.vocal.voice = any(VOICES, &mut rng);
        s.vocal.delivery = any(DELIVERIES, &mut rng);
        s.vocal.octave = rng.below(5) as i32 - 2;
        s.vocal.bits = 1 + rng.below(16) as u8;
        s.parts = (0..rng.below(4))
            .map(|_| Part { melody: vec![-9, 40], chords: vec![9; rng.below(6)], bass: "999".into(), kick: "\u{e9}xX".into(), ..Part::default() })
            .collect();
        s.sections = (0..rng.below(5))
            .map(|_| Section { own: (rng.below(3) == 0).then(|| Part { snare: "xx".into(), chords: vec![], ..Part::default() }), role: Role::ALL[rng.below(7)], lyrics: (0..rng.below(18)).map(|_| any(&junk, &mut rng)).collect(),
                glitches: (0..rng.below(9)).map(|_| Glitch { line: rng.below(6), word: rng.below(4), fx: (0..rng.below(4)).map(|_| Chop::ALL[rng.below(8)].0).collect() }).collect(),
                chopped: rng.below(3) == 0, chop: rng.below(4) as u32 })
            .collect();
        s.sanitize();
        let r = synth::render(&s).unwrap_or_else(|e| panic!("round {round}: {e}\n{}", s.to_json()));
        assert!(r.stems.iter().all(|x| x.len() == r.frames * 2));
        assert!(midi::write(&s, &r.score).starts_with(b"MThd"));
        assert_eq!(Song::load(&s.to_json()).unwrap(), s);
    }
}
