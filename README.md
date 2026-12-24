# LlamaTunes

An AI music maker for your desktop. You type an idea, a model running on your
own computer with [llama.cpp](https://github.com/ggml-org/llama.cpp) writes the
song, and [Zack](https://github.com/lostfile1/zack) sings it.

Nothing leaves your computer. The model writes chords, drum patterns, bass
lines, a hook, a melody and lyrics; LlamaTunes plays them on its own built-in
synths. No samples and no audio model are involved, so a small model is enough.

![The LlamaTunes window](docs/window.png)

## Run it

Get a build from the latest run on the
[Actions page](https://github.com/lostfile1/llamatunes/actions) (GitHub asks you
to sign in). On Linux, unpack it and run `./llamatunes`. It needs ALSA (every
desktop distro has it) and working OpenGL.

From source, with [Rust](https://rustup.rs):

```sh
sudo apt install libasound2-dev     # Debian/Ubuntu only
cargo run --release
```

The built-in song, "Wool and Wire", plays without a model.

## Connect llama.cpp

Start the server however you normally do, for example:

```sh
llama-server -m qwen3.5-4b.gguf -c 8192 --jinja
```

LlamaTunes looks for it on port 8080 and connects by itself. Or click
**Connect a model** at the top right, pick a `.gguf` file and press **Start**;
LlamaTunes then runs llama-server for you and stops it when you quit.

Other servers with an OpenAI-style API, such as LM Studio and Ollama, should
work too. If the server has several models, choose one in the same window.

## Make a song

Say what it's about, pick a genre and a length, press **Write the song**. The
model writes the music, then the words, and the song plays once both are done.
Press Play sooner to hear the music on its own.

Songs save themselves. **Export WAV**, **Stems** (one WAV per instrument) or
**MIDI** (with lyrics) go to `Music/LlamaTunes`.

## Go back and change it

Everything the model writes stays editable. Click a section to jump there.

**By hand.** Type your own lyrics, click the grid to change the beat, drag the
melody. Verses share one pattern (with the intro and build), and choruses share
another (with the drop and outro). Press **Just this one** to give a section its
own pattern; **Shared** puts it back.

**By asking.** Type a change in the box under the song:

| You type | What can change |
| --- | --- |
| `busier drums in the second verse` | kick, snare and hat, in that verse only |
| `make the bridge darker` | the bridge's whole pattern |
| `make the first verse about the moon` | that verse's words |
| `120 bpm`, `acid bass`, `louder drums` | that setting, at once, without the model |

The line under the box shows what a request can touch before you send it. The
model can't change anything else. Afterwards, **Keep** it or **Put it back**.
Vague requests are hit and miss with small models; naming the instrument helps.

**One part at a time.** **New** next to an instrument rewrites just that one.
**Lock** the ones you like and press **New music** to replace the rest. While
anything is locked, the key and tempo stay put too. **Rewrite these** and **New
words** do the same for lyrics.

**Pick from three.** Under a section's words, press **Tunes**, **Words** or
**Patterns** and the AI writes three versions of that section, each pushed in a
different direction. Click one to hear it on a loop; you can listen to the first
while the others are being written. Keep one, keep the original, or ask for three
more. Nothing changes until you keep one.

**The grid.** Drag to paint drums, Shift-click a drum for a fast roll of 2, 3 or
4, right-click to clear. Bass and lead go up a note per click and down with
Shift. Click a row's name to shift, reverse, repeat, double or mutate it. **Copy**
and **Paste** move a whole pattern between sections, and a section can be 2, 4, 8
or 16 bars long. While the song is stopped, you hear each sound as you pick it.

**Two tunes.** Each pattern has a second tune, which Zack sings on every other
line. Drag to redraw either one, or click its name to flip, reverse, raise or
lower it. Remove the second and every line uses the first.

**Undo** (Ctrl+Z) and **Redo** (Ctrl+Shift+Z) step through all of it, until you
open another song or quit. To try something risky, right-click a song in the
list and duplicate it.

## Glitch it

**Glitchify the whole song** rolls the dice on everything below at once. Press it
again for a different roll, then keep it or put it back. Locked lanes keep their
notes and words. Songs written in the Glitchcore style come out glitched already.

Above each section's words are two rows, one cell per beat:

- **Glitch** hits the whole mix: stutter, roll, reverse, gate, tape stop,
  scratch, freeze, double speed, half speed, crush, ring, drop out. Turn off
  **Vocals too** to leave Zack alone.
- **Sounds** drops in effects: boom, impact, zap, blips, static, glass, rewind,
  siren, riser, faller. They play with the drums, so the Drums fader moves them.

Pick one, then click or drag. **Roll the dice** fills in just this section. Typing
`glitch the beat in the drop` does the same.

## Glitch the vocals

Under the lyrics, click any word to give it effects: stutter, roll, reverse,
gate, octave up or down, tape stop, crush, freeze, scratch, ring, echo. They stack, and they always stay on
the beat.

- **Surprise me** throws effects at a few words.
- **Chop it up** plays the section's words like a sampler; **New chop** rolls
  another pattern. A drop with no words chops up the title.
- Or type it: `stutter fire in the chorus`, `glitch the second verse`,
  `chop the bridge`.

If Zack mispronounces a word, spell it the way it sounds.

## Drum kits

Punchy, 808, 909, trap, electro, garage, breaks, jungle, acoustic, lofi, gabber,
industrial and chip. Garage and lofi swing. Everything is synthesized, so there
are no samples to download.

## Without the window

```sh
llamatunes --write "a llama in space" --style breakcore -o space.wav
llamatunes --render song.json -o song.wav
llamatunes --render song.json --glitch -o glitched.wav
llamatunes --help
```

## How it works

| File | Job |
| --- | --- |
| `src/llm.rs` | Prompts, and the JSON schemas llama.cpp holds the model to |
| `src/song.rs` | The song format, and the cleanup that makes any reply playable |
| `src/edit.rs` | Works out what a typed request may change, and applies it |
| `src/arrange.rs` | Sections, fills and build-ups; fits syllables to the beat |
| `src/synth.rs` | Drums, bass, chords, lead, effects, and Zack |
| `src/fx.rs` | Glitches, sound effects, Glitchify |
| `src/player.rs`, `src/midi.rs` | Live mixing and playback; MIDI export |
| `src/app.rs` | The window |

To change how it writes, edit the prompts in `src/llm.rs`.

## License

MIT. The fonts in `assets` (Jersey 10, Atkinson Hyperlegible) are under the
SIL Open Font License.
