<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo/signals-on-dark.svg">
    <img alt="Signals" src="assets/logo/signals-on-light.svg" width="420">
  </picture>
</h1>

**Make whole songs, and watch every sound take shape.**

Signals is a music app where every sound is something you can open, rewire and
see. Launch ideas like an instrument, connect modules with cables, and turn it
all into a finished song on a timeline.

<!-- VIDEO: when it is final, put it here, above the picture. -->

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/song-dark.png">
  <img alt="The demo song on the timeline: colourful regions in sections from near to home, with automation curves and the mixer below" src="docs/images/song-light.png">
</picture>

*This is "Ember Tide", the demo song. It opens with the app, so you can take it
apart and see how it was made.*

## See the sound

Click a module and live scopes open on everything going in and out of it. Point
at a cable to see what it carries. The pictures keep time with the song, so they
hold still while it plays, and you can pin the ones you like next to your knobs.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/signals-dark.png">
  <img alt="A bass patch: three oscillators run through a ladder filter, with live scopes showing its input, cutoff, pitch and output" src="docs/images/signals-light.png">
</picture>

## Cable anything into anything

Each track is one open patch. Notes, synths, samplers and effects sit on the same
canvas, and a melody travels through it as plain pitch and gate signals you can
follow with your eyes. Let an LFO bend a rhythm, let one track's beat drive
another's melody, or send an effect back into the synth it came from.

## Beats and melodies that play themselves

Spin rhythms on the euclid rings, let the turing module wander through a scale,
or roll dice on any note. Put a cable on their knobs and the pattern keeps
changing. When one plays something you love, copy it to the piano roll and make
it yours.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/euclid-dark.png">
  <img alt="The euclid editor: two rings of hits, with the steps of the picked ring beside them" src="docs/images/euclid-light.png">
</picture>

Pick chords that fit the key from a wheel, lay down a progression, and let an
arpeggiator run with it.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/chords-dark.png">
  <img alt="The chord builder: a circle of fifths, pads of chords that fit the key, and a progression" src="docs/images/chords-light.png">
</picture>

## A guitar with no recordings in it

The guitar is built from vibrating strings, not samples. Play a lead and the notes
hammer on, slide and bend like they do on a real neck. Switch between electric,
steel, nylon and bass, then plug it into the amp and turn up the gain.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/guitar-dark.png">
  <img alt="The modelled guitar with its strings and pick, cabled into an amp and a delay" src="docs/images/guitar-light.png">
</picture>

## Real instruments too

Grand piano, strings, french horn, harp, flute, erhu, a drum kit and more, recorded
note by note and included with the app. Bring your own as well: open an SFZ instrument, or
turn a folder of recordings into something you can play.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/piano-dark.png">
  <img alt="The grand piano with its 120 recordings laid out over the keys" src="docs/images/piano-light.png">
</picture>

## Bend sound out of shape

Turn any recording into a cloud of grains. Put a synth inside a church or a railway
tunnel. Wear it out on old tape. Sweep through wavetables, or start from a
ready-made sound in the browser and hear it on your track straight away.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/colours-dark.png">
  <img alt="Four modules: wavetable, tape, granular and convolution, each drawing its own sound" src="docs/images/colours-light.png">
</picture>

## See where your mix clashes, and fix it

Put your bass and your drums in one spectrum. Wherever they fight over the same
space, the picture glows red and names the track in the way.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/compare-dark.png">
  <img alt="One spectrum with the sub bass, the kick and the kit, glowing red where the kick and the bass clash at 49 Hz" src="docs/images/compare-light.png">
</picture>

Then reach for the parametric EQ, which draws its curve over the live sound. Grab a
point and drag it until everything has room. Any band can move too: let the drums
push a dip into the bass every time they hit.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/eq-dark.png">
  <img alt="The parametric EQ: numbered points on a curve, drawn over the spectrum of a harp" src="docs/images/eq-light.png">
</picture>

## From jam to finished song

- **Perform it.** Launch regions and scenes in time with the music, and record what
  you launch straight onto the timeline.
- **Shape it.** Split, move, loop and join regions, and choose where on
  the timeline an effect or a generator works.
- **Play it in.** Use a MIDI keyboard or an MPE controller, or sing into a microphone
  and keep the best bits of each take.
- **Bend audio to your song.** Recordings can follow the tempo, change pitch, be
  sliced up, or become notes.
- **Mix it.** Groups, sends, loudness meters, and automation for almost every knob.
- **Add your plugins.** CLAP instruments and effects work inside the patch. If one
  crashes, the rest of the song plays on.
- **Share it.** Export a WAV, separate stems, or MIDI.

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
