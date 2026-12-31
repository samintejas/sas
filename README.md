# sat

A digital audio workstation built around grids: every track owns a source grid,
an instrument grid and fx grids, and arrange and session play the same clip
objects. Written in Rust.

The design lives in two documents: the architecture doc (*sat — architecture
(Rust)*) and the clickable prototype canvas (*DAW – first design*). This
repository follows the architecture doc's crate layout and build phases.

## Status

Phase 1 (headless core) is done; its gate passes single-threaded (see below).
Phase 2 (shell + arrange) is done: the app opens, plays, mixes and saves a
project file end to end. Phase 3 (source grid) is done: notes are edited
in the piano roll or the euclid sequencer (any number of lanes, with hand
edits over them; it replaced the drum sequencer) and heard while the set plays, and each track's source grid shows its
modules. Every clip owns its note modules: a new clip or a copy gets its own to
change, while the instrument and the effects belong to the track.
Note processors (transpose, scale, chord, arp, chance, velocity, merge) chain
between a source and its clip: the clip plays the chain's output while its
editor edits the notes at the head of the chain.
The chord builder is a source that plays a chord progression in a key,
like a chord-progression plugin: each clip holds its own progression,
stored relative to the key (diatonic chords by scale degree, so they follow
the scale; borrowed chords fixed), and the key is the project's or its own.
Its editor has a circle of fifths (the key's chords lit, the best next ones
marked), the key's triads, sevenths and ninths and the chords borrowed from
the parallel key as pads, a bar under each pad for how well it follows the
current chord, sixteen common progressions to lay over the clip, and the
progression with the notes each chord plays, to select, invert, move an
octave, lengthen or remove. Its choices and knobs set voicing (close, drop 2,
drop 3, spread, open), the rhythm (held, pulsed, off-beat, charleston, push,
arps), strum, a bass note, voice leading (smooth), octave, gate, velocity and
swing. A chord plays live while held (and with write on, is added or replaces
the selected chord); keys 1 to 7 play the triads, with shift the sevenths,
with alt the borrowed chords and with both the ninths. The clip's settings
write its chords down in a piano roll as notes.
Phase 4 (instrument + fx grids) is done: each track's instrument grid is a
patchable voice (note in, vco, noise, mixer, filter, adsr, vca, lfo, voice out,
ring mod, wavefolder, and control utilities: cv mix, attenuverter, quantizer,
sample and hold, slew, random, comparator, logic, clock divider)
that every voice runs, a drum synth that plays drums by pitch, or a sampler
that plays a WAV repitched from its root note (gate, one shot or loop, with a
start point, a crossfaded loop point and an envelope); every
track's fx grid (eq, comp with side chain, gate with key input, drive,
crush, filter, chorus, flanger, phaser, tremolo/auto-pan, ring mod, delay,
reverb, utility, limiter, split and mix) runs between its sound and its strip, buses and the
master included. Every grid has 16 macros: each drives one or more of its
grid's parameters over a range. The bottom panel's quick-tweak row shows the
selected track's macros next to its scopes, spectrums, level histories,
stereo images, tuners and notes, which are fx modules that let the sound through as it is. Knobs,
macros and bypass switches change the sound live while it plays. The demo song is made with
built-in modules only, down to its guitars and the leads that sing its tune;
this is the phase 4 gate. Sounds live in the bundle's `audio/` folder; an
imported sound is copied there when the project is saved. Phase 5 (session +
recording) has started with the session view: a clip launcher where scenes
are rows and tracks and groups are columns. Clips, scenes and groups launch
on the next bar (inside the loop when it is on), and a track that has
launched a clip follows the session until "back to arrangement". Each clip
has its own launch settings, on the clip's settings card: its mode
(trigger, gate, toggle, repeat), how long a launch waits (the project's
setting or its own), legato (it comes in where the clip it replaces had got
to) and a follow action: after so many loops or bars, one of two actions
picked by chance (play on, stop, again, previous, next, first, last, any,
other, or a scene's clip). Next and the like stay among the neighbouring
slots of the track, with no empty slot between. A clip can sit in several
slots and places as linked copies, marked with a link: an edit to one shows
in all, until it is made unique. Audio
clips hold takes of the same passage and a comp that picks which take plays
where: each comp boundary is an equal-power crossfade (20 ms by default) and
the clip has its own fades. In the arrange view an audio clip shows its
comped waveform with its crossfades and fade handles, and its takes in lanes
underneath; swiping a lane comps that take in. Recording
captures the default input onto the armed tracks: each pass becomes a take,
and with the loop on every time round the loop is another take of the same
clip, comped in where it was sung. Selecting an audio clip shows its comp
in the bottom panel with its gain, fades and crossfade time. Setting
`SAT_INPUT_WAV=some.wav` records from that file (played in real time)
instead of a device, for headless runs. A track hears its input through its
fx and strip when its monitor switch (in the mixer) is
on "in", or on "auto" while it is armed and the transport is stopped or
recording. Recording adds a recorder module to the track's source grid
(its `input` picks both input channels or one) and wires new clips to it;
takes are shifted by the input and output latency the device reports, so
they line up with what was heard. Phase 5 is done. Phase 6 (generative +
export) has started with export: Ctrl+R (or `sat --export`) renders the song
offline to a WAV file, running on past the last clip until reverb and delay
tails fall silent, and Ctrl+Shift+E renders the loop range. The render runs
the engine exactly as playback does, so it matches what was heard sample for
sample whatever block size the audio device asked for (automation is
evaluated per sample, not per block). The turing generator is a looping
shift register of seeded random bits: `change` is the chance that the bit
coming round flips (0 locks the phrase, 1 inverts it each time round), and
the register picks pitches from a scale over a range and whether each step
plays (`dens`). Its seed comes from the project seed and the clip, so it
plays and exports the same every time; with `reseed` on, every time round a
looping clip plays a fresh phrase from (clip seed, loop count). Its step
editor shows each step's pitch, and hand edits, clear and bake work as on
the euclid. Ctrl+Shift+F (or "freeze"
in the palette) freezes the selected track: its sources are rendered
through its fx into the bundle's `freeze/` folder and played in place of
them, which spares the CPU and sounds the same (fader, pan, sends and
automation stay live). The patch is kept, so Ctrl+Shift+F again unfreezes it.
Monitored input passes through a small cushion between the input and
output clocks, so it no longer crackles when their buffer sizes differ, and
audio clips fade out over 5 ms when the transport stops in them. Phase 6 is
done.

Phase 7 (plugins): CLAP and VST3 instruments and effects. The browser's plugins
folder lists the installed ones (found in the usual folders and in
`CLAP_PATH`, in the background and remembered between runs), by instruments
and effects; "add a plugin file…", or dropping one on the window, takes one from
anywhere else. One installed in both formats is listed once, as CLAP. A plugin is a
module in the patch like any other. An instrument plays the track's notes
with their bends, pressure and slide, takes the place of a synth patch, and
sits beside samplers; effects go anywhere in the fx. "window" on the card
opens the plugin's own window, which stays above the app. The card has knobs
for its first seven parameters; right-click one to have it turn the parameter
last moved in the window, or any other. The knobs can be automated and
modulated like the rest. What is done in a window can be undone, and is in
saves, autosaves and presets.
Plugins never load in the app. Each runs in a host process (`sat-plughost`,
or the app re-run as `sat --plughost`) and swaps audio with the engine
through shared memory in the same block, so hosting adds no latency. If the
host has not answered within half a block, that block is silent (a dropout)
and the set carries on. A plugin that crashes or hangs leaves its module
silent and says so on its card, while the rest of the set keeps playing;
click it to start it again as it was. The `sat-testplug` crate builds test
plugins (a gain that panics, aborts, hangs or leaks on request, and a small
synth with a window) as a real `.clap` library, which is a small VST3 synth
too; the CLAP ones are also built into the host as `builtin:crash-test` and `builtin:synth-test`.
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
unison oscillator (a stack of detuned voices spread in stereo), an fm
operator (ratio, feedback, an amp input for its envelope) and a plucked
string that can also be driven by audio; noise comes in colours. All are band
limited. A note can move while it sounds: the piano roll's bend, press and
slide lanes draw a curve across each note (bends show over the notes too),
which note in sends into the patch as pitch, pressure and slide. The sampler
and the 808 follow the bend; pressure and slide need a voice patch, and the
drum rack ignores all three. MPE controllers play the same three per finger,
and what they do is recorded into the notes' curves, thinned to a few points.
A plain keyboard's pitch wheel (two semitones) and aftertouch move every note
it holds. One pitch held by two fingers at once counts as one note.

Mixing: send levels are automated like any other parameter, with a lane in
the arrangement and automation clips in the launcher, and a send can be
taken before or after the fader. Modules that look ahead (the limiter, and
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

A warped audio clip follows the tempo in one of four ways. `beats` plays
grains that start again at every hit, for drums and loops; on long notes it
is rough. `tones` is for one voice (a vocal, a bass), `complex` for chords
and whole mixes; both keep hits sharp. `repitch` changes the speed like a
tape. The first three also shift the pitch by up to 24 semitones either way,
in cents with Shift. Voices shifted far sound smaller or bigger, since
formants move along. `tones` and `complex` are rendered in the background
after an edit: until they are ready the clip plays as `beats` does and its
editor says "stretching…". An export waits for them.

A `.wav` dropped on the arrangement becomes an audio clip at the insert
point: on the selected track if that holds audio clips or nothing yet, else
on a new one. A tempo in its name ("break 96bpm.wav") warps it to the
song's. A `.mid` becomes a track for each channel that plays, channel 10 a
drum rack, with pitch wheel, aftertouch, pedal and MPE kept in the notes; a
project without clips takes the file's tempo and time signatures as well.
Export midi writes the arrangement the other way, generated notes included,
and tracks whose notes bend or slide as MPE. Audio to midi writes down what
an audio clip plays on a new track: a melody (with its bends, if asked for),
chords, or drum hits as kick, snare and hats. One clean voice comes out
best; chords and full mixes want checking by ear.

Stems are the song's parts as WAV files of equal length, rendered in one
pass: either what the master mixes (groups as one, returns on their own),
which add up to the song before the master's fx and fader, or every track on
its own without its group's fx. Silent parts get no file.

| Crate | What it does | State |
|---|---|---|
| `sat-time` | ticks (960 PPQ), tempo map with step and linear ramps, meter map, quantisation | done |
| `sat-doc` | entities, `Op` reducer, transactions, undo with gestures, project bundle with migrations | done |
| `sat-dsp` | oscillators (polyBLEP), state-variable filter, ADSR, noise, drum voices, gain and pan laws, biquads, eq, compressor, delay, reverb, saturation, limiter, time stretching and pitch shifting, notes from audio | in progress |
| `sat-engine` | flat schedule, mixer strips, test synth, patchable voice instrument, drum synth, sampler, audio clip playback with fades and crossfades, session clip launching, fx chains, automation, loop, lock-free commands, schedule swap with state carry-over, offline render | done (single-threaded) |
| `sat-compile` | document → schedule: track tree, solo, sends, placements and looping clips, audio clip comps, instrument patches, samplers and fx chains from their grids, live parameter mapping, offline render with tail, stems | done |
| `sat-disk` | WAV import and export (hound), the open project's pool of decoded sounds, writing sounds into the bundle, waveform peaks | in progress |
| `sat-modules` | built-in modules and their parameter specs: source modules (which editor each opens, the euclid generator, the drum kit, the hand-edit layer), instrument and fx modules, the default voice patch, fx chains and insertion, patching rules | in progress |
| `sat-theme` | Dots design tokens (`assets/dots/tokens.json`) generated into a Rust `Palette`, the app's themes (`Look`), plus spacing, radius and type scales | done |
| `sat-ui` | vello + parley painter, top bar, arrange view, source grid, piano roll, step editors, mixer, shared controls (faders, knobs, meters), hit-testing, headless GPU rendering | in progress |
| `sat-plug` | CLAP and VST3 hosting: host processes, the shared-memory block exchange with a time budget, notes and song position, plugin windows, crash and hang detection, finding installed plugins, the test plugins | in progress |
| `sat-testplug` | the test plugins as a `.clap` and `.vst3` library | done |
| `sat-app` | the `sat` binary: winit window, vello surface, cpal output running the engine, mixing gestures with undo, open / save / autosave, WAV and stem export (also headless), MIDI file import and export | in progress |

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
3. **Source grid**: modules, clip dock, patterns, piano roll, drum seq, euclid. Gate: edit a clip in the bottom panel and hear it change.
4. **Instrument + fx grids**: built-in synth, sampler and fx modules, macros. Gate: a full song made with built-in modules only.
5. **Session + recording**: scenes, recorder module, takes, comps, fades, crossfades. Gate: record, comp and crossfade a vocal.
6. **Generative + export**: seeded generators, hand-edit layer, freeze, offline render. Gate: export matches the last playback sample for sample.
7. **Plugin hosting** (CLAP and VST3). Gate: a plugin crash leaves the set playing.

## The document in one paragraph

A project is one immutable `Document` held in persistent maps (`im`), so a
clone is free and undo just keeps earlier versions. Every change is an `Op`
that carries the ids it creates, so op lists replay exactly. `History::apply`
runs a list of ops as one all-or-nothing transaction and reports a `Change`
per op: value changes go to the engine as parameter events, structural ones
trigger a recompile. Projects save as a `name.sat/` bundle whose
`project.sat` is versioned, zstd-compressed JSON.

## Running the app

```sh
cargo run --release -p sat-app            # opens the demo set
cargo run --release -p sat-app -- my.sat  # opens a project bundle
cargo run --release -p sat-app -- --export song.wav my.sat          # renders it without a window
cargo run --release -p sat-app -- --export loop.wav --loop --rate 44100  # the demo's loop range
cargo run --release -p sat-app -- --stems out my.sat                # a WAV for each group, track and return (--tracks: every track)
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

| Keys and mouse | Does |
|---|---|
| Space, Shift+Space, Home, `l` | play, or stop and go back to where play started (clicking the ruler while playing moves that point); pause where it is; back to the start; loop on / off. Settings › editing swaps Space and Shift+Space |
| top bar: play, stop, record, loop, metronome | play / pause, stop (again: back to the start), record onto the armed tracks (arming the selected track if none is; starts the transport; again: stop recording, keep playing), loop on / off, clicks on / off; right-click record or the metronome for count-in, record quantize and overdub |
| top bar: drag the tempo, double-click it | change the tempo at the playhead (Shift: hundredths); type one (a bare number in the palette is a tempo) |
| an armed track's in / auto / off | monitor its input always, while stopped or recording, or never |
| audio clip panel: drag gain, fade in, fade out, xfade, bpm or pitch up / down, double-click | change it (shift for fine steps), reset it |
| Ctrl+K (Cmd+K), or the top bar's search icon | the command palette: type part of a track's name and what to open (`bass fx`, `vox ins`, `mixer`, `96` for a tempo), arrows and Enter to run |
| 1, 2, 3, 4, or the bottom bar's buttons | show the clip editor, the quick-tweak panel or the mixer in the bottom panel (again: close it); open the selected track's patch, or go back to the song. While the chord editor has the focus the numbers play its chords |
| `[` / `]`, Alt+Up / Alt+Down | select the previous / next track; in a grid, show the previous / next track's grid of the same kind |
| patch: the track and clip name at the bottom left | a list of every track and its clips: pick one to go to its patch |
| patch: the track and clip name at the bottom left | the list of tracks and their clips: pick one to open its patch, + new clip makes one |
| patch: the tidy icon and the zoom at the bottom right, F | set the modules out in the order the signal runs; full size, or the whole patch in view (a patch opens with all of it in view) |
| patch: click a module that makes notes (piano roll, euclid, chords…) | its editor in the bottom panel |
| patch: right-click a knob: modulation… ; right-click a source of modulation: what it moves… | a card with what moves the knob and how far, or every knob the source moves |
| scale and groove modules: project, own | use the setting the whole song shares (a change in one shows in every module set to project), or one for this patch only, which starts as a copy |
| scale module: click a key, its root and scale, notes: stay or move | set the scale; with move, the notes already written keep their step of the scale when it changes. The piano roll, the chord builder and the turing follow the track's scale module, or else the project's scale |
| groove module: its name, drag a step, its knobs | pick a groove (straight, mpc, swing, late snare…) or take the timing and accents of the picked clip; place each sixteenth later or earlier, louder or softer; pull notes onto the grid first, and set how much of the timing, accents and chance to use |
| patch: the dot on a note effect | let the picked clip's notes through as they are, or change them again |
| patch: pick another clip (in the song, or from the name at the bottom left) | the patch shows that clip's own note modules beside the track's instrument and effects. A knob, a cable or another module there changes that clip only; the instrument and the effects are the same for every clip of the track |
| patch: with several clips of a track selected | a knob of a note module turns in all of them that have that module (the name at the bottom left says how many) |
| the length button in a note editor's header, or right-click a clip: clip settings | a card with the clip's length, loop and launch settings, and capture to piano roll: write down what a generator plays as notes to edit, and switch it off in this clip; write the groove into the notes does the same with a groove |
| double-click a mixer strip, a track header or a session column header | open that track's grid (double-click opens a track's instrument, a bus's fx) |
| click a mixer strip while a patch is shown | the patch follows to that track |
| Esc in a grid with nothing selected | back to the arrangement or session it was opened from |
| Ctrl+F | search the browser: words match names, folders and tags (`dark bass`); down or Enter takes the best find |
| browser: click a row, its arrow, the up / down, right / left keys | pick it, open or close its folder (a module opens to its ready-made settings), walk the tree, open / close or go out to the folder it is in |
| browser: pick a sound, a note pattern, a sample | a sound is put on the selected track at once and played (or heard in the playing song); a pattern plays its notes on the track; a sample plays on its own |
| browser: pick a module's setting with a module of that kind selected in the patch | try it on that module |
| browser: Enter, double-click, or the button at the foot | keep what is being tried, or add it: a module behind the one selected in the patch, a pattern as a clip in the first free scene, a short sample in the track's sampler, a long one as an audio clip; on a new track if the selected one can't take it |
| browser: put back, or Esc | the track as it was before the try; picking something else, another track or another tab does the same, any other edit keeps it |
| drag from the browser | onto a track, a scene's slot, a time in the song, the empty space under the tracks (a new track), the patch canvas, or a module (a setting loads into one of its kind, a module goes in behind it, a sample into a sampler) |
| browser: the star, the two waves at the foot | list it under saved; show the sounds or patterns most like it |
| browser: samples, add a folder…; right-click the folder | list a folder of WAV files from the disk; take it out again |
| top bar: sidebar icon, file, search, sliders | show or hide the left sidebar, open the File menu, the command palette, settings (also ctrl ,) |
| settings › interface › theme | carbon light (the default), carbon, graphite or dark |
| session: + scene, + track | add a scene or a track in the empty rows and columns |
| Ctrl+= / Ctrl+- / Ctrl+0 | interface scale up / down / back to 90% (a window opens a little under the display's scale so more fits) |
| Tab | step the bottom panel through the clip editor, the quick-tweak panel and the mixer (a collapsed panel opens) |
| drag the bottom panel's top edge or a sidebar's inner edge | resize it; dragged far enough it collapses or closes; double-click the edge to collapse or close |
| Ctrl+J | consolidate: the selected clips of each track, or what plays in the time selection, become one clip that sounds the same, also when they come from different clips. Notes stay notes; audio is written to a new sound. Notes and audio on one track are not joined with each other |
| Ctrl+B | show or hide the left sidebar |
| Ctrl+Space, or double-click the panel's header | maximize the area under the pointer: the bottom panel over the main view, or the main view over everything; again restores |
| drag a fader or knob | set level, pan or a send (Shift for fine steps, double-click to reset); one drag is one undo step |
| right-click a mixer strip's send knob | automate it, or take it before / after the fader |
| click a strip's peak number or clip light, or the loudness readout | reset it |
| right-click a mixer strip or track header: add vca, vca… | add a VCA; put the track on one, on a new one, or take it off |
| the speaker, headphones and ring on a track header, `m` / `s` in the mixer, or the keys | mute, solo, arm recording (the keys act on the selected track) |
| arrange: drag a header's two numbers up or down, double-click one | volume in dB and pan; back to 0 dB or the middle. The upright meter at the header's edge is the track's level |
| arrange: + track, above the headers | a menu: ready-made tracks (drums, bass, chords, melody), each with its sound, a first clip in the scene at hand and its best knobs on macros; an empty track, a group, a return or a vca. The command palette has the ready-made ones too |
| arrange: the toolbar's four boxes and rows | show the clip launcher, the timeline, or both; hiding one of them shows the other |
| arrange: launch, snap, − fit + in the toolbar | menus for what launches wait for and what edits snap to; zoom out, fit the whole song, zoom in |
| arrange: the arrows left of the timeline | take that track, that group, that automation lane, or (at the top) the whole song back to the arrangement; an arrow shows only while something has left it for the launcher. Clicking the ruler only moves the playhead |
| the top bar's 4/4 | a menu of metres: the one picked holds from the last change before the playhead. Bars, beats, the ruler and the "1 bar" snap follow it |
| Ctrl+Z, Ctrl+Shift+Z | undo, redo |
| Ctrl+O, Ctrl+S, Ctrl+Shift+S, Ctrl+N, Ctrl+Q | open, save, save as, new, quit (Cmd on macOS) |
| Ctrl+R, Ctrl+Shift+R | export the song (with its tail) or the loop range to WAV |
| Ctrl+Shift+F | freeze the selected track (render its sources and fx to audio), or unfreeze it |
| drop a `.sat` folder on the window | open it |
| drop a `.wav` on the window, or file: import audio or midi… | place it as an audio clip at the insert point (else the playhead), warped if its name gives a tempo; several go one after another. Dropped on a patch it loads into the track's sampler instead, adding one if there is none |
| drop a `.mid` on the window | lay it out on new tracks from the insert point, one for each channel |
| file: export stems…, export every track…, export midi… | write a folder of WAVs with groups as one, or with every track; write the arrangement's notes as a MIDI file |
| right-click a clip: export as midi…, audio to midi… | write a notes clip as a MIDI file; write down what an audio clip plays on a new track |
| click a clip, the ruler, a group's chevron | edit it in the piano roll, move the playhead, fold the group |
| arrange: click, Shift- or Ctrl-click a clip | select it, add it to the selection or take it out |
| arrange: drag a clip, drag its left or right edge | move the selection along the timeline and up or down to other tracks (a notes clip moved to another track takes its note modules along and plays that track's instrument; an audio clip takes its takes and comp), trim or extend it (a looping clip repeats, a one-shot stops at its ends); both snap to the toolbar's snap (1 bar, 1 beat, 1/8, 1/16, off), Alt trims off the grid. A clip dropped over others trims or replaces what is under it |
| arrange: drag on empty timeline, click empty timeline | draw a time selection over the tracks you drag across (the clips in it are selected; Shift adds), set the insert point (and the playhead, when stopped) |
| arrange: drag the loop brace in the ruler, under the sections | move an edge, move the whole loop, or drag outside it to draw a new loop; click the brace to turn the loop on or off |
| arrange: Alt-drag a clip, Ctrl+D | drag copies (the originals stay), duplicate the selection (or the time selection) right after itself; a copy is a clip of its own playing the same notes or audio |
| arrange: Ctrl+E | split the selected clips at the insert point or playhead, or the clips in the time selection at its edges; the halves are separate clips. A note that rings over the cut keeps sounding, and is whole again when the halves are consolidated |
| arrange: Ctrl+C, Ctrl+X, Ctrl+V, Ctrl+A | copy or cut the selection (or what plays in the time selection), paste at the insert point or playhead onto the selected track (several tracks keep their layout), select every clip |
| arrange: Delete, Left / Right, Up / Down, Ctrl+L, Esc | take the selection out of the arrangement or clear the time selection, nudge by the snap, move to the track above or below, loop over the selection, deselect |
| arrange: the section lane in the ruler (intro, verse, chorus...) | double-click empty lane to add a section (up to the next one, at most 8 bars), click to select it (and move the playhead there when stopped), double-click or Enter to rename, drag its right edge to resize the marker, drag it to another section boundary or bar to move it and all its music there (the rest of the song closes up and makes room) |
| arrange: with a section selected, Delete, Alt+Delete, Ctrl+D, Ctrl+L | delete the section and its music (the song closes the gap), remove only the marker, duplicate it and its music right after it (the rest moves later), loop it |
| arrange: with a time selection, Ctrl+Shift+D, Ctrl+Shift+Delete, Ctrl+I | on every track: duplicate the range right after itself, cut the range out of the song, insert its length of silence at its start; clips, automation (tempo too), sections, the loop and time signatures all move with the song |
| arrange: right-click a clip, empty timeline, a track header or a section | a menu of what can be done there: split, duplicate, consolidate, copy, cut, paste, delete, rename, colour, loop on or off; paste, new clip, insert / delete / duplicate time, add a section; rename, colour, duplicate (patch, clips, automation, sends and session slots) or delete a track, add a track, group or return below it, move it up or down, show its automation, freeze it; rename, colour, duplicate, delete or loop a section |
| Ctrl+T | add a track below the selected one |
| drag a clip or a piece of one between the arrangement and the launcher | onto a slot: it plays there too, and the arrangement stays as it is (a whole clip is the same clip in both, a piece becomes a clip of its own); onto the timeline: placed there |
| a clip with no copy left in the launcher or the arrangement | is gone from the song; undo or paste brings it back. Projects from before with unused clips open with them in empty launcher slots |
| arrange: double-click an empty lane | a new looping clip there, fed by the track's first source module |
| arrange: a track header's automation button, a lane's + and ×, "automate a parameter…" in a header's menu | start a gain lane (or show / hide the track's lanes); pick anything on the track to automate (gain, pan, its macros, or any knob of its instrument and fx modules, each module opening its parameters); remove the lane. A module or macro lane plays wherever no clip's cc lane for it is playing |
| arrange: click an automation lane, drag a point, double-click a point | add a breakpoint (snapped to sixteenths; Alt places it freely), move it (its value shows while dragging), delete it; a return's or master's row is its gain lane |
| arrange: shift-click points or shift-drag a box on a lane, then drag or Delete | select several points, move them together (they stay between the points around them), delete them; Esc clears the selection |
| arrange: alt-drag a segment of a lane, right-click a point or segment | bend the curve (up bows it up); a menu to make the segment linear, hold then jump, bent up or down, delete points, select all points, clear or remove the lane |
| piano roll: click empty space (draw tool) | draw a note; keep dragging to set its length |
| piano roll: drag a note, its right edge, the velocity lane | move it (time and pitch), resize it, set velocity; the selection moves together |
| piano roll: double-click a note, Delete, arrows, Ctrl+A, Esc | delete, delete the selection, nudge by the grid or transpose (Shift: octave), select all, clear |
| piano roll: select tool, shift-click, the grid button | box-select, add to the selection, change the grid (Alt drags off it) |
| piano roll: the lane chooser's cc row, a cc lane | pick a macro or knob of the track's instrument or fx (the picker lists them by module); its lane belongs to the clip and plays wherever the clip plays, placed in the arrangement or launched, held flat before its first point and after its last; click to add points, drag them, double-click to delete |
| piano roll: the quantise button, Q, the quantize page | quantize the selection (all notes when none is selected) to 1/32–1/4 or 1/16 and 1/8 triplets, by a strength, with swing on the off-beats, starts and/or ends, and an optional humanize that loosens timing and velocity afterwards |
| piano roll: the lane chooser (vel, pan, gain, and the clip's gain and pan envelopes), alt-drag a note stem | edit each note's velocity, pan or gain; alt-drag sets the range around it that a value is picked from every time the note plays (the engine rolls it per play, so loops never repeat exactly) |
| piano roll: the dice button (opens the randomize page) | every play: set the selected notes' (or all notes') velocity, pan and gain ranges and chance with sliders; now: scatter velocity, chance, timing (up to a grid step), length, pitch (up to an octave, or seven degrees in key), pan and gain once, in one undo step; double-click a slider to turn it off |
| session: a clip's triangle, a scene's triangle or name, a group's cell | launch it on the next bar (starting the transport if stopped); a scene launches its row and stops tracks with an empty slot |
| drag a scene's name onto the timeline | the scene goes into the song as a section with its name: every clip of it plays for eight bars (or as long as its longest clip takes to come around past them). It lands between two sections, at a bar line, or at the song's end; what was there moves later |
| launcher: a clip's name, an empty slot, stop all, Shift+wheel | select it, stop that track, stop everything, scroll scenes that do not fit |
| launcher: double-click an empty slot; Delete, Ctrl+D, Ctrl+Shift+D on a clicked clip | a new clip there; take the clip out of the slot, duplicate it into the next empty slot, duplicate it linked |
| source grid: drag a module's header, drag a parameter row, drag the canvas or wheel | move the module, change the value, pan |
| source grid: drag from a notes out to a clip's inlet, drag a wire off an inlet | wire that clip to the module (replacing its feed), rewire or unplug it |
| source grid: + module, the dock's +, Delete, Esc | add a piano roll or euclid; add a one-bar clip after the track's last one; remove the selected module; deselect |
| instrument grid: drag from an out to an in of the same colour, drag a cable off an in | patch them (replacing what fed that input; loops are refused), repatch or unplug it |
| instrument grid: drag a parameter row, + module, Delete | change the sound while it plays, add a module, remove the selected module |
| an audio clip's take lane: click, or drag along it | play that take over the comp segment under the click, or over the dragged range (snapped to sixteenths) |
| an audio clip's square fade handles | drag the fade in or out |
| sampler: click its waveform | load a WAV (white line: where notes start; amber: where the loop starts) |
| panel: drag a macro, map, right-click a macro | play it; map the next touched knob in the patch to a free macro; clear it |
| right-click a knob in the patch | map it to a macro, or take it off its macro |
| panel: + , drag a card's title, double-click it, its arrow, its dot | add a scope, spectrum, level history, stereo image, tuner or notes to the track; move the card; fold it; show it as wide as the panel (large macros show what each one moves: drag a range's ends); switch it off |
| patch: click a module | live scopes appear at its cabled inputs and outputs, drawn in time with the song so that they stay in place; click elsewhere and they go |
| patch: a word under the scopes, or in a pinned scope's title | how much of the song it shows (1/16 to 4 bars); in the song's time or starting over at each note; a sound's spectrum, level or wave; the pause sign freezes it |
| patch: point at a cable | see what goes through it: sound as its spectrum, control signals over a bar of the song, notes as the clip plays them |
| patch: a scope's pin, or right-click a cable or port | keep that scope in the panel, or take it off (its pin in the panel does too) |
| panel: click the notes | write in them; Esc or a click outside ends it |
| mixer: a group's arrow | fold its tracks away, in the mixer and the track list alike |
| a parameter row with a macro badge (m1–m16) | drag it to play its macro |
| fx grid: + module, the power icon, dragging between ports | add an effect just before out (an empty grid gets its in and out), bypass it, reroute (split, mix, side chain) |
| euclid: click a ring, a step on it, drag it | pick that sound; put a hit there or take it away; turn the ring (its hand edits come along). The row under the circle drags hits, steps and turn; the names over the steps pick, mute, add and remove sounds; the knobs on the right set note, rate, velocity, gate, accents and swing. A sound with 0 hits is a plain step row |
| euclid: click a step, drag it up or down, Shift-click, Alt-click, the bar buttons | force it on or off, set its velocity, flam it, ratchet it (2, 3, 4 hits), show another bar |
| euclid: the row under the steps, wheel over the circle | set the selected step's velocity, chance, ratchet, nudge, flam (double-click resets); change the picked ring's hits (Shift: turn) |
| turing: drag a knob, pick from a list, click a step | change steps, change, low, range, density, gate, velocity, key, rate or reseed; add or remove that step's note as a hand edit. Each step stands as high as its pitch |
| a module's display: drag its handles | shape it where you see it: a filter's cutoff and resonance, an envelope's stages, an eq's bands, a delay's time and feedback, and so on. Click a sampler's or wavetable's sound name to load a file |
| euclid: clear, bake, generative / fixed | drop the hand edits, fix generator and edits into plain steps, switch between them |
| wheel, Shift+wheel, Ctrl+wheel | scroll tracks (or the mixer), scroll time, zoom |
| arrange: Alt+wheel, Alt+Shift+wheel, drag a header's bottom edge (double-click resets) | every row taller or shorter, only the row under the pointer, resize that row (track or automation lane); tall clips show their length, velocity, octave lines and automation |
| arrange: Alt+= / Alt+- / Alt+0 | every row taller, shorter, back to the default heights |
| arrange: drag the ruler's bar numbers up or down (sideways scrolls), = / - | zoom time around the grabbed bar; zoom in or out around the playhead |
| arrange: Z, Shift+Z, X | zoom to the time selection or selected clips, fit the whole song, back to the view before |
| launcher: right-click a clip | its settings, duplicate (into the next empty slot), duplicate linked, make unique, rename, colour, loop, remove from the slot, delete |
| launcher: drag a clip to another slot of its track (Alt: a copy of its own) | a linked copy there |
| arrange: Ctrl+Shift+D | duplicate the selected clips as linked copies |
| right-click a time selection, a track header or an empty launcher slot: automation to a launcher clip | the track's arrangement automation over the range (or the loop) becomes a looping clip in the launcher, edited in the piano roll's lane |

Edits are autosaved every two minutes, and on quit or before opening another
project, into the bundle's `backups/` folder (the last 10 are kept); a project
that was never saved autosaves under your data folder (`sat/autosave/`). Work
left unsaved by a crash, a power cut or a quit is offered when the app next
starts, and stays in the File menu until it is saved. If something goes wrong
inside while you work, the action it happened in is dropped, the work is
autosaved and the app carries on; details go to `crash.log` in the data folder.

If the audio device goes away (unplugged, or the sound server restarts),
playback stops where it is and the app looks for a device until there is one
again. A track whose sound runs away (endless feedback, a broken number, a bug
in an effect) is silenced on its own, started again, and named in the status
bar; the other tracks play on.

Audio is written to disk as it is recorded (`sat/takes/` in your data folder).
A recording cut off by a crash or a power cut is offered when the app next
starts, and goes back to where it was made. Notes being recorded are not kept
this way.

Exports and freezing run in the background while you play and edit, one after
the other, on the project as it was when you asked. The bottom bar shows how
far they are; its cross stops the one running.
The app's tests play it at random (`sat-app/src/monkey.rs`); for a long run:
`SAT_MONKEY=0..200 SAT_MONKEY_STEPS=1500 cargo test -p sat-app random_use`. On
Linux you need `libasound2-dev` and `libxkbcommon-dev` to build; the file
dialogs use the desktop portal, with `zenity` as a fallback.

To render a frame without a window (any Vulkan, Metal or DX12 adapter,
including Mesa's lavapipe):

```sh
cargo run --release -p sat-ui --example screenshot -- arrange.png 2         # clip panel
cargo run --release -p sat-ui --example screenshot -- mixer.png 2 mixer     # mixer panel
cargo run --release -p sat-ui --example screenshot -- euclid.png 2 euclid   # a clip by name
cargo run --release -p sat-ui --example screenshot -- grid.png 2 clip grid  # its source grid
cargo run --release -p sat-ui --example screenshot -- ins.png 2 clip instrument  # its instrument grid
cargo run --release -p sat-ui --example screenshot -- fx.png 2 clip fx       # its fx grid
cargo run --release -p sat-ui --example screenshot -- smp.png 2 ah instrument  # the vox sampler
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

## Developing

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
