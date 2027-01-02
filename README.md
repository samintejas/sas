# Signals

Signals is a music app for making whole songs on your computer. You sketch ideas as
regions, shape the sound of every track by connecting modules with cables, and
arrange it all on a timeline.

![The song view: clips to launch on the left, the timeline on the right, the selected track's macros and scopes below](docs/images/song.png)

## What you can do with it

- **Jam, then arrange.** Launch regions and scenes in time with the music, then
  drag them onto the timeline to build the song. Split, move, loop and join
  regions there, and mark out the intro, verse and chorus.
- **Write notes your way.** Draw them in the piano roll, build beats on the
  euclid rings, pick chords that fit the key, or let a generator surprise you
  and keep what you like.
- **Build your own sounds.** Every track is a patch you can open up: synths,
  samplers, drums and effects, joined by cables. Almost any knob can be moved by
  another module, and you can watch the signal in every cable. If you'd rather
  not start from nothing, pick a ready-made sound in the browser.
- **Play real instruments.** Pianos, strings, a french horn, a flute, a harp,
  a guitar, a bass, a drum kit and more, recorded note by note, are in the
  browser. You can also open
  an SFZ instrument, or a folder of recordings, as an instrument of your own.
- **Record.** Play a MIDI keyboard or an MPE controller, or sing into a
  microphone. Record several takes and choose the best bits of each.
- **Work with audio.** Drop in a WAV file and it can follow the song's tempo.
  Change its pitch, slice it up, or turn a melody or a drum loop into notes.
- **Stay in key and in the groove.** Choose a scale and a groove for the song,
  and decide which parts follow them.
- **Mix.** Faders, groups, sends, automation for almost everything, and
  loudness meters.
- **Use your plugins.** CLAP instruments and effects work inside the
  patch. If one crashes, only its own sound stops and the song plays on.
- **Share it.** Export the song as a WAV, as separate stems, or as MIDI.

![A track's patch: notes on the left run through the synth and then its effects, with live scopes on the filter](docs/images/patch.png)

![The euclid editor: each ring is a drum sound, with its steps beside it](docs/images/drums.png)

![The chord builder: a circle of fifths, chords that fit the key, and the progression](docs/images/chords.png)

## Get it running

There is no ready-made download yet, so for now you build Signals yourself. It takes
a few commands, and the first build takes several minutes.

1. Install [Rust](https://rustup.rs) and [Git](https://git-scm.com/downloads).
   On Windows, say yes if the Rust installer offers to add Visual Studio's build
   tools.
2. On Ubuntu or Debian, also install these:

   ```sh
   sudo apt install build-essential pkg-config libasound2-dev libxkbcommon-dev
   ```

3. Download Signals and start it:

   ```sh
   git clone https://github.com/samintejas/sas.git
   cd sas
   cargo run --release -p sat-app
   ```

Run the last command again, from the same folder, whenever you want to open Signals.
To update, run `git pull` there first.

Signals is tested on Linux and Windows. It is meant to run on a Mac too, but that
hasn't been tested yet.

## Your first few minutes

Signals opens with a demo song. Press **Space** to hear it, click around, and change
anything you like. To start your own:

1. Choose **file › new project**.
2. Click **+ track** and pick drums, bass, chords or melody. Each comes with a
   sound and a first region.
3. Click the triangle on a region to play it. Add more tracks and play their regions
   together.
4. Double-click a track's name to open its patch. Turn some knobs while it
   plays, or add a module from the browser on the left.
5. When a row of regions sounds good, drag the scene's name onto the timeline. It
   becomes a section of your song.
6. Press **Ctrl+S** to save, and choose **file › export song as wav** to export it.

## Handy keys

On a Mac, use Cmd instead of Ctrl.

| Key | What it does |
|---|---|
| Space | play and stop |
| R | record |
| C | metronome |
| L | loop on or off |
| 1, 2, 3 | region editor, panel, mixer |
| Tab | open the track's patch, or go back to the song |
| Ctrl+K | find any track, view or command by typing |
| Ctrl+F | search sounds, modules and samples |
| Ctrl+E | split a region |
| Ctrl+J | join regions into one |
| Ctrl+D | duplicate |
| Ctrl+R | rename |
| Ctrl+Z, Ctrl+Y | undo, redo |

The full list, with everything you can click and drag, is in
[keys and mouse](docs/shortcuts.md).

## Good to know

- **Your work is looked after.** Signals saves a backup every two minutes. If it or
  your computer crashes, it offers your unsaved work the next time you open it.
- **Hearing crackles?** Open settings › audio and choose a bigger audio buffer.
- **Running slowly?** Freeze a heavy track with **Ctrl+Shift+F**. It sounds the
  same, and you can unfreeze it at any time.
- **Prefer it dark?** Pick another theme in settings › interface.

Signals is still young. For now:

- It uses your system's default speakers and microphone. To use another audio
  interface, make it the default in your system's sound settings before you open
  Signals.
- It opens WAV, FLAC, AIFF, Ogg Vorbis and MIDI files, but not MP3.
- It opens SFZ instruments, but not SF2, Kontakt or Decent Sampler ones.

If something goes wrong, please
[open an issue](https://github.com/samintejas/sas/issues) and say what you were
doing.

## Credits

The recorded instruments are made from free recordings by generous people:

- The grand piano is the
  [Salamander Grand Piano](https://archive.org/details/SalamanderGrandPianoV3)
  by Alexander Holm, [CC BY 3.0](https://creativecommons.org/licenses/by/3.0/),
  cut and shortened. Please credit Alexander Holm if you publish the recordings
  themselves.
- The drum kit is from
  [Virtuosity Drums](https://github.com/sfzinstruments/virtuosity_drums) by
  Versilian Studios and Karoryfer Samples, the electric bass from
  [Black And Blue Basses](https://github.com/sfzinstruments/karoryfer.black-and-blue-basses)
  and the erhu from
  [AliExpress Erhu](https://github.com/sfzinstruments/aliexpress-erhu), both by
  Karoryfer Samples, and the classical guitar from
  [FreePats](https://github.com/freepats/spanish-classical-guitar), all in the
  public domain (CC0).
- The electric guitar is from
  [tonejs-instruments](https://github.com/nbrosowsky/tonejs-instruments),
  [CC BY 3.0](https://creativecommons.org/licenses/by/3.0/), tuned and evened
  out.
- The zither is from the
  [Versilian Community Sample Library](https://github.com/sgossner/VCSL) and the
  others are from
  [VSCO 2 Community Edition](https://github.com/sgossner/VSCO-2-CE), by Sam
  Gossner and others, in the public domain (CC0).

## For developers

How Signals is built and tested is in [docs/development.md](docs/development.md).
Signals is licensed under MIT or Apache 2.0, whichever you prefer.
