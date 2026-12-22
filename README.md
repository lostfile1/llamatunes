# LlamaTunes

An AI music maker for your desktop. You type an idea, a model running on your
own computer with [llama.cpp](https://github.com/ggml-org/llama.cpp) writes the
song, and [Zack](https://github.com/lostfile1/zack) sings it.

Nothing leaves your computer. The model writes chords, drum patterns, bass
lines, a hook, a melody and lyrics; LlamaTunes plays them on its own built-in
synths. No samples and no audio model are involved, so a small model is enough.

![The LlamaTunes window](docs/window.png)

## Run it

On Linux, unpack the download and run `./llamatunes`. It needs ALSA (every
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

1. Say what it's about, pick a genre and a length, press **Write the song**.
   The model writes the music, then the words, and the song plays once both
   are done. Press Play sooner to hear the music on its own.
2. Click a section to jump there and edit it. Type your own lyrics, click the
   grid to change the beat, drag the melody.
3. **Rewrite these** redoes one section's words. **New words** and **New
   music** redo one half of the song and keep the other.
4. **Export WAV**, **Stems** (one WAV per instrument) or **MIDI** (with
   lyrics). They go to `Music/LlamaTunes`.

Songs save themselves. Leave a drop's lyrics empty and Zack chops up the title.
If Zack mispronounces a word, spell it the way it sounds.

## Without the window

```sh
llamatunes --write "a llama in space" --style breakcore -o space.wav
llamatunes --render song.json -o song.wav
llamatunes --help
```

## How it works

| File | Job |
| --- | --- |
| `src/llm.rs` | Prompts, and the JSON schemas llama.cpp holds the model to |
| `src/song.rs` | The song format, and the cleanup that makes any reply playable |
| `src/arrange.rs` | Sections, fills and build-ups; fits syllables to the beat |
| `src/synth.rs` | Drums, bass, chords, lead, effects, and Zack |
| `src/player.rs`, `src/midi.rs` | Live mixing and playback; MIDI export |
| `src/app.rs` | The window |

To change how it writes, edit the two prompts in `src/llm.rs`.

## License

MIT. The fonts in `assets` (Jersey 10, Atkinson Hyperlegible) are under the
SIL Open Font License.
