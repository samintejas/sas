# Keys and mouse

Everything you can press, click and drag in Signals, by area. Shift makes most
drags finer, and double-clicking a knob or fader resets it. On a Mac, use Cmd
where this says Ctrl. Back to the [readme](../README.md).

## The wheel and the trackpad

The same gesture does the same thing in the song, the piano roll, the audio
region editor and the patch.

| Do this | What happens |
|---|---|
| wheel, or two fingers | scroll: tracks, notes, the patch, the mixer, the browser |
| Shift+wheel, or two fingers sideways | scroll sideways: time, the launcher's scenes, the patch |
| Ctrl+wheel, or a pinch (on a Mac) | zoom about the pointer: time, or the patch |
| Alt+wheel | taller or shorter rows: tracks, or the piano roll's notes |

## Playing and recording

| Do this | What happens |
|---|---|
| Space, Shift+Space, Home, `l` | play, or stop and go back to where play started (clicking the ruler while playing moves that point); pause where it is; back to the start; loop on / off. Settings › editing swaps Space and Shift+Space |
| top bar: play, stop, record, loop, metronome | play / pause, stop (again: back to the start), record onto the armed tracks (arming the selected track if none is; starts the transport; again: stop recording, keep playing), loop on / off, clicks on / off; right-click record or the metronome for count-in, record quantize and overdub |
| record while regions play from the launcher | every launch and stop is laid onto the timeline as you play them, in place of what those tracks had there; with nothing armed, only that is recorded |
| top bar: drag the tempo, double-click it | change the tempo at the playhead (Shift: hundredths); type one (a bare number in the palette is a tempo) |
| the top bar's 4/4 | a menu of metres: the one picked holds from the last change before the playhead. Bars, beats, the ruler and the "1 bar" snap follow it |
| an armed track's in / auto / off | monitor its input always, while stopped or recording, or never |
| an audio region's take lane: click, or drag along it | play that take over the comp segment under the click, or over the dragged range (snapped to sixteenths) |
| an audio region's square fade handles | drag the fade in or out |
| audio region panel: drag gain, fade in, fade out, xfade, bpm or pitch up / down, double-click | change it (shift for fine steps), reset it |
| `r`, `c` | record, metronome |
| Ctrl+M | MIDI map mode: click a knob, fader or macro, then move a control on your controller |
| top bar: the scale's or the groove's name | pick the song's scale or groove. By itself it changes no note: the modules set to follow the song use it |

## Files

| Do this | What happens |
|---|---|
| Ctrl+O, Ctrl+S, Ctrl+Shift+S, Ctrl+N, Ctrl+Q | open, save, save as, new, quit (Cmd on macOS) |
| file: export song as wav…, export loop as wav… | write the song (with its tail) or the loop range to a WAV |
| file: export stems…, export every track…, export midi… | write a folder of WAVs with groups as one, or with every track; write the arrangement's notes as a MIDI file |
| drop a `.signals` folder on the window | open it |
| drop a `.wav`, `.flac`, `.aiff` or `.ogg` on the window, or file: import audio or midi… | place it as an audio region at the insert point (else the playhead), warped if its name gives a tempo; several go one after another. Dropped on a patch it loads into the track's sampler instead, adding one if there is none |
| drop a `.mid` on the window | lay it out on new tracks from the insert point, one for each channel |
| right-click a region: export as midi…, audio to midi… | write a notes region as a MIDI file; write down what an audio region plays on a new track |
| Ctrl+Z, Ctrl+Y or Ctrl+Shift+Z | undo, redo |
| Ctrl+Shift+F | freeze the selected track (render its sources and fx to audio), or unfreeze it |

## Getting around

| Do this | What happens |
|---|---|
| Ctrl+K (Cmd+K), or the top bar's search icon | the command palette: type part of a track's name and what to open (`bass fx`, `vox ins`, `mixer`, `96` for a tempo), arrows and Enter to run |
| 1, 2, 3, 4, or the bottom bar's buttons | show the region editor, the panel or the mixer in the bottom panel (again: close it); open the selected track's patch, or go back to the song. While the chord editor has the focus the numbers play its chords |
| `[` / `]`, Alt+Up / Alt+Down | select the previous / next track; in a grid, show the previous / next track's grid of the same kind |
| double-click a mixer strip, a track header or a session column header | open that track's grid (double-click opens a track's instrument, a bus's fx) |
| click a mixer strip while a patch is shown | the patch follows to that track |
| Esc in a grid with nothing selected | back to the arrangement or session it was opened from |
| top bar: sidebar icon, file, search, sliders | show or hide the left sidebar, open the File menu, the command palette, settings (also ctrl ,) |
| Tab | switch between the song and the selected track's patch, which comes back as you left it |
| Ctrl+R | rename the selected region, section or track (in the patch: its region). Enter keeps the name, Esc gives it up |
| Shift+Tab | step the bottom panel through the region editor, the panel and the mixer (a collapsed panel opens) |
| drag the bottom panel's top edge or a sidebar's inner edge | resize it; dragged far enough it collapses or closes; double-click the edge to collapse or close |
| Ctrl+B | show or hide the left sidebar |
| Ctrl+Space, or double-click the panel's header | maximize the area under the pointer: the bottom panel over the main view, or the main view over everything; again restores |
| Ctrl+= / Ctrl+- / Ctrl+0 | interface scale up / down / back to 90% (a window opens a little under the display's scale so more fits) |
| settings › interface › theme | carbon light (the default), carbon, graphite or dark |

## Browser

| Do this | What happens |
|---|---|
| Ctrl+F | search the browser: words match names, folders and tags (`dark bass`); down or Enter takes the best find |
| click a row, its arrow, the up / down, right / left keys | pick it, open or close its folder (a module opens to its ready-made settings), walk the tree, open / close or go out to the folder it is in |
| pick a sound, a note pattern, a sample | a sound is put on the selected track at once and played (or heard in the playing song); a pattern plays its notes on the track; a sample plays on its own |
| pick a module's setting with a module of that kind selected in the patch | try it on that module |
| Enter, double-click, or the button at the foot | keep what is being tried, or add it: a module behind the one selected in the patch, a pattern as a region in the first free scene, a short sample in the track's sampler, a long one as an audio region; on a new track if the selected one can't take it |
| put back, or Esc | the track as it was before the try; picking something else, another track or another tab does the same, any other edit keeps it |
| drag from the browser | onto a track, a scene's slot, a time in the song, the empty space under the tracks (a new track), the patch canvas, or a module (a setting loads into one of its kind, a module goes in behind it, a sample into a sampler) |
| the star, the two waves at the foot | list it under saved; show the sounds or patterns most like it |
| samples, add a folder…; right-click the folder | list a folder of sound files and SFZ instruments from the disk; take it out again, or play it as one instrument |

## Launcher

| Do this | What happens |
|---|---|
| a region's triangle, a scene's triangle or name, a group's cell | launch it on the next bar (starting the transport if stopped); a scene launches its row and stops tracks with an empty slot |
| a region's name, an empty slot, stop all, Shift+wheel | select it, stop that track, stop everything, scroll scenes that do not fit |
| double-click an empty slot; Delete, Ctrl+D, Alt+D on a clicked region | a new region there; take the region out of the slot, duplicate it into the next empty slot, duplicate it linked |
| the + beside the scene names | add a scene |
| right-click a region | its settings, duplicate (into the next empty slot), duplicate linked, make unique, rename, colour, loop, remove from the slot, delete |
| drag a region to another slot of its track (Alt: a copy of its own) | a linked copy there |
| drag a region or a piece of one between the arrangement and the launcher | onto a slot: it plays there too, and the arrangement stays as it is (a whole region is the same region in both, a piece becomes a region of its own); onto the timeline: placed there |
| a region with no copy left in the launcher or the arrangement | is gone from the song; undo or paste brings it back |
| drag a scene's name onto the timeline | the scene goes into the song as a section with its name: every region of it plays for eight bars (or as long as its longest region takes to come around past them). It lands between two sections, at a bar line, or at the song's end; what was there moves later |

## Arrangement

| Do this | What happens |
|---|---|
| + track, above the headers | a menu: ready-made tracks (drums, bass, chords, melody), each with its sound, a first region in the scene at hand and its best knobs on macros; an empty track, a group, a return or a vca. The command palette has the ready-made ones too |
| Ctrl+T | add a track below the selected one |
| the toolbar's four boxes and rows | show the region launcher, the timeline, or both; hiding one of them shows the other |
| launch, snap, − fit + in the toolbar | menus for what launches wait for and what edits snap to; zoom out, fit the whole song, zoom in |
| the arrows left of the timeline | take that track, that group, that automation lane, or (at the top) the whole song back to the arrangement; an arrow shows only while something has left it for the launcher. Clicking the ruler only moves the playhead |
| click a region, the ruler, a group's chevron | edit it in the piano roll, move the playhead, fold the group |
| click, Shift- or Ctrl-click a region | select it, add it to the selection or take it out |
| drag a region, drag its left or right edge | move the selection along the timeline and up or down to other tracks (a notes region moved to another track has its notes written into that track's piano roll; an audio region takes its takes and comp), trim or extend it (a looping region repeats, a one-shot stops at its ends); both snap to the toolbar's snap (1 bar, 1 beat, 1/8, 1/16, off), Alt trims off the grid. A region dropped over others trims or replaces what is under it |
| drag on empty timeline, click empty timeline | draw a time selection over the tracks you drag across (the regions in it are selected; Shift adds), set the insert point (and the playhead, when stopped) |
| drag the loop brace in the ruler, under the sections | move an edge, move the whole loop, or drag outside it to draw a new loop; click the brace to turn the loop on or off |
| Alt-drag a region, Ctrl+D | drag copies (the originals stay), duplicate the selection (or the time selection) right after itself; a copy is a region of its own playing the same notes or audio |
| Alt+D | duplicate the selected regions as linked copies |
| Ctrl+E | split the selected regions at the insert point or playhead, or the regions in the time selection at its edges; the halves are separate regions. A note that rings over the cut keeps sounding, and is whole again when the halves are consolidated |
| Ctrl+J | consolidate: the selected regions of each track, or what plays in the time selection, become one region that sounds the same, also when they come from different regions. Notes stay notes; audio is written to a new sound. Notes and audio on one track are not joined with each other |
| Ctrl+C, Ctrl+X, Ctrl+V, Ctrl+A | copy or cut the selection (or what plays in the time selection), paste at the insert point or playhead onto the selected track (several tracks keep their layout), select every region |
| Delete, Left / Right, Up / Down, Ctrl+L, Esc | take the selection out of the arrangement or clear the time selection, nudge by the snap, move to the track above or below, loop over the selection, deselect |
| right-click a region, empty timeline, a track header or a section | a menu of what can be done there: split, duplicate, consolidate, copy, cut, paste, delete, rename, colour, loop on or off; paste, new region, insert / delete / duplicate time, add a section; rename, colour, duplicate (patch, regions, automation, sends and session slots) or delete a track, add a track, group or return below it, move it up or down, show its automation, freeze it; rename, colour, duplicate, delete or loop a section |
| double-click an empty lane | a new looping region there |
| the length button in a note editor's header, or right-click a region: region settings | a card with the region's length, loop and launch settings, and write the groove into the notes: the notes move to where the groove plays them, and it is off in this region |
| the dice at the right of a region (in the song or the launcher) | shows on regions that play something else every time (a turing, notes with a chance); click to hold what you heard last, so it plays the same every time; click again to let it roll |

## Song sections and time

| Do this | What happens |
|---|---|
| the section lane in the ruler (intro, verse, chorus...) | double-click empty lane to add a section (up to the next one, at most 8 bars), click to select it (and move the playhead there when stopped), double-click or Enter to rename, drag its right edge to resize the marker, drag it to another section boundary or bar to move it and all its music there (the rest of the song closes up and makes room) |
| with a section selected, Delete, Alt+Delete, Ctrl+D, Ctrl+L | delete the section and its music (the song closes the gap), remove only the marker, duplicate it and its music right after it (the rest moves later), loop it |
| with a time selection, Ctrl+Shift+D, Ctrl+Shift+Delete, Ctrl+I | on every track: duplicate the range right after itself (with regions selected instead, the time they span), cut the range out of the song, insert its length of silence at its start; regions, automation (tempo too), sections, the loop and time signatures all move with the song |

## Zoom and row heights

| Do this | What happens |
|---|---|
| Alt+wheel, Alt+Shift+wheel, drag a header's bottom edge (double-click resets) | every row taller or shorter, only the row under the pointer, resize that row (track or automation lane); tall regions show their length, velocity, octave lines and automation |
| Alt+= / Alt+- / Alt+0 | every row taller, shorter, back to the default heights |
| drag the ruler's bar numbers up or down (sideways scrolls), = / - | zoom time around the grabbed bar; zoom in or out around the playhead |
| Z, Shift+Z, X | zoom to the time selection or selected regions, fit the whole song, back to the view before |

## Blocks

A module with a row under its track works only inside its blocks. An effect
outside one lets the sound through as it is, an lfo sends nothing, and a note
maker plays nothing. An lfo starts at its block's left edge, echoes and reverb
ring out after theirs. Blocks belong to the region they are in and move, cut
and loop with it.

| Do this | What happens |
|---|---|
| drag in an empty stretch of a module's row, double-click it | draw a block; fill the stretch up to the next block or the end of the region |
| drag a block, drag its edge | move it with what it plays; make it longer or shorter (Alt: off the grid). What it covers gives way |
| Alt+drag a block, Ctrl+D | copy it there, copy it right behind |
| click, Shift+click, Esc | pick a block, one more, none |
| Ctrl+C, Ctrl+X, Ctrl+V | copy, cut, paste where you last clicked in a row, else at the playhead |
| Ctrl+E, Left / Right, Del, Ctrl+L | split at the playhead, move by the grid, delete, loop |
| double-click a block | open its module |
| the × in the row's header | no row: the module is always on |
| the pulse icon in the track's header | hide or show the track's rows and lanes |

## Automation

| Do this | What happens |
|---|---|
| a track header's automation button, a lane's + and ×, "automate a parameter…" in a header's menu | start a gain lane (or show / hide the track's lanes); pick anything on the track to automate (gain, pan, its macros, or any knob of its instrument and fx modules, each module opening its parameters); remove the lane. Gain, pan and sends run along the whole song; the lane of a module's knob or a macro belongs to the regions, so what you draw moves, loops, splits and copies with them |
| click a knob in the patch | open that knob's lane under the track; click it again to close the lane if nothing is drawn in it |
| click an automation lane (a knob's: inside a region), drag a point, double-click a point | add a breakpoint (snapped to sixteenths; Alt places it freely), move it (its value shows while dragging), delete it; a return's or master's row is its gain lane |
| shift-click points or shift-drag a box on a lane, then drag or Delete | select several points, move them together (they stay between the points around them), delete them; Esc clears the selection |
| alt-drag a segment of a lane, right-click a point or segment | bend the curve (up bows it up); a menu to make the segment linear, hold then jump, bent up or down, delete points, select all points, clear or remove the lane |

## Piano roll

| Do this | What happens |
|---|---|
| click empty space (draw tool) | draw a note; keep dragging to set its length |
| drag a note, its right edge, the velocity lane | move it (time and pitch), resize it, set velocity; the selection moves together |
| double-click a note, Delete, arrows, Ctrl+A, Esc | delete, delete the selection, nudge by the grid or transpose (Shift: octave), select all, clear |
| Ctrl+C, Ctrl+X, Ctrl+V | copy or cut the selected notes, paste them at the grid line by the pointer (with the pointer elsewhere: behind the selected notes), in any region |
| Ctrl+D | duplicate the selected notes right behind themselves |
| B | switch between the draw and the select tool |
| select tool, shift-click, the grid button | box-select, add to the selection, change the grid (Alt drags off it) |
| the quantise button, Q, the quantize page | quantize the selection (all notes when none is selected) to 1/32–1/4 or 1/16 and 1/8 triplets, by a strength, with swing on the off-beats, starts and/or ends, and an optional humanize that loosens timing and velocity afterwards |
| the lane chooser (vel, pan, gain, and the region's gain and pan envelopes), alt-drag a note stem | edit each note's velocity, pan or gain; alt-drag sets the range around it that a value is picked from every time the note plays (the engine rolls it per play, so loops never repeat exactly) |
| pale notes behind yours | what the track's other note modules play in the region; a name at the edge says which play higher or lower than what you see |
| the dice button (opens the randomize page) | every play: set the selected notes' (or all notes') velocity, pan and gain ranges and chance with sliders; now: scatter velocity, chance, timing (up to a grid step), length, pitch (up to an octave, or seven degrees in key), pan and gain once, in one undo step; double-click a slider to turn it off |
| the lane chooser's cc row, a cc lane | pick a macro or knob of the track's note modules, instrument or fx (the picker lists them by module); its lane belongs to the region and plays wherever the region plays, placed in the arrangement or launched, held flat before its first point and after its last; click to add points, drag them, double-click to delete |

## Patch

| Do this | What happens |
|---|---|
| the track and region name at the bottom left | the list of tracks and their regions: pick one to open its patch, + new region makes one |
| pick another region (in the song, or from the name at the bottom left) | the patch is the track's, the same in every region. What belongs to a region are its notes, chords, drawn steps, lanes and which modules are enabled in it: modules that are off in the picked one are pale |
| the tidy icon and the zoom at the bottom right, F | set the modules out in the order the signal runs; full size, or the whole patch in view (a patch opens with all of it in view, or from its start where that would take the knobs off the modules). Notes, instruments and effects share one canvas, told apart by colour; a module added to a tidy patch takes its place by its cables |
| click a module that makes notes (piano roll, euclid, chords…) | its editor in the bottom panel |
| drag a module's header, drag a knob, drag the canvas or wheel | move the module, change the value, pan |
| drag from an out to an in that takes it, drag a cable off an in | connect them, reconnect or unplug it |
| Delete, Ctrl+G, Esc | remove the selected module, group the picked ones into one card, deselect |
| the power icon on an effect | switch it off or on |
| the rows icon on an effect, an lfo or another modulator, or a note module | give it a row under its track on the timeline, with blocks that say where it works (see [blocks](#blocks)); again: no row, so it is always on. Where a track has several note makers, each has its row. While the track plays, modules are pale while they are off; else those that are off in the picked region |
| a module's display: drag its handles | shape it where you see it: a filter's cutoff and resonance, an envelope's stages, an eq's bands, a delay's time and feedback, and so on. Click a sampler's, granular's or wavetable's sound name to load a file |
| a parametric eq's curve | drag a point: across for its frequency, up for its gain (a cut's or a notch's q); Alt+drag up for the q. Double-click the curve to add a band, a point to reset it; Delete removes the picked one; right-click for its shape |
| sampler: click its waveform | load a sound file (white line: where notes start; amber: where the loop starts) |
| multisampler: press a recording on its map; drag its edges, or all of it; right-click it | hear and pick it; change which keys and how hard a hit it answers, move it along the keys; choose whether it plays when a key is let go, how long, and its choke group: recordings of one group cut each other off |
| multisampler: drag a value under the map, double-click it | the picked recording's own note, tuning, gain and side; back to plain |
| multisampler: click its name; drop files on it | load an SFZ instrument or many recordings (the note, strength and take are read from their names); add them |
| Delete with a recording picked | take it out of the multisampler |
| right-click a knob or a choice: modulation… (note modules too, and the knobs and rings in the euclid, turing and chord editors); right-click a source of modulation: what it moves… | a card with what moves the knob and how far, or every knob the source moves |
| right-click a knob in the patch | map it to a macro, or take it off its macro |
| a parameter row with a macro badge (m1–m16) | drag it to play its macro |

## Seeing the signal

| Do this | What happens |
|---|---|
| click a module | live scopes appear at its cabled inputs and outputs, drawn in time with the song so that they stay in place; click elsewhere and they go |
| a word under the scopes, or in a pinned scope's title | how much of the song it shows (1/16 to 4 bars); in the song's time or starting over at each note; a sound's spectrum, level or wave; the pause sign freezes it |
| point at a cable | see what goes through it: sound as its spectrum, control signals over a bar of the song, the pitch and gate of a note module as the region plays them |
| a scope's pin, or right-click a cable or port | keep that scope in the panel, or take it off (its pin in the panel does too) |

## Euclid and turing

| Do this | What happens |
|---|---|
| euclid: click a ring, a step on it, drag it | pick that sound; put a hit there or take it away; turn the ring (its hand edits come along). The row under the circle drags hits, steps and turn; the names over the steps pick, mute, add and remove sounds; the knobs on the right set note, rate, velocity, gate, accents and swing. A sound with 0 hits is a plain step row |
| euclid: click a step, drag it up or down, Shift-click, Alt-click, the bar buttons | force it on or off, set its velocity, flam it, ratchet it (2, 3, 4 hits), show another bar |
| euclid: the row under the steps, wheel over the circle | set the selected step's velocity, chance, ratchet, nudge, flam (double-click resets); change the picked ring's hits (Shift: turn) |
| euclid, turing, chord builder: edit, notes, copy to piano roll; clear | their own editor, or the notes they make in the piano roll (only to look at); copy writes what the generator plays in this region into the piano roll, which plays there from then on while the generator plays on in the other regions; clear drops the hand edits |
| turing: drag a knob, pick from a list, click a step | change steps, change, low, range, density, gate, velocity, key, rate or reseed; add or remove that step's note as a hand edit. Each step stands as high as its pitch |

## Scale and groove

| Do this | What happens |
|---|---|
| scale and groove modules: the setting's name | pick the song's setting, one saved under a name, or custom for this module only. Changing the song's or a named one changes it in every module that uses it |
| scale module: click a key, its root and scale, notes: stay or move | set the scale; with move, the notes already written keep their step of the scale when it changes. |
| groove module: its name, drag a step, its knobs | pick a groove (straight, mpc, swing, late snare…) or take the timing and accents of the picked region; place each sixteenth later or earlier, louder or softer; pull notes onto the grid first, and set how much of the timing, accents and chance to use |

## Macros and the panel

| Do this | What happens |
|---|---|
| panel: drag a macro, map, right-click a macro | play it; map the next touched knob in the patch to a free macro; clear it |
| panel: + , drag a card's title, double-click it, its arrow, its dot | add a scope, spectrum, level history, stereo image, tuner or notes to the track; move the card; fold it; show it as wide as the panel (large macros show what each one moves: drag a range's ends); switch it off |
| panel: + in the title of a spectrum, scope or level history | pick another track to show in it: a send at the end of that track's effects and a receive here are added and cabled, up to eight signals in all (you can also cable anything into the module's numbered inputs in the patch) |
| click a name over such a picture; right-click it | bring that signal to the front, or let it go; take it out, with the send and receive nothing else uses |
| panel: EQ in the title of a spectrum | lay the curve of the parametric eq that shapes this sound over the picture, or hide it; where there is none, it puts one right before the spectrum. With another track's name in front it is that track's eq, before its send. The points work as on the eq's own card: drag, Alt+drag, double-click, Delete, right-click |
| "after faders" / "before faders" beside the names | compare the tracks as loud as they are in the mix (fader, automation, vca and groups, but not mute or solo), or as they come in |
| the red glow in a spectrum with several signals | where two of them are strong at the same moment (with one in front: where another gets in its way), kept for four bars; the worst place is named |
| panel: click the notes | write in them; Esc or a click outside ends it |

## Mixer

| Do this | What happens |
|---|---|
| drag a fader or knob | set level, pan or a send (Shift for fine steps, double-click to reset); one drag is one undo step |
| the speaker, headphones and ring on a track header, `m` / `s` in the mixer, or the keys | mute, solo, arm recording (the keys act on the selected track) |
| drag a header's two numbers up or down, double-click one | volume in dB and pan; back to 0 dB or the middle. The upright meter at the header's edge is the track's level |
| right-click a mixer strip's send knob | automate it, or take it before / after the fader |
| click a strip's peak number or clip light, or the loudness readout | reset it |
| right-click a mixer strip or track header: add vca, vca… | add a VCA; put the track on one, on a new one, or take it off |
| a group's arrow | fold its tracks away, in the mixer and the track list alike |
