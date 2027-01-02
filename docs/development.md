# Developing Signals

How Signals is built, tested and rendered. If you only want to make music with it,
start with the [readme](../README.md) and the [shortcuts](shortcuts.md).

Signals is a code name; the crates are named `sat-*`.

The design lives in two documents: the architecture doc (*sat — architecture
(Rust)*) and the clickable prototype canvas (*DAW – first design*). This
repository follows the architecture doc's crate layout and build phases.

## Testing

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
```

Real-time rule: `sat-engine` never allocates, locks or does I/O while
processing. `crates/sat-compile/tests/no_alloc.rs` enforces it by aborting on
any allocation inside the audio path. Golden renders live in
`crates/sat-compile/tests/golden/`; after an intentional sound change,
regenerate them with `SAT_BLESS=1 cargo test -p sat-compile --test golden`.

The app's tests play it at random (`sat-app/src/monkey.rs`); for a long run:
`SAT_MONKEY=0..200 SAT_MONKEY_STEPS=1500 cargo test -p sat-app random_use`. On
Linux you need `libasound2-dev` and `libxkbcommon-dev` to build; the file
dialogs use the desktop portal, with `zenity` as a fallback.

To render a frame without a window (any Vulkan, Metal or DX12 adapter,
including Mesa's lavapipe):

```sh
cargo run --release -p sat-ui --example screenshot -- arrange.png 2         # region panel
cargo run --release -p sat-ui --example screenshot -- mixer.png 2 mixer     # mixer panel
cargo run --release -p sat-ui --example screenshot -- chords.png 2 "arp wanders 1"   # a region by name
cargo run --release -p sat-ui --example screenshot -- grid.png 2 clip grid  # its source grid
cargo run --release -p sat-ui --example screenshot -- ins.png 2 clip instrument  # its instrument grid
cargo run --release -p sat-ui --example screenshot -- fx.png 2 clip fx       # its fx grid
cargo run --release -p sat-ui --example screenshot -- smp.png 2 bells instrument  # the recorded bells
SAT_SOUND="grand piano" SAT_RECORDING=20 cargo run --release -p sat-ui --example screenshot -- multi.png 2 "arp wanders 1" instrument  # a recorded sound (SAT_DOCK=collapsed for more room)
cargo run --release -p sat-ui --example screenshot -- pan.png 2 panel       # quick-tweak panel (SAT_QUICK=cards,fold,large,wide,learn,typing)
cargo run --release -p sat-ui --example screenshot -- sig.png 2 panel grid   # live signals (SAT_SCOPES=click=filter,hover=adsr,pin=lfo)
cargo run --release -p sat-ui --example screenshot -- mac.png 2 macros instrument  # the panel under the patch (SAT_DOCK=collapsed,max,focus,noleft for other layouts)
cargo run --release -p sat-ui --example screenshot -- ses.png 2 clip session  # session view
```

## Listening

```sh
cargo run -p sat-compile --example render_reference -- reference_song.wav
```

renders the reference song that the golden tests null-test against.

```sh
cargo run --release -p sat-compile --example guitars -- <folder>
```

plays phrases on the modelled guitar (`sat_dsp::guitar`) through the amplifier
(`sat_dsp::amp`) and writes a WAV of each. How long the guitar's partials ring
and how its lows and highs balance were set from recordings of real guitars.

## The website

`website/` holds the site: pages, guide and module reference. `python3
website/build.py` puts it together in `website/dist`, as plain files for any
host, and fails on links that lead nowhere. After adding or changing a module:

```sh
cargo run --release -p sat-ui --example site_data -- <folder>
```

writes `modules.json` (copy it to `website/data.json`) and a picture of every
module (WebP copies go in `website/static/img/modules`). What the site says
about each module and knob is in `website/words.py`.

## Running the app

```sh
cargo run --release -p sat-app            # opens the demo set
cargo run --release -p sat-app -- my.signals  # opens a project bundle
cargo run --release -p sat-app -- --export song.wav my.signals          # renders it without a window
cargo run --release -p sat-app -- --export loop.wav --loop --rate 44100  # the demo's loop range
cargo run --release -p sat-app -- --stems out my.signals                # a WAV for each group, track and return (--tracks: every track)
```

Exports are 32-bit float WAV at 48 kHz unless `--rate` says otherwise (from
the app: the device's rate).

Audio plays through the system's default output with a 1024-frame buffer
(about 21 ms at 48 kHz). Settings › audio changes it (128 to 2048, or auto
for the device's own choice, which through PipeWire's ALSA plugin is often
too short and drops out) and shows dropouts since the output opened, the
audio callback's load and whether it got real-time priority; the status bar
counts dropouts too. On Linux real-time priority needs an rtprio limit, which
most distributions give the `audio` or `pipewire` group. To see how much of
the budget the demo set takes, per callback size:
`cargo run --release -p sat-ui --example audio_load -- 256`.

## Crates

| Crate | What it does | State |
|---|---|---|
| `sat-time` | ticks (960 PPQ), tempo map with step and linear ramps, meter map, quantisation | done |
| `sat-doc` | entities, `Op` reducer, transactions, undo with gestures, project bundle | done |
| `sat-dsp` | oscillators (polyBLEP), state-variable filter, ADSR, noise, drum voices, a modelled guitar, a guitar amplifier and cabinet, gain and pan laws, biquads, eq, parametric eq, compressor, delay, reverb, saturation, limiter, time stretching and pitch shifting, notes from audio | in progress |
| `sat-engine` | flat schedule, mixer strips, test synth, patchable voice instrument, drum synth, sampler, audio region playback with fades and crossfades, session region launching, fx chains, automation, loop, lock-free commands, schedule swap with state carry-over, offline render | done (single-threaded) |
| `sat-compile` | document → schedule: track tree, solo, sends, placements and looping regions, audio region comps, instrument patches, samplers and fx chains from their grids, live parameter mapping, offline render with tail, stems | done |
| `sat-disk` | WAV import and export (hound), FLAC, AIFF and Ogg Vorbis import (symphonia), SFZ instruments and folders of recordings, the open project's pool of decoded sounds, writing sounds into the bundle, waveform peaks | in progress |
| `sat-library` | the recorded instruments that come with the app, as Ogg Vorbis files and an SFZ file each; reading SFZ and note names in file names | done |
| `sat-modules` | built-in modules and their parameter specs: source modules (which editor each opens, the euclid generator, the drum kit, the hand-edit layer), instrument and fx modules, the default voice patch, fx chains and insertion, patching rules | in progress |
| `sat-theme` | Dots design tokens (`assets/dots/tokens.json`) generated into a Rust `Palette`, the app's themes (`Look`), plus spacing, radius and type scales | done |
| `sat-ui` | vello + parley painter, top bar, arrange view, source grid, piano roll, step editors, mixer, shared controls (faders, knobs, meters), hit-testing, headless GPU rendering | in progress |
| `sat-plug` | CLAP hosting: host processes, the shared-memory block exchange with a time budget, notes and song position, plugin windows, crash and hang detection, finding installed plugins, the test plugins | in progress |
| `sat-testplug` | the test plugins as a `.clap` library | done |
| `sat-app` | the `signals` binary: winit window, vello surface, cpal output running the engine, mixing gestures with undo, open / save / autosave, WAV and stem export (also headless), MIDI file import and export | in progress |

## How each part works

Phase 1 (headless core) is done; its gate passes single-threaded (see below).
Phase 2 (shell + arrange) is done: the app opens, plays, mixes and saves a
project file end to end. Phase 3 (source grid) is done: notes are edited
in the piano roll or the euclid sequencer (any number of lanes, with hand
edits over them) and heard while the set plays, and each track's source grid shows its
modules. A track has one patch. A region (`Clip` in the code) holds the notes,
chords, drawn steps and lanes, and blocks: a module with a row (`Module::row`)
is enabled only where the region has a block for it (`Clip::blocks`,
`sat_modules::blocks`), one without a row always. Note makers get rows as soon
as a track has several. A block says where in what the module makes it starts,
so moving or cutting it keeps its notes.
Effects and modulators (lfo, random, clock, steps, follower) can have a row too
(`blocks::can_row`). The engine turns those on and off at the very sample
(`sat_engine::TrackRows`, in the arrangement and for launched clips): an effect
fades over 5 ms against the sound it hears, echoes, reverbs and plugins stop
hearing it and ring out, and a modulator starts over at its block's left edge
and is 0 outside. With the song stopped every module works.
A note module puts out the signals it makes, each on its own output: pitch,
gate and velocity (a switch adds pan, pressure and slide), and a euclid also a
gate for each ring. They are ordinary control cables into the instrument: one
cable carries every note of a chord, a voice for each, and only what is cabled
is heard. No gate means silence, no pitch leaves a fixed note, and a gate is as
high as the note is strong, so a drum needs only a gate. A gate into an adsr, a
string or an instrument starts a voice; a vca's cv does so where nothing else
is gated. `sat_modules::wires` says what is cabled to what.
Note processors (transpose, scale, chord, arp, chance, velocity, merge) chain
between the note makers and the instrument: the region plays the chain's
output while its editor edits the notes at the head of the chain.
The chord builder is a source that plays a chord progression in a key,
like a chord-progression plugin: each region holds its own progression,
stored relative to the key (diatonic chords by scale degree, so they follow
the scale; borrowed chords fixed), and the key is the project's or its own.
Its editor has a circle of fifths (the key's chords lit, the best next ones
marked), the key's triads, sevenths and ninths and the chords borrowed from
the parallel key as pads, a bar under each pad for how well it follows the
current chord, sixteen common progressions to lay over the region, and the
progression with the notes each chord plays, to select, invert, move an
octave, lengthen or remove. Its choices and knobs set voicing (close, drop 2,
drop 3, spread, open), the rhythm (held, pulsed, off-beat, charleston, push,
arps), strum, a bass note, voice leading (smooth), octave, gate, velocity and
swing. A chord plays live while held (and with write on, is added or replaces
the selected chord); keys 1 to 7 play the triads, with shift the sevenths,
with alt the borrowed chords and with both the ninths. The region's settings
write its chords down in a piano roll as notes.
Any signal moves any knob or choice of a note module. Notes are worked out
ahead of time as long as nothing does. Once a signal moves a knob behind a
source, the modules behind it run with the song instead (`sat_modules::run`,
called by the engine through its `LiveNotes`): every 32 samples they work out
which notes start, with each knob where its signals have it then, however many
knobs there are. With the knobs at rest they play what is worked out ahead.
Phase 4 (instrument + fx grids) is done: each track's instrument grid is a
patchable voice (vco, noise, mixer, filter, adsr, vca, lfo, voice out,
ring mod, wavefolder, and control utilities: cv mix, attenuverter, quantizer,
sample and hold, slew, random, comparator, logic, clock divider)
that every voice runs, a drum synth that plays drums by pitch, or a sampler
that plays a WAV repitched from its root note (gate, one shot or loop, with a
start point, a crossfaded loop point and an envelope); every
track's fx grid (eq, parametric eq, comp with side chain, gate with key input, drive,
tape, crush, filter, chorus, flanger, phaser, tremolo/auto-pan, ring mod, delay,
reverb, convolution, utility, limiter, split and mix) runs between its sound and its strip, buses and the
master included. The way into the effects ("in") takes one cable, as every audio
input does: a second sound cabled or added there brings a mix (up to eight
inputs, a level each) in front of it, and the next ones open inputs on that
mix. A voice out is heard without a cable while nothing else goes in. Every grid has 16 macros: each drives one or more of its
grid's parameters over a range. The bottom panel's quick-tweak row shows the
selected track's macros next to its scopes, spectrums, level histories,
stereo images, tuners and notes, which are fx modules that let the sound through as it is. A scope, spectrum or
level history takes up to eight signals (`sat_modules::compare`): the first
goes through, the others are only shown, and other tracks come in through a
send and a receive. The curve of the parametric eq that shapes the sound in
front (`compare::eq`) is drawn and dragged over the spectrum. Knobs,
macros and bypass switches change the sound live while it plays. The demo song, Ember Tide,
is made with the app's own modules and the recorded instruments that come with
it; this is the phase 4 gate. Sounds live in the bundle's `audio/` folder; an
imported sound is copied there when the project is saved. Phase 5 (session +
recording) has started with the session view: a region launcher where scenes
are rows and tracks and groups are columns. Regions, scenes and groups launch
on the next bar (inside the loop when it is on), and a track that has
launched a region follows the session until "back to arrangement". Each region
has its own launch settings, on the region's settings card: its mode
(trigger, gate, toggle, repeat), how long a launch waits (the project's
setting or its own), legato (it comes in where the region it replaces had got
to) and a follow action: after so many loops or bars, one of two actions
picked by chance (play on, stop, again, previous, next, first, last, any,
other, or a scene's region). Next and the like stay among the neighbouring
slots of the track, with no empty slot between. A region can sit in several
slots and places as linked copies, marked with a link: an edit to one shows
in all, until it is made unique. Audio
regions hold takes of the same passage and a comp that picks which take plays
where: each comp boundary is an equal-power crossfade (20 ms by default) and
the region has its own fades. In the arrange view an audio region shows its
comped waveform with its crossfades and fade handles, and its takes in lanes
underneath; swiping a lane comps that take in. Recording
captures the default input onto the armed tracks: each pass becomes a take,
and with the loop on every time round the loop is another take of the same
region, comped in where it was sung. Selecting an audio region shows its comp
in the bottom panel with its gain, fades and crossfade time. Setting
`SAT_INPUT_WAV=some.wav` records from that file (played in real time)
instead of a device, for headless runs. A track hears its input through its
fx and strip when its monitor switch (in the mixer) is
on "in", or on "auto" while it is armed and the transport is stopped or
recording. Recording adds a recorder module to the track's source grid
(its `input` picks both input channels or one) and wires new regions to it;
takes are shifted by the input and output latency the device reports, so
they line up with what was heard. Phase 5 is done. Phase 6 (generative +
export) has started with export: the File menu (or `signals --export`) renders the song
offline to a WAV file, running on past the last region until reverb and delay
tails fall silent, or the loop range. The render runs
the engine exactly as playback does, so it matches what was heard sample for
sample whatever block size the audio device asked for (automation is
evaluated per sample, not per block). The turing generator is a looping
shift register of seeded random bits: `change` is the chance that the bit
coming round flips (0 locks the phrase, 1 inverts it each time round), and
the register picks pitches from a scale over a range and whether each step
plays (`dens`). The phrase a
region starts with comes from the project seed and the region; each time round
the register goes on from what it has become, and with `reseed` on every time
round plays a fresh phrase. All dice (turing, random arp, chance, velocity
and groove `random`, song-synced random) also depend on `Document::take`:
the app starts a new take on every play and a new lap when the song loops
(no edit, never saved), so what is drawn, played, consolidated and exported
agree until the next play. Launched regions have up to 64 passes worked out
ahead (`sat_modules::dice`) and go on through them, also when launched again.
Its step
editor shows each step's pitch, and hand edits and clear work as on
the euclid. Ctrl+Shift+F (or "freeze"
in the palette) freezes the selected track: its sources are rendered
through its fx into the bundle's `freeze/` folder and played in place of
them, which spares the CPU and sounds the same (fader, pan, sends and
automation stay live). The patch is kept, so Ctrl+Shift+F again unfreezes it.
Monitored input passes through a small cushion between the input and
output clocks, so it no longer crackles when their buffer sizes differ, and
audio regions fade out over 5 ms when the transport stops in them. Phase 6 is
done.

Phase 7 (plugins): CLAP instruments and effects. The browser's plugins
folder lists the installed ones (found in the usual folders and in
`CLAP_PATH`, in the background and remembered between runs), by instruments
and effects; "add a plugin file…", or dropping one on the window, takes one from
anywhere else. A plugin is a
module in the patch like any other. An instrument plays the track's notes
with their bends, pressure and slide, takes the place of a synth patch, and
sits beside samplers; effects go anywhere in the fx. "window" on the card
opens the plugin's own window, which stays above the app. The card has knobs
for its first seven parameters; right-click one to have it turn the parameter
last moved in the window, or any other. The knobs can be automated and
modulated like the rest. What is done in a window can be undone, and is in
saves, autosaves and presets.
Plugins never load in the app. Each runs in a host process (`sat-plughost`,
or the app re-run as `signals --plughost`) and swaps audio with the engine
through shared memory in the same block, so hosting adds no latency. If the
host has not answered within half a block, that block is silent (a dropout)
and the set carries on. A plugin that crashes or hangs leaves its module
silent and says so on its card, while the rest of the set keeps playing;
click it to start it again as it was. The `sat-testplug` crate builds test
plugins (a gain that panics, aborts, hangs or leaks on request, and a small
synth with a window) as a real `.clap` library;
they are also built into the host as `builtin:crash-test` and `builtin:synth-test`.
A plugin's state is a file named after its contents, and the document holds
the name; projects keep the states they use in the bundle's `plugins/`
folder. Export and freeze render through hosts of their own, started for the
render with the live plugins' current state, which wait for every block
instead of dropping late ones, so plugins are in the render as they are
heard. Each plugin module has its own host process. On Linux plugin windows
need X11 (or Xwayland). Not there yet: side-chain inputs, more than one
stereo output, and a plugin's own notes. The gate test
(`cargo test -p sat-plug --test gate`) plays a set with the crash-test
plugin on one track, makes it panic and then hang mid-song, and checks that
every block still arrives on time and the other tracks play on. The arrange view, piano roll and mixer from
the prototype are drawn with vello; the engine plays through the default
audio device and feeds live per-track meters.

Sound design: next to the vco (which has pulse width and a hard sync input)
the voice patch has a wavetable oscillator (eight built-in tables, or a WAV of
your own dropped on it, with a position to sweep and its own unison), a
granular oscillator (any recording as a cloud of short grains, where it is
read, how fast and at what pitch apart, so it can stand still), a unison
oscillator (a stack of detuned voices spread in stereo), an fm
operator (ratio, feedback, an amp input for its envelope) and a plucked
string that can also be driven by audio; noise comes in colours. All are band
limited.

A note can move while it sounds: the piano roll's bend, press and
slide lanes draw a curve across each note (bends show over the notes too),
which leave it as its pitch, pressure and slide signals. The sampler
and the 808 follow the bend; pressure and slide need a voice patch, and the
drum rack ignores all three. The guitar follows all three in its own way: a
bend pushes the string, pressure is vibrato, and slide rests the palm on the
strings. MPE controllers play the same three per finger,
and what they do is recorded into the notes' curves, thinned to a few points.
A plain keyboard's pitch wheel (two semitones) and aftertouch move every note
it holds. One pitch held by two fingers at once counts as one note.

Multisampler: a module that plays one recording out of many. Each recording
(`KeyZone` in `sat-doc`) says which keys and velocities it answers, its own
note, tuning, gain and side, where it starts and loops, and whether it plays
when a key is let go. Recordings of one choke group cut each other off, as a
closed hi-hat does an open one. Recordings with the same keys and velocities are takes of
one note, and `takes` says how they change. The engine (`multi.rs` in
`sat-engine`) gets a `KeyMap` made once by `sat-compile`, so picking a recording
on the audio thread allocates nothing. The layers follow the velocity of each
note, or the `dynamics` knob (and its cable) when `layers` is set to it, and
`blend` fades between them. A song in code puts one on a track with
`library::play_recorded(doc, track, keymap::recorded("harp")?)`, or
with the ops of a sound in `library::SOUNDS`.

The recorded instruments are built into the app (27 MB). A song names their
files as `library/…` and does not copy them, and the app reads them beside
playback when a song starts to use them; recordings a user adds are copied into
the song. All are kept in memory whole. Each folder in
`crates/sat-library/instruments` says in `about.txt` where its recordings come
from and their licence, which must allow sharing them. `tools/prepare.py` cuts
them from the originals and `tools/even.py` evens the loudness of their notes;
the french horn's map was corrected by hand afterwards.

Mixing: send levels are automated like any other parameter, with a lane in
the arrangement, and a send can be taken before or after the fader. Modules that look ahead (the limiter, and
plugins that report a delay) are compensated: every other path waits for the
slowest one, automation, the metronome and recordings are placed to match,
and an export starts on the first beat. The settings show the total. Two
delays are not compensated: the fixed 64 samples of the track to track
send / receive modules and of cables from the fx back to the instrument, and
a plugin that changes its delay while it runs (it is read when the plugin
loads). Meters show peak (with a hold line) and rms, a clip light that stays
on, and the highest peak so far; the master's strip shows its
momentary, short-term and integrated loudness (LUFS, ITU-R BS.1770) and its
true peak. A VCA is a fader without audio of its own: it moves the level of
every track assigned to it, along with its gain lane, mute and solo, and the
tracks' own faders stay where they are. Post-fader sends follow it. A track
is on one VCA at most, and VCAs do not nest.

A warped audio region follows the tempo in one of four ways. `beats` plays
grains that start again at every hit, for drums and loops; on long notes it
is rough. `tones` is for one voice (a vocal, a bass), `complex` for chords
and whole mixes; both keep hits sharp. `repitch` changes the speed like a
tape. The first three also shift the pitch by up to 24 semitones either way,
in cents with Shift. Voices shifted far sound smaller or bigger, since
formants move along. `tones` and `complex` are rendered in the background
after an edit: until they are ready the region plays as `beats` does and its
editor says "stretching…". An export waits for them.

A `.wav` dropped on the arrangement becomes an audio region at the insert
point: on the selected track if that holds audio regions or nothing yet, else
on a new one. A tempo in its name ("break 96bpm.wav") warps it to the
song's. A `.mid` becomes a track for each channel that plays, channel 10 a
drum rack, with pitch wheel, aftertouch, pedal and MPE kept in the notes; a
project without regions takes the file's tempo and time signatures as well.
Export midi writes the arrangement the other way, generated notes included,
and tracks whose notes bend or slide as MPE. Audio to midi writes down what
an audio region plays on a new track: a melody (with its bends, if asked for),
chords, or drum hits as kick, snare and hats. One clean voice comes out
best; chords and full mixes want checking by ear.

Stems are the song's parts as WAV files of equal length, rendered in one
pass: either what the master mixes (groups as one, returns on their own),
which add up to the song before the master's fx and fader, or every track on
its own without its group's fx. Silent parts get no file.

## Safety nets

Edits are autosaved every two minutes, and on quit or before opening another
project, into the bundle's `backups/` folder (the last 10 are kept); a project
that was never saved autosaves under your data folder (`signals/autosave/`). Work
left unsaved by a crash, a power cut or a quit is offered when the app next
starts, and stays in the File menu until it is saved. If something goes wrong
inside while you work, the action it happened in is dropped, the work is
autosaved and the app carries on; details go to `crash.log` in the data folder.

If the audio device goes away (unplugged, or the sound server restarts),
playback stops where it is and the app looks for a device until there is one
again. A track whose sound runs away (endless feedback, a broken number, a bug
in an effect) is silenced on its own, started again, and named in the status
bar; the other tracks play on.

Audio is written to disk as it is recorded (`signals/takes/` in your data folder).
A recording cut off by a crash or a power cut is offered when the app next
starts, and goes back to where it was made. Notes being recorded are not kept
this way.

Exports and freezing run in the background while you play and edit, one after
the other, on the project as it was when you asked. The bottom bar shows how
far they are; its cross stops the one running.

## Phase 1 gate

`cargo run --release -p sat-compile --example budget` renders a 64-track set
(8 groups, two returns, every track playing 4-note chords through the test
synth with gain automation and two sends) at 48 kHz / 128 samples. On a
4-core cloud VM it averages about 14% of the 2.7 ms block (target ≤ 70%) and
compiles in under 2 ms (target ≤ 10 ms); CI runs it on every push. The same
set runs under the no-allocation check. The engine is still single-threaded:
the worker pool from the architecture doc comes in when real modules make
tracks heavy enough to need it.

## Build phases

Each phase ends with a gate you can run.

1. **Core model + engine** (headless): `sat-doc`, `sat-time`, `sat-engine`, golden-render tests.
   Gate: 64 test tracks inside budget, zero allocations.
2. **Shell + arrange**: app shell, timeline, mixer, groups, loop, autosave. Gate: open, play and mix a project file end to end.
3. **Source grid**: modules, clip dock, patterns, piano roll, euclid. Gate: edit a region in the bottom panel and hear it change.
4. **Instrument + fx grids**: built-in synth, sampler and fx modules, macros. Gate: a full song made with built-in modules only.
5. **Session + recording**: scenes, recorder module, takes, comps, fades, crossfades. Gate: record, comp and crossfade a vocal.
6. **Generative + export**: seeded generators, hand-edit layer, freeze, offline render. Gate: export matches the last playback sample for sample.
7. **Plugin hosting** (CLAP). Gate: a plugin crash leaves the set playing.

## The document in one paragraph

A project is one immutable `Document` held in persistent maps (`im`), so a
clone is free and undo just keeps earlier versions. Every change is an `Op`
that carries the ids it creates, so op lists replay exactly. `History::apply`
runs a list of ops as one all-or-nothing transaction and reports a `Change`
per op: value changes go to the engine as parameter events, structural ones
trigger a recompile. Projects save as a `name.signals/` bundle whose
`project.signals` is versioned, zstd-compressed JSON.
