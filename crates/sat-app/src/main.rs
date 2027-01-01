//! The Signals desktop app.
//!
//! Opens a window with the arrange view and bottom panel, plays the project
//! through the default audio device, and lets you mix it:
//!
//! - space: play / stop; home: back to the start; l: loop on / off
//! - click a clip to edit it in the bottom panel; click the ruler to move the playhead
//! - drag faders and knobs (shift for fine steps, double-click to reset);
//!   click m / s / arm buttons; tab switches the bottom panel between clip and mixer
//! - docked areas: drag the bottom panel's top edge or a sidebar's inner edge to
//!   resize (drag it far to close; double-click the edge to collapse / close);
//!   ctrl b shows or hides the browser (left),
//!   ctrl alt b the inspector with the selected track's macros (right);
//!   ctrl space maximizes the area under the pointer (the panel over the main
//!   view, or the main view over everything), again restores
//! - piano roll: draw notes by clicking (drag to set the length), drag notes to
//!   move them, drag their right edge to resize, drag in the velocity lane;
//!   double-click deletes; the select tool drags a box; delete, arrows
//!   (shift: octave), ctrl+a, escape; alt drags off the grid
//! - euclid: a row per lane; drag a lane's settings (note, steps, pulses,
//!   rotation, accents, rate, velocity, swing, gate), click its dot to mute
//!   it, + lane adds one, x removes it. Click a step to force it on or off,
//!   drag it up or down for velocity, shift-click for a flam, alt-click to
//!   ratchet; the dial card's fields set the selected step's velocity,
//!   chance, ratchet, nudge and flam. The wheel over the dial turns the
//!   selected lane's pulses (shift: rotation), elsewhere scrolls the lanes.
//!   Clear drops the edits, bake fixes everything into steps
//! - source grid (top bar button or "open source grid"): drag module headers to
//!   move them, drag from an output to an input to wire it, drag a wire
//!   off an input to rewire or unplug it; + module, + clip; delete removes the
//!   selected module
//! - m / s: mute / solo the selected track; ctrl+z / ctrl+y: undo / redo
//! - ctrl+o open (or drop a .signals folder on the window), ctrl+s save, ctrl+shift+s save as,
//!   ctrl+n new, ctrl+q quit
//! - the top bar's "file" button: new, open, open recent, save, save as, export
//! - delete (or the right-click menu on a track header or mixer strip
//!   row) deletes the selected track after its header was clicked; ctrl+z brings it back
//! - tab: the patch or the song; ctrl+r: rename; b: draw or select notes
//! - wheel: scroll; shift+wheel: scroll sideways; ctrl+wheel or a pinch: zoom; alt+wheel: row heights
//!
//! `signals [project.signals]` opens a project bundle; without one it opens a demo.
//! `signals --export out.wav [--loop] [--rate hz] [project.signals]` renders the song
//! (or the loop) to a WAV file without opening a window.

mod audio;
mod block_rows;
mod browse;
#[cfg(test)]
mod clip_tests;
mod cushion;
#[cfg(test)]
mod dice_tests;
mod export;
mod hosting;
mod input;
mod jobs;
#[cfg(test)]
mod key_tests;
mod launcher;
mod midi;
mod midi_file;
#[cfg(test)]
mod monkey;
mod places;
mod plugins;
mod pop;
mod prefs;
mod presets;
mod project;
mod quick;
mod recent;
mod recover;
mod shared;
mod states;
mod takes;

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use sat_compile::Compiled;
use sat_doc::sat_time::Ticks;
use sat_doc::{
    Breakpoint, CableId, ClipId, Curve, Document, History, LaneId, ModRoute, ModRouteId, ModuleId, Note, Op,
    ParamTarget, PlacementId, PortRef, TrackFlag, TrackId, TrackKind, ZoneKind,
};
use sat_engine::{Command, EngineHandle};
use sat_modules::shared::{Place, Uses};
use sat_modules::signals::Look;
use sat_modules::{Editor, PortKind};
use sat_ui::area::Slot;
use sat_ui::arrange::{
    ArrangeLayout, ArrangeState, Hit, LoopPart, Rename, RowKind, RowSize, TimeSel, Tool as SongTool, TransportView,
};
use sat_ui::arrange_edit::{self, Span};
use sat_ui::automation;
use sat_ui::browser::{BrowserLayout, BrowserView};
use sat_ui::context::{self as ctx, Act, ContextMenu};
use sat_ui::controls::{self, SILENT_DB};
use sat_ui::dock::{Dock, DockButton, Handle, Side, Zoom};
use sat_ui::import::Listen;
use sat_ui::mixer::{Knob, Levels, MixHit, MixerLayout};
use sat_ui::mod_inspector::Focus;
use sat_ui::note_curves;
use sat_ui::paint::{Fonts, color};
use sat_ui::palette::{self, Action, PaletteLayout, PaletteView};
use sat_ui::panel::{self, PanelView};
use sat_ui::patch::{self, Moment, PatchHit, PatchLayout, PatchView};
use sat_ui::piano_roll::{self, RollGeom, RollHit, RollView, Tool, clip_notes, next_snap};
use sat_ui::pop::Pop;
use sat_ui::randomize;
use sat_ui::roll_edit::{self, Edited};
use sat_ui::session::{ColKey, Due, SessionHit, SessionView};
use sat_ui::settings::{Section, SettingsHit, SettingsLayout, SettingsView};
use sat_ui::shell::{self, BottomButton, Frame, MainView, ShellLayout, TopButton, TransportButton};
use sat_ui::signals;
use sat_ui::steps::{StepField, StepGeom, StepHit, StepView};
use sat_ui::time_zoom::TimeZoom;
use vello::kurbo::{Point, Rect, Vec2};
use vello::util::{RenderContext, RenderSurface};
use vello::{AaConfig, RenderParams, Renderer, RendererOptions, Scene, wgpu};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::{Window, WindowId};

use project::Project;

const MAX_BLOCK: usize = 1024;
const FALLBACK_RATE: f64 = 48_000.0;
/// Pixels of knob travel for its full range.
const KNOB_TRAVEL: f64 = 160.0;
const DOUBLE_CLICK: Duration = Duration::from_millis(350);
/// The interface scale a window opens at: a little under the display's,
/// so more fits in one window.
const UI_SCALE: f64 = 0.9;

/// An output whose callback has not run for this long is given up.
const OUTPUT_HANGS: Duration = Duration::from_secs(4);
/// How soon a device is looked for again.
const OUTPUT_RETRY: Duration = Duration::from_secs(2);

/// How the output is doing.
#[derive(Debug, Clone, Copy, Default)]
struct OutputWatch {
    /// The callback count, and when it last moved.
    calls: u32,
    moved: Option<Instant>,
    /// With no output: when to look for one again, and how often that was.
    next: Option<Instant>,
    tries: u32,
}

/// Audio and transport, tied to one compiled schedule.
struct Playback {
    handle: Option<EngineHandle>,
    compiled: Compiled,
    /// The signals looked at, kept from one schedule to the next.
    probes: Arc<sat_engine::Probes>,
    output: Option<audio::Output>,
    playing: bool,
    /// Used when there is no audio device: a wall clock drives the playhead.
    clock: Option<(Instant, Ticks)>,
    status: String,
    /// The decoded sounds samplers play.
    pool: sat_disk::Pool,
    /// The plugin modules' host processes.
    hosts: plugins::Hosts,
    /// Stretched audio, rendered beside playback.
    stretches: sat_compile::Stretches,
    /// When a schedule with newly rendered audio last went in.
    stretched_at: Instant,
    /// Where play last started (or was located to while playing): where
    /// stopping returns to.
    play_start: Ticks,
    /// Dropouts already reported.
    xruns_seen: u32,
    /// MIDI controllers.
    midi: midi::Midi,
    /// The live targets the engine was last told.
    live_sent: Option<sat_engine::LiveTargets>,
    /// Whether the MIDI light was lit when last drawn.
    midi_lit_drawn: bool,
    /// The metronome: on, and its level in dB.
    click: (bool, i8),
    /// Threads the engine runs on, the audio thread included (`None`: auto).
    threads: Option<u8>,
    /// How often the engine's transport had looped when last looked at.
    laps: u16,
    /// Locates sent to the engine, and where the last one went: until the
    /// engine has done them all, that is where the playhead is.
    located: (u32, Ticks),
    /// Moves of the playhead (from, to) the session has not followed yet.
    jumps: Vec<(Ticks, Ticks)>,
    /// The output being looked after.
    watch: OutputWatch,
    /// When tracks that ran away were last started again.
    restarts: Vec<Instant>,
    /// What went wrong and has not been shown yet.
    trouble: Option<String>,
    /// Tests run the engine by hand instead of in a device.
    #[cfg(test)]
    bench: Option<sat_engine::Engine>,
}

impl Playback {
    fn start(
        doc: &Document,
        pool: sat_disk::Pool,
        buffer: Option<u32>,
        threads: Option<u8>,
        midi_inputs: std::collections::BTreeMap<String, bool>,
    ) -> Playback {
        let rate = audio::device_rate().unwrap_or(FALLBACK_RATE);
        let mut hosts = plugins::Hosts::default();
        hosts.sync(doc, rate, MAX_BLOCK);
        let cores = std::thread::available_parallelism().map_or(2, |n| n.get());
        let stretches = sat_compile::Stretches::in_background((cores / 2).clamp(1, 3));
        let mut compiled = sat_compile::compile_with_plugins(doc, rate, MAX_BLOCK, pool.sounds(), &hosts, &stretches)
            .expect("project compiles");
        let probes = Arc::new(sat_engine::Probes::default());
        compiled.schedule.set_probes(&probes);
        let mut p = Playback {
            status: String::new(),
            handle: None,
            compiled,
            probes,
            output: None,
            playing: false,
            clock: None,
            pool,
            hosts,
            stretches,
            stretched_at: Instant::now(),
            play_start: Ticks::ZERO,
            xruns_seen: 0,
            midi: midi::Midi::new(midi_inputs),
            live_sent: None,
            midi_lit_drawn: false,
            click: (false, -6),
            threads,
            laps: 0,
            located: (0, Ticks::ZERO),
            jumps: Vec::new(),
            watch: OutputWatch::default(),
            restarts: Vec::new(),
            trouble: None,
            #[cfg(test)]
            bench: None,
        };
        p.open_output(doc, buffer);
        p
    }

    /// Opens the output again, at the rate the device now runs at.
    fn reopen(&mut self, doc: &Document, buffer: Option<u32>) {
        let rate = audio::device_rate().unwrap_or(self.compiled.schedule.sample_rate());
        if rate != self.compiled.schedule.sample_rate() {
            self.compile_at(doc, rate);
        }
        self.open_output(doc, buffer);
    }

    /// Looks after the output: one that has ended or hangs is given up, and
    /// a device is looked for now and then until there is one. Says what
    /// changed.
    fn watch_output(&mut self, doc: &Document, buffer: Option<u32>) -> Option<String> {
        let now = Instant::now();
        if let Some(out) = &self.output {
            let calls = out.health.calls();
            if calls != self.watch.calls || self.watch.moved.is_none() {
                self.watch.calls = calls;
                self.watch.moved = Some(now);
            }
            let hangs = self.watch.moved.is_some_and(|t| now.duration_since(t) > OUTPUT_HANGS);
            if !out.health.lost() && !hangs {
                return None;
            }
            // carry on from here, on the clock, without sound
            let here = self.playhead();
            self.output = None;
            self.handle = None;
            self.playing = false;
            self.clock = Some((now, here));
            self.status = "no audio (looking for a device)".into();
            self.watch = OutputWatch { next: Some(now + OUTPUT_RETRY), tries: 0, ..OutputWatch::default() };
            return Some("the audio device went away; looking for another".into());
        }
        if self.playing || self.watch.next.is_some_and(|t| now < t) {
            return None;
        }
        // less and less often: looking takes a moment
        self.watch.next = Some(now + OUTPUT_RETRY * (1 << self.watch.tries.min(4)));
        self.watch.tries += 1;
        if self.watch.tries == 1 || audio::device_rate().is_none() {
            return None;
        }
        self.reopen(doc, buffer);
        let out = self.output.as_ref()?;
        self.watch = OutputWatch::default();
        Some(format!("audio is back on {}", out.name))
    }

    /// (Re)opens the output with a callback of `buffer` frames, on a fresh
    /// engine running `doc`. Playback stops.
    fn open_output(&mut self, doc: &Document, buffer: Option<u32>) {
        let here = self.playhead();
        // the old stream stops before the device is opened again
        self.output = None;
        self.handle = None;
        self.playing = false;
        self.clock = None;
        let (engine, mut handle) = sat_engine::engine(self.compiled.schedule.clone(), 1024);
        // workers run tracks beside the callback, at its priority. Without
        // real-time priority other programs interrupt them halfway through a
        // track while the callback waits, which drops out far more than one
        // thread alone does: then there are none, unless asked for
        let anyway = self.threads.is_some() || !cfg!(target_os = "linux");
        let workers = sat_engine::workers_for(self.threads.map(usize::from));
        let engine = engine.with_workers(workers, move || audio::promote() || anyway).with_loudness();
        let _ = handle.send(Command::SetLoop(self.compiled.loop_samples(doc)));
        let at = self.compiled.tempo.tick_to_secs(here.0 as f64) * self.compiled.schedule.sample_rate();
        let _ = handle.send(Command::Locate(at.round() as i64));
        self.laps = 0;
        self.located = (1, here);
        let (on, db) = self.click;
        let _ = handle.send(Command::Metronome { on, level: sat_engine::db_to_gain(db as f32) });
        // the fresh engine has no live targets yet
        self.live_sent = None;
        let feed = (self.midi.attach(), self.midi.epoch());
        #[cfg(test)]
        {
            let _ = (buffer, feed);
            self.bench = Some(engine);
            self.handle = Some(handle);
        }
        #[cfg(not(test))]
        match audio::start(engine, MAX_BLOCK, buffer, Some(feed)) {
            Ok(out) => {
                sat_plug::set_buffer(out.buffer as usize);
                self.handle = Some(handle);
                self.output = Some(out);
            }
            Err(e) => {
                self.status = format!("no audio ({e})");
                self.clock = Some((Instant::now(), here));
            }
        }
        self.xruns_seen = 0;
        self.watch.moved = None;
        self.update_status();
    }

    /// Seconds from a moment of the song playing in the engine to hearing
    /// it: the output's own, plus what delay compensation holds back.
    fn latency(&self) -> f64 {
        self.output.as_ref().map_or(0.0, |o| o.latency()) + self.compensation()
    }

    /// Seconds every track is held back to line up with the latest one.
    fn compensation(&self) -> f64 {
        self.compiled.schedule.latency() as f64 / self.compiled.schedule.sample_rate()
    }

    /// The status bar's audio text: device, rate, buffer and dropouts.
    fn update_status(&mut self) {
        let Some(out) = &self.output else { return };
        let mut s = format!("{} @ {} Hz", out.name, out.sample_rate);
        if out.buffer > 0 {
            s += &format!(" · {} frames", out.buffer);
        }
        let x = out.health.xruns();
        if x > 0 {
            s += &format!(" · {x} dropout{}", if x == 1 { "" } else { "s" });
        }
        self.status = s;
    }

    /// Notices new dropouts: updates the status bar and logs them, at most
    /// once per check. Returns whether the status changed.
    fn check_health(&mut self) -> bool {
        let Some(out) = &self.output else { return false };
        let x = out.health.xruns();
        if x == self.xruns_seen {
            return false;
        }
        let peak = out.health.take_peak();
        eprintln!(
            "audio: {} dropout{} (total {x}; callback load peak {:.0}%{})",
            x - self.xruns_seen,
            if x - self.xruns_seen == 1 { "" } else { "s" },
            peak * 100.0,
            if out.health.realtime() { "" } else { ", normal priority" }
        );
        self.xruns_seen = x;
        self.update_status();
        true
    }

    fn send(&mut self, c: Command) {
        if let Some(h) = &mut self.handle {
            let _ = h.send(c);
            h.collect_garbage();
        }
    }

    /// Sends launches timed on the clock as last looked at.
    fn send_timed(&mut self, cmds: Vec<Command>) {
        self.send(Command::LaunchLap(self.laps));
        for c in cmds {
            self.send(c);
        }
    }

    /// How often the transport has looped since the last call.
    fn new_laps(&mut self) -> u16 {
        let Some(h) = &self.handle else { return 0 };
        let laps = h.telemetry().clock().1;
        laps.wrapping_sub(std::mem::replace(&mut self.laps, laps))
    }

    /// Recompiles after a structural edit and swaps the new schedule in.
    fn recompile(&mut self, doc: &Document) {
        self.compile_at(doc, self.compiled.schedule.sample_rate());
    }

    /// Restarts a track whose sound ran away or failed, unless it keeps
    /// doing it: then it stays silent until something is changed. Says so.
    fn restart_shut(&mut self, doc: &Document) -> Option<String> {
        let node = self.compiled.schedule.alarm().take()?;
        let name = sat_compile::track_of(doc, node).and_then(|t| doc.tracks.get(&t)).map_or("a track", |t| &t.name);
        let now = Instant::now();
        self.restarts.retain(|t| now.duration_since(*t) < Duration::from_secs(10));
        if self.restarts.len() >= 3 {
            return Some(format!("{name} keeps running away (too much feedback?): silent until you change it"));
        }
        self.restarts.push(now);
        let said = format!("{name} ran away and was started again (too much feedback?)");
        self.recompile(doc);
        Some(said)
    }

    fn compile_at(&mut self, doc: &Document, rate: f64) {
        self.hosts.sync(doc, rate, MAX_BLOCK);
        let sounds = self.pool.sounds();
        match sat_compile::compile_with_plugins(doc, rate, MAX_BLOCK, sounds, &self.hosts, &self.stretches) {
            Ok(mut c) => {
                c.schedule.set_probes(&self.probes);
                self.send(Command::Swap(Box::new(c.schedule.clone())));
                self.send(Command::SetLoop(c.loop_samples(doc)));
                self.compiled = c;
            }
            Err(e) => self.trouble = Some(format!("the last change cannot be played: {e}")),
        }
    }

    /// Swaps in stretched audio that has been rendered, all of it at once
    /// or a few times a second. Returns whether it did.
    fn take_stretched(&mut self, doc: &Document) -> bool {
        let soon = self.stretches.waiting() > 0 && self.stretched_at.elapsed() < Duration::from_millis(400);
        if soon || !self.stretches.arrived() {
            return false;
        }
        self.stretched_at = Instant::now();
        self.recompile(doc);
        true
    }

    fn playhead(&self) -> Ticks {
        match (&self.handle, self.clock) {
            (Some(h), _) if h.telemetry().locates() != self.located.0 => self.located.1,
            (Some(h), _) => {
                let s = h.telemetry().playhead() as f64;
                Ticks(self.compiled.tempo.sample_to_tick(s, self.compiled.schedule.sample_rate()).round() as i64)
            }
            (None, Some((t0, from))) if self.playing => {
                let secs = self.compiled.tempo.tick_to_secs(from.0 as f64) + t0.elapsed().as_secs_f64();
                Ticks(self.compiled.tempo.secs_to_tick(secs) as i64)
            }
            (None, Some((_, from))) => from,
            _ => Ticks::ZERO,
        }
    }

    fn toggle(&mut self) {
        let here = self.playhead();
        if !self.playing {
            self.play_start = here;
        }
        self.playing = !self.playing;
        self.clock = Some((Instant::now(), here));
        self.send(if self.playing { Command::Play } else { Command::Stop });
    }

    fn stop(&mut self) {
        if self.playing {
            self.toggle();
        }
    }

    /// Stops, then with `back` returns to where play started.
    fn stop_at(&mut self, back: bool) {
        if self.playing {
            self.toggle();
            if back {
                self.locate(self.play_start);
            }
        }
    }

    /// Switches the metronome and sets its level.
    fn set_click(&mut self, on: bool, db: i8) {
        self.click = (on, db);
        self.send(Command::Metronome { on, level: sat_engine::db_to_gain(db as f32) });
    }

    /// Counts in `bars` bars at the playhead's tempo and metre, then plays.
    fn count_in(&mut self, doc: &Document, bars: u8) {
        let here = self.playhead();
        let sr = self.compiled.schedule.sample_rate();
        let sig = doc.meter_map().map(|m| m.sig_at(here)).unwrap_or(sat_doc::sat_time::TimeSig::FOUR_FOUR);
        let step =
            sig.beat_len().0 as f64 / sat_doc::sat_time::PPQ as f64 * 60.0 / self.compiled.tempo.bpm_at(here) * sr;
        let per_bar = sig.num.max(1) as u32;
        let len = (step * (per_bar * bars as u32) as f64).round() as i64;
        self.play_start = here;
        self.playing = true;
        self.clock = Some((Instant::now(), here));
        self.send(Command::CountIn { len, step, per_bar });
    }

    /// Beats of count-in still to go, while counting in.
    fn counting_in(&self) -> Option<u32> {
        let h = self.handle.as_ref()?;
        let left = h.telemetry().count_in();
        if left <= 0 {
            return None;
        }
        let step = 60.0 / self.compiled.tempo.bpm_at(self.playhead()) * self.compiled.schedule.sample_rate();
        Some((left as f64 / step).ceil().max(1.0) as u32)
    }

    fn locate(&mut self, t: Ticks) {
        self.jumps.push((self.playhead(), t));
        if self.playing {
            self.play_start = t;
        }
        self.clock = Some((Instant::now(), t));
        let s = self.compiled.sample(t);
        self.send(Command::Locate(s));
        self.located = (self.located.0.wrapping_add(1), t);
    }

    /// Brings the mixer's meters up to date with the engine, `dt` seconds
    /// after the last time.
    fn update_levels(&self, doc: &Document, levels: &mut Levels, dt: f32) {
        let running = self.handle.is_some();
        for t in doc.tracks.keys() {
            let meter = self.compiled.meter(*t).filter(|_| running);
            let (peak, rms) = meter.map(|m| (m.take(), m.rms())).unwrap_or_default();
            levels.tracks.entry(*t).or_default().update(peak, rms, dt);
        }
        if let Some(h) = &self.handle {
            levels.loudness = h.telemetry().loudness();
        }
        levels.tracks.retain(|t, _| doc.tracks.contains_key(t));
    }
}

/// How a drag moves its value.
#[derive(Debug, Clone, Copy)]
enum Axis {
    /// Up raises the value; `travel` px covers the whole range.
    Vertical { travel: f64 },
    /// Right raises the value.
    Horizontal { travel: f64 },
}

/// A euclid step being pressed: released in place it toggles (a cell) or
/// steps on (a ratchet field); dragged up or down it sets `field`.
#[derive(Debug, Clone, Copy)]
struct StepDrag {
    module: ModuleId,
    clip: ClipId,
    lane: usize,
    step: usize,
    field: StepField,
    press: Point,
    start: f64,
    moved: bool,
    cell: bool,
}

/// A ring of the euclid's circle being pressed: released in place, a picked
/// ring's step switches (another ring is just picked); dragged round, the
/// ring turns.
#[derive(Debug, Clone)]
struct RingDrag {
    module: ModuleId,
    clip: ClipId,
    lane: usize,
    step: usize,
    /// It was the picked ring already.
    picked: bool,
    dial: sat_ui::steps::Dial,
    /// Its steps.
    steps: usize,
    /// Where round the circle the pointer was last, and how far it has gone.
    last: f64,
    turned: f64,
    /// Steps turned so far, and whether it turned at all.
    done: i64,
    moved: bool,
}

/// Pixels a step setting's drag travels from 0 to 1.
const STEP_TRAVEL: f64 = 120.0;

/// A fader or knob being dragged.
#[derive(Debug, Clone)]
struct Drag {
    target: ParamTarget,
    axis: Axis,
    from: Point,
    start: f64,
}

/// A piano-roll drag. Each keeps the notes and selection from when it began,
/// so every move recomputes from the same starting point.
#[derive(Debug, Clone)]
enum RollDrag {
    /// Move the selection; `anchor` is the note under the pointer.
    Move { notes: Vec<Note>, sel: Vec<usize>, anchor: Note, from: Point },
    /// Resize the selection by the anchor note's end.
    Resize { notes: Vec<Note>, sel: Vec<usize>, anchor: Note, from: Point },
    /// Set the selection's value in a note lane (velocity, pan, gain), or
    /// with `range` its range picked every play, measured from `anchor`.
    Velocity { notes: Vec<Note>, sel: Vec<usize>, value: randomize::NoteValue, range: Option<Note> },
    /// Set an every-play slider for the target notes.
    Range { notes: Vec<Note>, sel: Vec<usize>, value: randomize::NoteValue, slider: Rect },
    /// Box-select from a point; `keep` is the selection to add to.
    Box { from: Point, keep: Vec<usize> },
    /// Move point `index` of the clip's envelope for `target`.
    Envelope { target: ParamTarget, index: usize, points: Vec<Breakpoint> },
    /// Move point `index` of the curve note `note` plays in dimension `dim`;
    /// `id` names the curves the drag makes for it.
    Curve {
        notes: Vec<Note>,
        note: usize,
        dim: sat_doc::Dim,
        id: sat_doc::CurveId,
        index: usize,
        points: Vec<Breakpoint>,
    },
    /// Set a randomize amount from its slider.
    Amount { param: piano_roll::Param, slider: Rect },
    /// Set a quantize slider.
    Quant { which: piano_roll::QuantSlider, slider: Rect },
}

/// The spec of a module parameter.
fn module_spec(doc: &Document, target: &ParamTarget) -> Option<&'static sat_modules::ParamSpec> {
    let ParamTarget::Module { module, param } = target else { return None };
    sat_modules::spec(&doc.modules.get(module)?.kind, param)
}

/// One direction of a display's handle.
#[derive(Debug, Clone)]
struct HandleAxis {
    /// The parameter, or the macro that drives it.
    target: ParamTarget,
    /// Where its knob was at the press (0-1).
    start: f64,
    /// The drag that turns the knob all the way, in px.
    travel: f64,
}

/// A drag in a grid.
#[derive(Debug, Clone)]
enum PatchDrag {
    /// Moving cards: one by its header, those picked, or a group's by its
    /// card or tab. From where on the canvas, and where each was.
    Cards { from: Point, start: Vec<(ModuleId, (f32, f32))> },
    /// Pulling a cable from an output, at `start` on the canvas; `detach` is the cable picked up off an input.
    Wire { from: PortRef, kind: PortKind, start: Point, detach: Option<CableId> },
    /// Panning the canvas.
    Pan { from: Point, start: Vec2 },
    /// Moving the view by the minimap.
    Minimap,
    /// Moving a drum rack pad to another note: up is higher.
    PadNote { module: ModuleId, note: u8, from: Point, start: u8 },
    /// Moving a groove's step: later to the right, louder up.
    Groove { module: ModuleId, step: usize, rect: Rect },
    /// Moving a display's handle: what it sets sideways and up.
    Handle { from: Point, x: Option<HandleAxis>, y: Option<HandleAxis> },
    /// Setting a modulation route's depth by its band: right is more, a
    /// row's width is the whole range.
    /// `up`: dragging up is more (a knob in mapping mode); `fresh`: the
    /// route was made by this drag, and goes again if it ends at zero.
    Depth { route: ModRouteId, from: Point, start: f32, travel: f64, up: bool, fresh: bool },
}

/// A recording in progress: the input captured since record was pressed,
/// and the notes played on controllers.
struct Recording {
    /// Tracks recording audio.
    tracks: Vec<TrackId>,
    /// Timeline seconds where it started.
    start: f64,
    /// The loop, in seconds, if the transport loops.
    looping: Option<(f64, f64)>,
    l: Vec<f32>,
    r: Vec<f32>,
    /// The input so far, kept on disk.
    keeper: Option<takes::Keeper>,
    /// Input frames from before the start (the count-in, and as late as
    /// the input is), dropped at the end.
    skip: usize,
    /// Tracks recording notes.
    midi_tracks: Vec<TrackId>,
    /// The notes played so far, at the timeline ticks they were heard at.
    played: Vec<sat_ui::midi_record::Played>,
    /// Where recording (after any count-in) starts.
    start_tick: Ticks,
    /// The loop in ticks, if the transport loops.
    loop_ticks: Option<(Ticks, Ticks)>,
    /// The playhead went round the loop.
    wrapped: bool,
    /// The playhead at the last poll.
    last_tick: Ticks,
    /// The notes played so far on a straight timeline (loop wraps undone),
    /// for launcher recordings.
    lin: Vec<sat_ui::midi_record::Played>,
    unwrap: sat_ui::midi_record::Unwrap,
    head_unwrap: sat_ui::midi_record::Unwrap,
    /// The playhead on that straight timeline.
    lin_head: Ticks,
    /// Recording into a launcher slot.
    slot: Option<SlotRec>,
    /// Launched clips being overdubbed: track, clip, where it started.
    session_clips: Vec<(TrackId, ClipId, Ticks)>,
}

impl Recording {
    #[allow(clippy::too_many_arguments)]
    fn new(
        here: Ticks,
        loop_ticks: Option<(Ticks, Ticks)>,
        tracks: Vec<TrackId>,
        start: f64,
        looping: Option<(f64, f64)>,
        skip: usize,
        midi_tracks: Vec<TrackId>,
        session_clips: Vec<(TrackId, ClipId, Ticks)>,
    ) -> Recording {
        let len = loop_ticks.map_or(Ticks::ZERO, |(a, b)| b - a);
        let mut unwrap = sat_ui::midi_record::Unwrap::new(len);
        let mut head_unwrap = sat_ui::midi_record::Unwrap::new(len);
        unwrap.at(here);
        let lin_head = head_unwrap.at(here);
        Recording {
            tracks,
            start,
            looping,
            l: Vec::new(),
            r: Vec::new(),
            keeper: None,
            skip,
            midi_tracks,
            played: Vec::new(),
            start_tick: here,
            loop_ticks,
            wrapped: false,
            last_tick: here,
            lin: Vec::new(),
            unwrap,
            head_unwrap,
            lin_head,
            slot: None,
            session_clips,
        }
    }
}

/// A launcher slot being recorded into (positions on the straight timeline).
struct SlotRec {
    track: TrackId,
    scene: sat_doc::SceneId,
    start: Ticks,
    /// Where it ends, once asked to.
    end: Option<Ticks>,
    /// The clip, once made (just before the end, so it plays on the beat).
    made: Option<ClipId>,
}

/// A drag on an audio clip in the arrange view.
#[derive(Debug, Clone)]
enum AudioDrag {
    /// Moving a point in the automation clip editor.
    AutoPoint { clip: ClipId, target: ParamTarget, index: usize, points: Vec<Breakpoint> },
    /// Bending a segment in the automation clip editor (alt drag): the
    /// segment from point `index`, its bend and the pointer's y at the press.
    AutoBend { clip: ClipId, target: ParamTarget, index: usize, start: f32, y: f64, points: Vec<Breakpoint> },
    /// Swiping a take lane: the take plays over the swiped range (or, for
    /// a click, over the comp segment under the press).
    Comp { clip: ClipId, take: u16, origin: Ticks, from: Ticks, start: Box<sat_doc::AudioClip> },
    /// Moving a fade handle.
    Fade { clip: ClipId, origin: Ticks, out: bool },
    /// Dragging a field of the audio clip editor.
    Field { clip: ClipId, field: sat_ui::audio_edit::AudioField, from: f64, start: f64 },
    /// Dragging warp pin `index` of the clip in the audio clip editor.
    Pin { clip: ClipId, index: usize },
}

/// What dropping a clip from a launcher slot does.
#[derive(Debug, Clone, Copy)]
enum Drop {
    /// Place it in the arrangement at this tick.
    Arrange(Ticks),
    /// Put it in its track's (or its lane's) launcher slot in this scene.
    Slot(sat_doc::SceneId),
}

/// Whether a drag of clips moves copies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Copies {
    /// It moves the clips themselves.
    No,
    /// It will, once the pointer moves.
    ToMake,
    /// It does.
    Made,
}

/// A drag on a clip placement in the arrange view. Each keeps the span the
/// placement had when the drag began, so every move recomputes from it.
#[derive(Debug, Clone)]
enum ClipDrag {
    /// Moving the selection, grabbed by `anchor` at `press`: along the
    /// timeline live, and to other tracks on release. `copy` (alt at the
    /// press) moves copies instead, made once the pointer has moved.
    Move { anchor: PlacementId, items: Vec<(PlacementId, Span)>, press: Point, copy: Copies, add: bool },
    /// Dragging its left or right edge.
    Trim { placement: PlacementId, from: Span, x: f64, right: bool },
}

/// A drag on empty timeline drawing a time selection from `anchor` (a
/// snapped tick) at screen y `y`.
#[derive(Debug, Clone, Copy)]
struct SelDrag {
    anchor: Ticks,
    y: f64,
    press: Point,
    add: bool,
}

/// An entry of the lane picker: a lane to add, or a module whose
/// parameters open in a second menu.
#[derive(Debug, Clone)]
enum LanePick {
    Add(ParamTarget),
    Module(ModuleId),
}

/// A drag on an automation lane.
#[derive(Debug, Clone)]
enum AutoDrag {
    /// One point, from where the lane's points were.
    Point { lane: LaneId, index: usize, pts: Vec<Breakpoint> },
    /// The selected points together, from the press.
    Many { lane: LaneId, sel: Vec<usize>, pts: Vec<Breakpoint>, press: Point },
    /// Bend the segment that starts at `index`.
    Bend { lane: LaneId, index: usize, pts: Vec<Breakpoint>, press: Point, start: f32, rising: bool },
    /// Box-select points on a lane; `keep` is the selection to add to.
    Box { lane: LaneId, from: Point, keep: Vec<usize> },
}

/// What a right-click menu was opened on.
#[derive(Debug, Clone)]
enum Target {
    /// The row of a module, at a tick.
    BlockRow(ModuleId, Ticks),
    /// Work left unsaved, in this folder.
    Unsaved(PathBuf),
    /// A recording that was cut off.
    Take(takes::Cut),
    /// The groove of a module or of a setting.
    Groove(Place),
    /// The root of a scale.
    ScaleRoot(Place),
    /// Which scale it is.
    ScaleName(Place),
    /// The ready-made progressions of a chord builder, for a clip.
    Progression(ModuleId, ClipId),
    /// A folder of samples in the browser.
    Folder(PathBuf),
    /// The browser's folder of plugins.
    Plugins,
    /// The panel's +, for a track.
    QuickAdd(TrackId),
    /// A macro in the panel.
    QuickMacro(sat_ui::quick::MacroRef),
    /// A card of a track's panel.
    QuickCard(TrackId, sat_ui::quick::CardId),
    /// What goes through a cable or a port, and the cables there.
    Signal(PortRef, Vec<CableId>),
    /// A setting of the patch's scopes, or of a pinned one.
    Look(Option<ModuleId>, signals::Part),
    /// The tracks and clips a patch can switch to.
    Places(Vec<pop::Place>),
    /// A knob in the patch.
    Knob(ModuleId, &'static str),
    /// The toolbar's snap.
    Snap,
    /// The toolbar's launch quantization.
    LaunchQuant,
    /// The metre in force at a tick.
    Metre(Ticks),
    /// The button that adds a track.
    NewTrack,
    /// The selected clips.
    Clips,
    /// A module's dropdown: its choices.
    Choice(ModuleId, &'static str),
    /// A new modulation's source (then [`Target::ModKnob`]): for one
    /// module's knobs, or any on the zone.
    ModSource { zone: sat_doc::ZoneId, module: Option<ModuleId>, knob: Option<&'static str>, sources: Vec<PortRef> },
    /// A new modulation's knob, for `source`.
    ModKnob { zone: sat_doc::ZoneId, source: PortRef, knobs: Vec<(ModuleId, &'static str)> },
    /// What a plugin's knob turns: one of these parameters.
    Turn(ModuleId, &'static str, Vec<sat_doc::PluginKnob>),
    /// The same, first the group it is in.
    TurnGroup(ModuleId, &'static str, Vec<String>),
    /// What scales a route ("via"): none, or one of these outputs.
    Via(ModRouteId, Vec<PortRef>),
    /// Empty timeline on a track (or over the time selection).
    Lane(Option<TrackId>, Ticks),
    /// A track header.
    Header(TrackId),
    /// The VCA for a track: none, one of these, or a new one.
    Vca(TrackId, Vec<TrackId>),
    /// A track's send to a return (its mixer knob).
    Send(TrackId, TrackId),
    /// A song section.
    Section(sat_doc::SectionId),
    /// The lane picker for a track.
    Lanes(TrackId, Vec<LanePick>),
    /// Points on a lane (the segment menu when one point).
    Points(LaneId, Vec<usize>),
    /// A lane's empty space.
    AutoLane(LaneId),
    /// The File menu, with the recent projects it lists.
    File(Vec<PathBuf>),
    /// A track's automation from `start` to `end`, for an automation clip
    /// (in a scene's slot, if one was right-clicked).
    Capture { track: TrackId, start: Ticks, end: Ticks, scene: Option<sat_doc::SceneId> },
    /// The clip in a launcher slot.
    Slot(ColKey, sat_doc::SceneId),
    /// A list of a clip's launch settings.
    ClipLaunch(ClipId, launcher::LaunchList),
    /// The ways to stretch an audio clip.
    WarpMode(ClipId),
    /// The ways to write an audio clip down as notes.
    ToMidi(ClipId),
    /// A module in the patch view (on a track).
    PatchModule(ModuleId, TrackId),
    /// A grouped module's knob (`port` false) or port in the patch view.
    GroupItem { module: ModuleId, key: &'static str, port: bool },
    /// A lane's automation from `start` to `end`: an automation clip placed
    /// there, or (with a scene) put in the lane's slot in that scene.
    LaneRange { lane: LaneId, start: Ticks, end: Ticks, scene: Option<sat_doc::SceneId> },
}

/// A drag on a song section: its body (to move it and its music) or its
/// right edge (to resize the marker).
#[derive(Debug, Clone, Copy)]
struct SectionDrag {
    id: sat_doc::SectionId,
    press: Point,
    edge: bool,
}

/// A drag that changes the arrangement's view, not the song.
#[derive(Debug, Clone, Copy)]
enum ViewDrag {
    /// A header's bottom edge: the row's height when the drag began.
    RowEdge { size: RowSize, h: f64, y: f64 },
    /// The ruler's bar numbers: up and down zooms time around the tick
    /// grabbed, sideways scrolls; a click without moving locates.
    Ruler { press: Point, tick: f64, px_per_bar: f64, moved: bool },
}

/// A drag in the ruler's loop strip: the part grabbed, the loop as it was,
/// and the snapped tick of the press.
#[derive(Debug, Clone, Copy)]
struct LoopDrag {
    part: LoopPart,
    from: sat_doc::LoopRange,
    at: Ticks,
    press: Point,
}

/// The loop's range when the loop is on, else the whole song.
fn loop_or_song(doc: &Document) -> (Ticks, Ticks) {
    let lr = doc.loop_range;
    if lr.enabled && lr.end > lr.start { (lr.start, lr.end) } else { sat_ui::arrange::song_span(doc) }
}

/// The comp with `take` over the segment of `a` holding clip time `at`.
fn comp_segment(a: &sat_doc::AudioClip, at: Ticks, take: u16, len: Ticks) -> sat_doc::AudioClip {
    let i = a.comp.iter().take_while(|s| s.start <= at).count().saturating_sub(1);
    let start = a.comp.get(i).map_or(Ticks::ZERO, |s| s.start);
    let end = a.comp.get(i + 1).map_or(len, |s| s.start);
    a.comped(start, end, take, len)
}

/// Does any track hear its input (so the input should be open)?
fn monitored(doc: &Document) -> bool {
    doc.tracks.values().any(|t| match t.monitor {
        sat_doc::Monitor::In => t.kind == TrackKind::Track,
        sat_doc::Monitor::Auto => t.armed,
        sat_doc::Monitor::Off => false,
    })
}

/// The tracks notes from MIDI controllers play, as in Live: the armed
/// tracks, or the selected track when none is armed, plus any track that
/// always hears its input. A track whose monitoring is off hears nothing.
fn live_tracks(doc: &Document, selected: Option<TrackId>) -> Vec<TrackId> {
    let plays = |t: &&sat_doc::Track| t.kind == TrackKind::Track && t.monitor != sat_doc::Monitor::Off;
    let mut out: Vec<TrackId> = doc
        .tracks
        .values()
        .filter(plays)
        .filter(|t| t.armed || t.monitor == sat_doc::Monitor::In)
        .map(|t| t.id)
        .collect();
    let any_armed = doc.tracks.values().any(|t| t.armed && t.kind == TrackKind::Track);
    if !any_armed
        && let Some(t) = selected.and_then(|t| doc.tracks.get(&t)).filter(|t| plays(t))
        && !out.contains(&t.id)
    {
        out.push(t.id);
    }
    out
}

/// The time now, to seed random choices with.
fn now_nanos() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64)
}

/// Clip time snapped to the sixteenth it falls in.
fn snap16(t: Ticks) -> Ticks {
    let s = Ticks::sixteenths(1).0;
    Ticks(t.0.div_euclid(s) * s)
}

/// A parameter's position (0–1) on its control.
fn position_of(doc: &Document, target: &ParamTarget) -> f64 {
    match target {
        ParamTarget::Gain(t) => controls::fader_pos(doc.tracks[t].mixer.gain_db),
        ParamTarget::Pan(t) => controls::pan_pos(doc.tracks[t].mixer.pan),
        ParamTarget::SendLevel { track, target } => doc.tracks[track]
            .sends
            .iter()
            .find(|s| s.target == *target)
            .map(|s| controls::fader_pos(s.level_db))
            .unwrap_or(0.0),
        ParamTarget::Macro { .. } => doc.base_value(target).unwrap_or(0.0).clamp(0.0, 1.0) as f64,
        ParamTarget::Module { .. } => match (module_spec(doc, target), sat_modules::shared::base_value(doc, target)) {
            (Some(s), v) => s.pos(s.clamp(v.unwrap_or(s.default))),
            _ => 0.0,
        },
        _ => 0.0,
    }
}

/// The value a control position sets.
fn value_at(doc: &Document, target: &ParamTarget, pos: f64) -> f32 {
    match target {
        ParamTarget::Pan(_) => controls::pan_at(pos),
        ParamTarget::Module { .. } => module_spec(doc, target).map_or(0.0, |s| s.at(pos)),
        ParamTarget::Macro { .. } => ((pos.clamp(0.0, 1.0) * 1000.0).round() / 1000.0) as f32,
        _ => controls::fader_db(pos),
    }
}

/// Whether a controller knob can move `target` now (it exists, and a send
/// is there to turn).
fn mappable(doc: &Document, target: &ParamTarget) -> bool {
    match target {
        ParamTarget::Gain(t) | ParamTarget::Pan(t) => doc.tracks.contains_key(t),
        ParamTarget::SendLevel { track, target } => {
            doc.tracks.get(track).is_some_and(|t| t.sends.iter().any(|s| s.target == *target))
        }
        ParamTarget::Macro { zone: grid, .. } => doc.zones.contains_key(grid),
        ParamTarget::Module { .. } => module_spec(doc, target).is_some(),
        _ => false,
    }
}

/// What a mapped knob at `value` (0–127) sets, when it is mapped to
/// something that is there and the value changes.
fn knob_value(doc: &Document, knob: sat_doc::MidiCc, value: u8) -> Option<(ParamTarget, f32)> {
    let target = doc.midi_map.get(&knob)?;
    if !mappable(doc, target) {
        return None;
    }
    let v = value_at(doc, target, value.min(127) as f64 / 127.0);
    let now = value_at(doc, target, position_of(doc, target));
    ((v - now).abs() > f32::EPSILON).then(|| (target.clone(), v))
}

/// How long a controller rests before its moves become one undo step.
const CC_IDLE: Duration = Duration::from_millis(400);

/// The value double-click resets a control to.
fn default_value(doc: &Document, target: &ParamTarget) -> f32 {
    match target {
        ParamTarget::SendLevel { .. } => SILENT_DB,
        ParamTarget::Module { .. } => module_spec(doc, target).map_or(0.0, |s| s.default),
        _ => 0.0,
    }
}

struct Gfx {
    window: Arc<Window>,
    surface: RenderSurface<'static>,
    renderer: Renderer,
}

struct App {
    project: Project,
    history: History,
    arrange: ArrangeState,
    panel: PanelView,
    /// Which docked areas show, and their sizes.
    dock: Dock,
    /// A resize handle being dragged.
    dock_drag: Option<Handle>,
    /// The top bar's tempo being dragged: from where, and what it was.
    tempo_drag: Option<(Point, f64)>,
    /// A step of a groove being moved on its card, on the display there.
    groove_drag: Option<(Place, usize, Rect)>,
    /// The card open over the window.
    pop: Option<sat_ui::pop::PopView>,
    /// What the bottom panel shows, and whether it is open, with the view
    /// that is away (the song's while the patch shows, and the other way).
    other_panel: (PanelView, bool),
    /// The interface scale on top of the display's (ctrl = / ctrl - / ctrl 0).
    ui_scale: f64,
    mixer_scroll: f64,
    levels: Levels,
    playback: Playback,
    ctx: RenderContext,
    gfx: Option<Gfx>,
    fonts: Fonts,
    look: sat_theme::Look,
    theme: sat_theme::Theme,
    scene: Scene,
    cursor: Point,
    mods: ModifiersState,
    shell: Option<ShellLayout>,
    layout: Option<ArrangeLayout>,
    mixer: Option<MixerLayout>,
    drag: Option<Drag>,
    roll: RollView,
    roll_geom: Option<RollGeom>,
    roll_drag: Option<RollDrag>,
    steps: StepView,
    step_geom: Option<StepGeom>,
    step_drag: Option<StepDrag>,
    ring_drag: Option<RingDrag>,
    chords: sat_ui::chords::ChordView,
    chord_geom: Option<sat_ui::chords::ChordGeom>,
    /// A chord sounding live: the track and its pitches, and whether a key
    /// (rather than the mouse) holds it.
    live_chord: Option<(TrackId, Vec<u8>, bool)>,
    view: MainView,
    /// The view a grid's back button returns to.
    /// The command palette, while open.
    palette: Option<PaletteView>,
    palette_layout: Option<PaletteLayout>,
    grid: PatchView,
    /// The signals whose pictures are held still.
    frozen: Vec<u64>,
    /// What pictures of sound were a moment ago.
    pictures: sat_ui::visual::Kept,
    grid_layout: Option<PatchLayout>,
    /// Space held over the patch: a drag pans (true once one has), a
    /// release without one plays as usual.
    space_pan: Option<bool>,
    /// The view F returns to after fitting the patch.
    grid_back: Option<(f64, Vec2)>,
    /// The patch has just opened: fit it on the canvas in the next frame.
    grid_fit: bool,
    /// What the session is playing and queued.
    session: SessionView,
    /// A gate or repeat clip in the launcher held down.
    held: Option<launcher::Held>,
    /// The inspector's follow action chance being dragged: its clip and bar.
    chance_drag: Option<(ClipId, Rect)>,
    /// The browser's search, folds and selection, and its layout.
    browser: BrowserView,
    browser_layout: Option<BrowserLayout>,
    /// What is being tried, heard or dragged out of the browser.
    browse: browse::Browse,
    /// The quick-tweak panel, as drawn, and what is dragged in it.
    quick: sat_ui::quick::QuickView,
    quick_layout: Option<sat_ui::quick::QuickLayout>,
    quick_drag: Option<quick::QuickDrag>,
    /// The settings window's section, when open, and its layout.
    settings: Option<Section>,
    settings_layout: Option<SettingsLayout>,
    /// A clip being dragged out of a launcher slot, and where the press was.
    slot_drag: Option<(ClipId, Point)>,
    /// Macro learn mode: the next touched parameter maps to a free macro.
    learn: bool,
    /// MIDI map mode (Live's ctrl m): `None` when off, else the control
    /// clicked last, which the next controller move maps to.
    midi_map: Option<Option<ParamTarget>>,
    /// When a mapped controller last moved a value, while its moves are
    /// gathered into one undo step.
    cc_gesture: Option<Instant>,
    pop_layout: Option<sat_ui::pop::PopLayout>,
    grid_drag: Option<PatchDrag>,
    /// When the patch last panned by a card held at its edge.
    edge_at: Option<Instant>,
    audio_drag: Option<AudioDrag>,
    audio_layout: Option<sat_ui::audio_edit::AudioEditLayout>,
    auto_layout: Option<sat_ui::auto_edit::AutoEditLayout>,
    /// The patch gone back to the song from, still as it was.
    grid_left: Option<sat_doc::ZoneId>,
    clip_drag: Option<ClipDrag>,
    /// A block held in a module's row.
    block_drag: Option<block_rows::BlockDrag>,
    /// A time selection being drawn in the arrangement.
    sel_drag: Option<SelDrag>,
    /// The loop brace being dragged.
    loop_drag: Option<LoopDrag>,
    /// A row being resized, or the ruler dragged to zoom.
    view_drag: Option<ViewDrag>,
    /// A header menu's automation capture (the menu's own target is the header).
    capture_target: Option<Target>,
    /// A song section being dragged.
    section_drag: Option<SectionDrag>,
    /// A scene's name held down, and where.
    scene_drag: Option<(sat_doc::SceneId, Point)>,
    /// An open right-click menu and what it was opened on.
    context: Option<(ContextMenu, Target)>,
    /// Placements copied or cut in the arrangement.
    clipboard: arrange_edit::Clipboard,
    /// Notes copied or cut in the piano roll.
    note_clipboard: roll_edit::Copied,
    /// Copied blocks.
    block_clipboard: sat_ui::blockrow::BlockClipboard,
    /// A breakpoint being dragged: its lane, index, and the lane's points when the drag began.
    auto_drag: Option<AutoDrag>,
    /// The last press was in the bottom panel (keys go to its editor), else
    /// in the main view (keys edit clips there).
    panel_focus: bool,
    /// The launcher slot the last press was on: its clip is what delete
    /// deletes and ctrl d duplicates.
    slot_focus: Option<(ColKey, sat_doc::SceneId)>,
    /// The clip last picked on each track, so selecting a track again
    /// brings back the clip it showed.
    last_clip: HashMap<TrackId, ClipId>,
    /// A track (its header or mixer strip row) is what was picked
    /// last, so Delete removes that track.
    track_focus: bool,
    /// Projects opened or saved lately, newest first.
    recent: Vec<PathBuf>,
    /// Saved presets, by name (their names are in the add menu).
    presets: Vec<sat_modules::preset::Preset>,
    /// The modules the preset being named will hold.
    preset_ids: Vec<ModuleId>,
    /// The pointer shape shown, so it is only set when it changes.
    cursor_icon: winit::window::CursorIcon,
    /// Length of the last drawn or resized note.
    note_len: sat_doc::sat_time::Ticks,
    /// Stopping returns the playhead to where play started.
    stop_returns: bool,
    /// The audio callback's buffer in frames (`None`: the device's default).
    buffer: Option<u32>,
    /// Bars of count-in when recording from a stop.
    count_in: u8,
    /// Record quantize grid for MIDI.
    rec_quantize: Option<Ticks>,
    /// MIDI recording adds to the clips there instead of replacing them.
    overdub: bool,
    last_click: Option<(Instant, Point)>,
    last_frame: Instant,
    /// The input, opened the first time something is recorded.
    input: Option<input::Input>,
    /// Opening the input failed; not retried until something is recorded.
    input_failed: bool,
    rec: Option<Recording>,
    quit: bool,
    /// When something last went wrong inside.
    panics: Vec<Instant>,
    /// What the status bar says for a while, and since when.
    notice: Option<(String, Instant)>,
    /// Renders in the background, the progress last drawn, and whether
    /// quitting during an export has been warned about.
    jobs: jobs::Jobs,
    job_drawn: Option<u32>,
    quit_warned: bool,
    /// The installed plugins being looked for, and what the last change in
    /// a plugin's window became.
    finder: hosting::Finder,
    plug_step: Option<hosting::Step>,
}

/// The track a song opens on: `clip`'s, else its first (a song's tracks
/// have their sound and panel before they have clips).
fn track_shown(doc: &Document, clip: Option<ClipId>) -> Option<TrackId> {
    clip.and_then(|c| doc.clips.get(&c))
        .map(|c| c.track)
        .or_else(|| doc.tracks_in_order().into_iter().find(|t| doc.tracks[t].kind == TrackKind::Track))
}

/// How long a notice stays in the status bar.
const NOTICE: Duration = Duration::from_secs(8);

impl App {
    /// The app showing `doc`, before it has a window.
    fn new(doc: Document, project: Project, selected: Option<ClipId>, pool: sat_disk::Pool) -> App {
        let saved = prefs::Prefs::load(prefs::Prefs::defaults());
        let playback = Playback::start(&doc, pool, saved.buffer, saved.threads, saved.midi_inputs);
        let mut arrange =
            ArrangeState { selected_clip: selected, selected_track: track_shown(&doc, selected), ..Default::default() };
        // the settings kept from the last run
        let prefs = prefs::Prefs::load(prefs::Prefs { snap: arrange.snap, ..prefs::Prefs::defaults() });
        arrange.snap = prefs.snap;
        arrange.launcher = prefs.launcher;
        arrange.timeline = prefs.timeline;
        let browse = browse::Browse::new(prefs.folders.clone());
        let mut app = App {
            project,
            history: History::new(doc, 500),
            arrange,
            panel: PanelView::Quick,
            other_panel: (PanelView::Clip, true),
            dock: Dock { panel_h: prefs.dock.roll_h, ..prefs.dock },
            dock_drag: None,
            tempo_drag: None,
            groove_drag: None,
            pop: None,
            ui_scale: prefs.ui_scale,
            mixer_scroll: 0.0,
            levels: Levels::new(),
            playback,
            ctx: RenderContext::new(),
            gfx: None,
            fonts: Fonts::new(),
            look: prefs.look,
            theme: sat_theme::Theme::of(prefs.look),
            scene: Scene::new(),
            cursor: Point::ZERO,
            mods: ModifiersState::empty(),
            shell: None,
            layout: None,
            mixer: None,
            drag: None,
            roll: RollView {
                random: sat_ui::randomize::Randomize { seed: now_nanos(), ..Default::default() },
                ..Default::default()
            },
            roll_geom: None,
            roll_drag: None,
            steps: StepView::default(),
            step_geom: None,
            step_drag: None,
            ring_drag: None,
            chords: sat_ui::chords::ChordView::default(),
            chord_geom: None,
            live_chord: None,
            view: MainView::Arrange,
            palette: None,
            palette_layout: None,
            grid: PatchView { look: prefs.scopes, ..PatchView::default() },
            frozen: Vec::new(),
            pictures: Default::default(),
            grid_layout: None,
            session: SessionView { dice: now_nanos(), ..SessionView::default() },
            held: None,
            chance_drag: None,
            browser: BrowserView {
                presets: presets::load().into_iter().map(|p| p.name).collect(),
                saved: prefs.saved.clone(),
                ..BrowserView::default()
            },
            browser_layout: None,
            browse,
            quick: Default::default(),
            quick_layout: None,
            quick_drag: None,
            settings: None,
            settings_layout: None,
            slot_drag: None,
            learn: false,
            midi_map: None,
            cc_gesture: None,
            pop_layout: None,
            grid_drag: None,
            edge_at: None,
            space_pan: None,
            grid_back: None,
            grid_fit: false,
            audio_drag: None,
            audio_layout: None,
            auto_layout: None,
            grid_left: None,
            clip_drag: None,
            block_drag: None,
            sel_drag: None,
            loop_drag: None,
            view_drag: None,
            capture_target: None,
            section_drag: None,
            scene_drag: None,
            context: None,
            clipboard: Default::default(),
            note_clipboard: Default::default(),
            block_clipboard: Default::default(),
            auto_drag: None,
            panel_focus: false,
            slot_focus: None,
            last_clip: HashMap::new(),
            track_focus: false,
            recent: recent::load(),
            presets: presets::load(),
            preset_ids: Vec::new(),
            cursor_icon: winit::window::CursorIcon::Default,
            note_len: prefs.note_len,
            stop_returns: prefs.stop_returns,
            buffer: prefs.buffer,
            count_in: prefs.count_in,
            rec_quantize: prefs.rec_quantize,
            overdub: prefs.overdub,
            last_click: None,
            last_frame: Instant::now(),
            input: None,
            input_failed: false,
            rec: None,
            quit: false,
            panics: Vec::new(),
            notice: None,
            jobs: jobs::Jobs::default(),
            job_drawn: None,
            quit_warned: false,
            finder: Default::default(),
            plug_step: None,
        };
        app.playback.set_click(prefs.metronome, prefs.click_db);
        app
    }

    fn edit(&mut self, label: &str, ops: Vec<Op>) {
        // a setting shared with the whole project is changed there
        let mut ops = sat_modules::shared::route(self.history.doc(), ops);
        // a new note maker plays in the region in view
        let shown = self.shown_clip();
        ops.extend(sat_modules::blocks::follow(self.history.doc(), &ops, shown));
        ops.extend(patch::part_new(self.history.doc(), &ops));
        // a clip goes with its last copy
        let homes = sat_ui::homes::settle(self.history.doc(), &ops);
        let gone = homes.iter().any(|op| matches!(op, Op::RemoveClip { .. }));
        ops.extend(homes);
        match self.history.apply(label, ops) {
            Ok(tx) => {
                self.after_change(tx.is_structural(), &tx.changes);
                if gone {
                    self.fix_selection();
                }
            }
            Err(e) => {
                eprintln!("{label}: {e}");
                self.say(format!("{label}: that is not possible here"));
            }
        }
    }

    /// The clip whose notes the patch of the selected track shows (see
    /// [`patch::shown_clip`]).
    fn shown_clip(&self) -> Option<ClipId> {
        let doc = self.history.doc();
        let track = match self.view {
            MainView::Grid(g) => doc.zones.get(&g).map(|z| z.track),
            MainView::Arrange => None,
        };
        let selected = self.arrange.selected_clip;
        let track =
            track.or(selected.and_then(|c| doc.clips.get(&c)).map(|c| c.track)).or(self.arrange.selected_track)?;
        patch::shown_clip(doc, track, selected)
    }

    /// Gives the roll a scale to fold to or draw in when it has none: the
    /// song's, or the list to pick one from while the song has none either.
    fn want_scale(&mut self, g: &RollGeom) {
        let Some(module) = g.module.filter(|_| self.clip_key().scale == 0) else { return };
        if self.history.doc().key.scale != 0 {
            let target = ParamTarget::Module { module, param: "key".into() };
            return self.edit("use song", vec![Op::SetValue { target, value: Uses::Song.value() }]);
        }
        self.open_pop(Pop::Setting(Place::Module(module)), Point::new(g.scale.x0, g.scale.y1 + 2.0));
    }

    /// The scale the piano roll on screen draws in; chromatic when it is off.
    fn clip_key(&self) -> sat_doc::Key {
        let roll = self.roll_target().map(|(_, m, _, _)| m);
        piano_roll::roll_key(self.history.doc(), roll)
    }

    fn after_change(&mut self, structural: bool, changes: &[sat_doc::Change]) {
        // pattern edits change the note events baked into the schedule
        // as do pattern edits and generator knobs
        let doc = self.history.doc();
        let patterns = changes.iter().any(|c| match c {
            sat_doc::Change::Pattern { .. } => true,
            sat_doc::Change::Value { target, .. } => sat_modules::shapes_notes(doc, target),
            _ => false,
        });
        if structural || patterns {
            self.playback.recompile(self.history.doc());
        } else {
            for ch in changes {
                if let sat_doc::Change::Value { target, value } = ch {
                    for cmd in self.playback.compiled.param_commands(target, *value) {
                        self.playback.send(cmd);
                    }
                }
            }
        }
    }

    /// Replaces the document (after open or new) and resets the view.
    fn load(&mut self, doc: Document) {
        self.jobs.cancel_freeze(None);
        self.playback.stop();
        self.session.clear();
        let first = doc.clips.keys().next().copied();
        self.arrange =
            ArrangeState { selected_clip: first, selected_track: track_shown(&doc, first), ..Default::default() };
        self.last_clip.clear();
        if let Some((c, t)) = first.and_then(|c| doc.clips.get(&c)).map(|x| (x.id, x.track)) {
            self.last_clip.insert(t, c);
        }
        self.track_focus = false;
        self.slot_focus = None;
        // (their curves are the old song's)
        self.note_clipboard = Default::default();
        self.mixer_scroll = 0.0;
        self.levels = Levels::new();
        self.roll = RollView {
            tool: self.roll.tool,
            snap: self.roll.snap,
            row_h: self.roll.row_h,
            fold: self.roll.fold,
            in_key: self.roll.in_key,
            side: self.roll.side,
            random: self.roll.random.clone(),
            random_mode: self.roll.random_mode,
            quant: self.roll.quant.clone(),
            ..Default::default()
        };
        self.roll_drag = None;
        self.steps = StepView::default();
        self.go(MainView::Arrange);
        self.grid = PatchView::default();
        self.grid_drag = None;
        self.audio_drag = None;
        self.clip_drag = None;
        self.block_drag = None;
        self.sel_drag = None;
        self.loop_drag = None;
        self.view_drag = None;
        self.section_drag = None;
        self.scene_drag = None;
        self.arrange.selected_section = None;
        self.arrange.renaming = None;
        self.arrange.selection.clear();
        self.arrange.time_sel = None;
        self.auto_drag = None;
        self.arrange.auto_sel = None;
        self.playback.recompile(&doc);
        self.history = History::new(doc, 500);
        self.playback.locate(Ticks::ZERO);
        self.update_title();
    }

    fn update_title(&self) {
        if let Some(g) = &self.gfx {
            let dot = if self.project.edited(self.history.version()) { " •" } else { "" };
            g.window.set_title(&format!("Signals · {}{dot}", self.project.name));
        }
    }

    /// Keeps unsaved work in an autosave before the document is replaced.
    fn keep_unsaved(&mut self) {
        // a recording belongs to the project it was started in
        if self.rec.is_some() {
            self.stop_recording();
        }
        self.settle_plugins();
        let v = self.history.version();
        if self.project.autosave(self.history.doc(), self.playback.pool.sounds(), v, true) {
            eprintln!("unsaved changes kept in {}", self.project.autosave_dir().join("backups").display());
        }
    }

    /// A WAV dropped on the window: into the shown instrument grid's (or the
    /// selected track's) sampler, adding one if the grid has none.
    fn drop_sound(&mut self, path: &Path) {
        let doc = self.history.doc();
        let grid = match self.view {
            MainView::Grid(g) if doc.zones.get(&g).is_some_and(|g| g.kind == ZoneKind::Instrument) => Some(g),
            _ => self.arrange.selected_track.and_then(|t| doc.tracks.get(&t)).and_then(|t| t.instrument_zone),
        };
        let Some(grid) = grid else {
            return self.say("select a track to drop a sound on".into());
        };
        let target = self
            .grid
            .selected
            .filter(|id| {
                doc.modules.get(id).is_some_and(|m| m.zone == grid && sat_modules::instrument::takes_sound(&m.kind))
            })
            .or_else(|| doc.modules_on(grid).find(|m| m.kind == sat_modules::instrument::SAMPLER).map(|m| m.id));
        self.load_sound(target, grid, path);
    }

    /// Shows `msg` in the status bar for a while (and logs it).
    fn say(&mut self, msg: String) {
        eprintln!("{msg}");
        self.notice = Some((msg, Instant::now()));
    }

    /// Where something brought in goes: the marked spot in the
    /// arrangement, else the playhead, on the snap grid.
    fn insert_point(&self) -> Ticks {
        match &self.arrange.time_sel {
            Some(s) => s.start,
            None => self.snap_tick(self.playback.playhead()).max(Ticks::ZERO),
        }
    }

    /// A file dropped on the window or picked to import: MIDI becomes
    /// tracks, a WAV an audio clip (or, on a patch, a sampler's sound), and
    /// anything else is opened as a project.
    fn bring_in(&mut self, path: &Path) {
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        match ext.as_str() {
            "mid" | "midi" => self.import_midi(path),
            "clap" => self.add_plugin(path),
            "wav" if matches!(self.view, MainView::Grid(_)) => self.drop_sound(path),
            "wav" => self.import_audio(path),
            _ => self.open_path(path),
        }
    }

    /// Places a WAV in the arrangement as an audio clip.
    fn import_audio(&mut self, path: &Path) {
        let file = match self.playback.pool.import(path) {
            Ok(f) => f,
            Err(e) => return self.say(format!("cannot load {}: {e}", path.display())),
        };
        self.place_audio(file, self.arrange.selected_track, self.insert_point());
    }

    /// Places `file` as an audio clip at `at`, on `near` if it can go there.
    fn place_audio(&mut self, file: sat_doc::AudioFile, near: Option<TrackId>, at: Ticks) {
        let doc = self.history.doc();
        let Some(p) = sat_ui::import::audio_clip_ops(doc, &file, near, at) else { return };
        self.edit("import audio", p.ops);
        self.arrange.selection = [p.placement].into();
        self.select_clip(p.clip);
        self.after_import(at, p.length);
        self.say(format!("imported {}", file.name));
    }

    /// Lays a MIDI file out on new tracks.
    fn import_midi(&mut self, path: &Path) {
        let song = std::fs::read(path).map_err(|e| e.to_string()).and_then(|b| midi_file::read(&b));
        let song = match song {
            Ok(s) if s.parts.is_empty() => return self.say(format!("no notes in {}", path.display())),
            Ok(s) => s,
            Err(e) => return self.say(format!("cannot read {}: {e}", path.display())),
        };
        let n = song.parts.len();
        let (near, at) = (self.arrange.selected_track, self.insert_point());
        let (clip, ops) = midi_file::import_ops(self.history.doc(), song, near, at);
        self.edit("import midi", ops);
        if let Some(c) = clip {
            self.select_clip(c);
        }
        self.say(format!("imported {n} track{} from {}", if n == 1 { "" } else { "s" }, project::name_of(path)));
    }

    /// After an audio import, the next one goes behind it on the same track.
    fn after_import(&mut self, at: Ticks, len: Ticks) {
        if let Some(t) = self.arrange.selected_track {
            let end = at + len;
            self.arrange.time_sel = Some(TimeSel { start: end, end, tracks: [t].into() });
        }
    }

    /// Asks for sound and MIDI files to import.
    fn import(&mut self) {
        let dialog = places::Dialog::new()
            .set_title("Import audio or MIDI")
            .add_filter("WAV audio, MIDI files", &["wav", "WAV", "mid", "MID", "midi", "MIDI"]);
        for path in dialog.pick_files().unwrap_or_default() {
            match path.extension() {
                Some(e) if e.eq_ignore_ascii_case("wav") => self.import_audio(&path),
                _ => self.import_midi(&path),
            }
        }
    }

    /// Writes down the notes heard in audio clip `clip` on a new track, the
    /// `n`th way in [`Listen::ALL`].
    fn audio_to_midi(&mut self, clip: ClipId, n: usize) {
        let Some(what) = Listen::ALL.get(n) else { return };
        match sat_ui::import::hear_to_track(self.history.doc(), &self.playback.pool, clip, *what) {
            Some((_, new, ops)) => {
                self.edit("audio to midi", ops);
                self.select_clip(new);
            }
            None => self.say(format!("no {} heard in this region", what.label().0)),
        }
    }

    /// Asks where to write a MIDI file: `clip`'s notes, or the whole song's.
    fn export_midi(&mut self, clip: Option<ClipId>) {
        let doc = self.history.doc();
        let name = match clip.and_then(|c| doc.clips.get(&c)) {
            Some(c) => export::safe_name(&c.name),
            None => export::safe_name(&self.project.name),
        };
        let bytes = match clip {
            Some(c) => midi_file::write_clip(doc, c),
            None => midi_file::write_song(doc, &self.project.name),
        };
        let bytes = match bytes {
            Ok(b) => b,
            Err(e) => return self.say(format!("nothing to export: {e}")),
        };
        let mut dialog = places::Dialog::new()
            .set_title("Export as MIDI")
            .add_filter("MIDI file", &["mid"])
            .set_file_name(format!("{name}.mid"));
        if let Some(dir) = self.project.path.as_ref().and_then(|p| p.parent()) {
            dialog = dialog.set_directory(dir);
        }
        let Some(path) = dialog.save_file() else { return };
        match std::fs::write(&path, bytes) {
            Ok(()) => self.say(format!("exported {}", path.display())),
            Err(e) => self.say(format!("export failed: {e}")),
        }
    }

    /// Asks for a folder and writes the song's stems to a new one in it.
    fn export_stems(&mut self, stems: sat_compile::Stems) {
        let mut dialog = places::Dialog::new().set_title("Choose where the stems' folder goes");
        if let Some(dir) = self.project.path.as_ref().and_then(|p| p.parent()) {
            dialog = dialog.set_directory(dir);
        }
        let Some(dir) = dialog.pick_folder() else { return };
        let name = format!("{} stems", export::safe_name(&self.project.name));
        // never over the stems of an earlier export
        let names = std::iter::once(name.clone()).chain((2..).map(|n| format!("{name} {n}")));
        let Some(dir) = names.map(|n| dir.join(n)).find(|p| !p.exists()) else { return };
        let (doc, sounds, stretches, rate) = self.render_copy();
        self.jobs.add("exporting stems".into(), jobs::For::Export, move |p| {
            let plugins = plugins::Hosts::for_render(&doc, rate);
            export::export_stems(&doc, &sounds, &plugins, &stretches, rate, export::Span::Song, stems, &dir, p)
                .map(|(n, _)| jobs::Done::Said(format!("exported {n} stems to {}", dir.display())))
                .map_err(|e| format!("export failed: {e}"))
        });
    }

    /// All that a render on another thread needs, as it is now: the
    /// project (with the plugins' states), its sounds, what is already
    /// stretched and the rate.
    fn render_copy(&mut self) -> (Document, sat_disk::Sounds, sat_compile::Stretches, f64) {
        self.settle_plugins();
        let p = &mut self.playback;
        let rate = p.compiled.schedule.sample_rate();
        (self.history.doc().clone(), p.pool.sounds().clone(), p.stretches.copy(), rate)
    }

    /// Takes in what jobs came to. Returns whether anything changed.
    fn take_jobs(&mut self) -> bool {
        // a drag stays one undo step of its own
        if self.history.in_gesture() {
            return false;
        }
        let Some((what, result)) = self.jobs.take() else { return false };
        match (what, result) {
            (_, Err(e)) => self.say(e),
            (_, Ok(jobs::Done::Said(s))) => self.say(s),
            (jobs::For::Freeze(t, was), Ok(jobs::Done::Sound(sound))) => {
                let doc = self.history.doc();
                let Some(tr) = doc.tracks.get(&t).filter(|tr| tr.frozen.is_none()) else { return true };
                if jobs::Heard::of(doc, t) != *was {
                    self.say(format!("{} changed while it was being frozen: freeze it again", tr.name));
                    return true;
                }
                let file = self.playback.pool.add_frozen(&format!("{} freeze", tr.name), sound);
                let audio = file.id;
                self.edit(
                    "freeze",
                    vec![Op::AddAudio { file }, Op::SetFrozen { id: t, frozen: Some(sat_doc::Frozen { audio }) }],
                );
            }
            (jobs::For::Consolidate(j), Ok(jobs::Done::Sound(sound))) => {
                let file = self.playback.pool.add_ready(j.name(), sound);
                match j.done(self.history.doc(), file) {
                    Some((_, id, ops)) => {
                        self.edit("consolidate", ops);
                        self.select_placed([id].into());
                    }
                    None => self.say(format!("{} changed while it was consolidated: do it again", j.name())),
                }
            }
            (jobs::For::Export, Ok(jobs::Done::Sound(_))) => {}
        }
        true
    }

    /// Imports a WAV and sets it on sampler `module`, or on a new sampler on `grid`.
    fn load_sound(&mut self, module: Option<ModuleId>, grid: sat_doc::ZoneId, path: &Path) {
        let file = match self.playback.pool.import(path) {
            Ok(f) => f,
            Err(e) => return self.say(format!("cannot load {}: {e}", path.display())),
        };
        self.load_file(module, grid, file);
    }

    /// [`App::load_sound`] for a sound already in the pool.
    fn load_file(&mut self, module: Option<ModuleId>, grid: sat_doc::ZoneId, file: sat_doc::AudioFile) {
        let doc = self.history.doc();
        let mut ops = Vec::new();
        if !doc.audio.contains_key(&file.id) {
            ops.push(Op::AddAudio { file: file.clone() });
        }
        let module = match module {
            Some(m) => m,
            None => {
                let pos = patch::free_pos(doc, grid);
                let (id, op) = sat_modules::add_module(doc, grid, sat_modules::instrument::SAMPLER, pos);
                ops.push(op);
                sat_modules::instrument::plug_in(doc, &mut ops);
                id
            }
        };
        ops.push(Op::SetModuleAudio { module, audio: Some(file.id) });
        // the slices were the last sound's: the new one plays whole
        if doc.modules.get(&module).is_some_and(|m| !m.slices.is_empty()) {
            ops.push(Op::SetModuleSlices { module, slices: Default::default() });
        }
        // a wavetable oscillator reads its own sound from now on
        if doc.modules.get(&module).is_some_and(|m| m.kind == sat_modules::instrument::WAVETABLE) {
            ops.push(Op::SetValue {
                target: ParamTarget::Module { module, param: sat_modules::instrument::TABLE.into() },
                value: sat_modules::instrument::OWN_TABLE as f32,
            });
        }
        eprintln!("loaded {} ({} frames at {} Hz)", file.name, file.frames, file.rate);
        self.edit("load sound", ops);
        self.grid.selected = Some(module);
    }

    /// Slices audio clip `clip` at its transients onto a new track, and
    /// selects the new track's clip.
    fn slice_clip(&mut self, clip: ClipId) {
        let doc = self.history.doc();
        let Some(a) = doc.clips.get(&clip).and_then(|c| c.audio.as_ref()) else { return };
        let Some(take) = a.take_at(Ticks::ZERO).and_then(|k| a.takes.get(k as usize)) else { return };
        let pool = &self.playback.pool;
        let (Some(onsets), Some(snd), Ok(tempo)) = (pool.onsets(take.audio), pool.get(take.audio), doc.tempo_map())
        else {
            return;
        };
        let rate = snd.rate as f64;
        let Some((track, ops)) = sat_ui::slice::slice_to_track(doc, &tempo, clip, onsets, rate) else { return };
        let new = ops.iter().find_map(|op| match op {
            Op::AddClip { id, track: t, .. } if *t == track => Some(*id),
            _ => None,
        });
        self.edit("slice to new track", ops);
        if let Some(id) = new {
            self.arrange.selected_clip = Some(id);
        }
    }

    /// Opens the list under (or over) the audio clip editor's button `tool`.
    fn open_audio_menu(&mut self, clip: ClipId, tool: sat_ui::audio_edit::AudioTool, at: Point) {
        use sat_ui::audio_edit::AudioTool;
        let pick = |i: usize, label: &str, hint| ctx::item(label, hint, Act::Pick(i as u16));
        if tool == AudioTool::Midi {
            let rows = Listen::ALL.iter().enumerate().map(|(i, l)| pick(i, l.label().0, l.label().1)).collect();
            return self.open_menu(rows, Target::ToMidi(clip), at);
        }
        let hints = ["drums, loops", "one voice", "chords, mixes", "like a tape"];
        let rows = sat_doc::WarpMode::ALL
            .iter()
            .zip(hints)
            .enumerate()
            .map(|(i, (m, hint))| pick(i, m.label(), hint))
            .collect();
        self.open_menu(rows, Target::WarpMode(clip), at);
    }

    fn open(&mut self) {
        let mut dialog = places::Dialog::new().set_title("Open a Signals project (.signals folder)");
        if let Some(dir) = self.project.path.as_ref().and_then(|p| p.parent()) {
            dialog = dialog.set_directory(dir);
        }
        if let Some(path) = dialog.pick_folder() {
            self.open_path(&path);
        }
    }

    fn open_path(&mut self, path: &Path) {
        self.keep_unsaved();
        match self.project.open(path, 0) {
            Ok(doc) => {
                self.remember_recent(path);
                self.show_project(doc, path, format!("opened {}", path.display()));
            }
            Err(e) => self.say(format!("cannot open {}: {e}", path.display())),
        }
    }

    /// Loads `doc` with its sounds from `bundle`, and says `done`, or which
    /// sounds are not there.
    fn show_project(&mut self, doc: Document, bundle: &Path, done: String) {
        let (pool, missing) = load_sounds(bundle, &doc);
        self.playback.pool = pool;
        self.load(doc);
        self.say(missing_sounds(&missing).unwrap_or(done));
    }

    /// Opens the unsaved work in `dir`, if it is still there.
    fn open_unsaved(&mut self, dir: &Path) {
        let Some(f) = recover::found(None).into_iter().find(|f| f.dir == dir) else {
            return self.say("that work is not there any more".into());
        };
        self.keep_unsaved();
        match self.project.recover(&f) {
            Ok(doc) => {
                let done = format!("opened {} as it was {}, not saved yet", self.project.name, f.ago());
                self.show_project(doc, &f.dir, done);
            }
            Err(e) => self.say(format!("cannot open {}: {e}", f.backup.display())),
        }
    }

    /// Offers work left unsaved by the last run, once.
    fn offer_unsaved(&mut self) {
        let Some(f) = recover::found(None).into_iter().find(|f| !f.asked) else { return self.offer_take() };
        recover::told();
        let name = f.name();
        let rows = vec![
            ctx::Row::Heading(format!("not saved · {}", f.ago())),
            ctx::item(format!("open {name}"), "", Act::Recover),
            ctx::item("not now", "file menu", Act::Pick(0)),
        ];
        let (w, h) = self.window_size();
        let at = Point::new(w / 2.0 - 120.0, h / 3.0);
        self.context = Some((ContextMenu::new(rows, at, Rect::new(0.0, 0.0, w, h)), Target::Unsaved(f.dir)));
    }

    /// Offers a recording that was cut off.
    fn offer_take(&mut self) {
        let Some(cut) = takes::cut_off() else { return };
        let rows = vec![
            ctx::Row::Heading(format!("recording cut off · {}", recover::ago(cut.age))),
            ctx::item("put it in the song", "", Act::Recover),
            ctx::item("leave it", "", Act::Pick(0)),
        ];
        let (w, h) = self.window_size();
        let at = Point::new(w / 2.0 - 120.0, h / 3.0);
        self.context = Some((ContextMenu::new(rows, at, Rect::new(0.0, 0.0, w, h)), Target::Take(cut)));
    }

    /// Puts a recording that was cut off where it was made.
    fn take_back(&mut self, cut: &takes::Cut) {
        match cut.sound() {
            Ok(s) => {
                let file = self.playback.pool.add("recording", s);
                self.place_audio(file, self.arrange.selected_track, cut.at);
                let v = self.history.version();
                self.project.autosave_take(self.history.doc(), self.playback.pool.sounds(), v, cut.path.clone());
            }
            Err(e) => {
                let at = cut.set_aside();
                self.say(format!("cannot read the recording in {}: {e}", at.display()));
            }
        }
    }

    /// Puts a project at the top of File → open recent.
    fn remember_recent(&mut self, path: &Path) {
        let p = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        recent::push(&mut self.recent, &p);
        recent::save(&self.recent);
    }

    /// Opens the File menu under the top bar's file button.
    fn open_file_menu(&mut self, button: vello::kurbo::Rect) {
        let k = |pc: &'static str, mac: &'static str| if cfg!(target_os = "macos") { mac } else { pc };
        let mut rows = vec![
            ctx::item("new project", k("ctrl n", "cmd n"), Act::NewProject),
            ctx::item("open…", k("ctrl o", "cmd o"), Act::OpenProject),
            ctx::Row::Heading("open recent".into()),
        ];
        let list: Vec<PathBuf> = self.recent.iter().filter(|p| p.exists()).cloned().collect();
        if list.is_empty() {
            rows.push(ctx::off("no recent projects", ""));
        }
        for (i, p) in list.iter().enumerate() {
            rows.push(ctx::item(project::name_of(p), "", Act::Pick(i as u16)));
        }
        if let Some(f) = recover::found(self.project.kept().as_deref()).first() {
            rows.push(ctx::item(format!("not saved: {}, {}", f.name(), f.ago()), "", Act::Recover));
        }
        rows.extend([
            ctx::Row::Line,
            ctx::item("save", k("ctrl s", "cmd s"), Act::SaveProject),
            ctx::item("save as…", k("ctrl shift s", "cmd shift s"), Act::SaveAs),
            ctx::Row::Line,
            ctx::item("import audio or midi…", "", Act::Import),
            ctx::Row::Line,
            ctx::item("export song as wav…", "", Act::ExportSong),
            ctx::item("export loop as wav…", "", Act::ExportLoop),
            ctx::item("export stems…", "groups as one", Act::ExportStems),
            ctx::item("export every track…", "", Act::ExportTracks),
            ctx::item("export midi…", "", Act::ExportMidi),
        ]);
        let (w, h) = self.window_size();
        let at = Point::new(button.x0, button.y1 + 4.0);
        self.context = Some((ContextMenu::new(rows, at, vello::kurbo::Rect::new(0.0, 0.0, w, h)), Target::File(list)));
    }

    fn new_project(&mut self) {
        self.keep_unsaved();
        let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
        self.project = Project::new(None, "untitled".into(), 0);
        self.playback.pool = sat_disk::Pool::new();
        self.load(Document::new(seed as u64));
    }

    fn save(&mut self, choose: bool) {
        self.settle_plugins();
        let v = self.history.version();
        let res = if self.project.path.is_some() && !choose {
            self.project.save(self.history.doc(), self.playback.pool.sounds(), v)
        } else {
            let mut dialog = places::Dialog::new().set_title("Save Signals project").set_file_name(format!(
                "{}.{}",
                self.project.name,
                project::EXT
            ));
            if let Some(dir) = self.project.path.as_ref().and_then(|p| p.parent()) {
                dialog = dialog.set_directory(dir);
            }
            let Some(path) = dialog.save_file() else { return };
            self.project.save_as(&path, self.history.doc(), self.playback.pool.sounds(), v)
        };
        match res {
            Ok(p) => {
                self.remember_recent(&p);
                self.say(format!("saved {}", p.display()));
            }
            Err(e) => self.say(format!("NOT saved: {e}")),
        }
        self.update_title();
    }

    /// Freezes `t` (renders its sources through its fx into the pool, and
    /// plays that instead), or unfreezes it. The patch is kept either way.
    fn toggle_freeze(&mut self, t: TrackId) {
        let doc = self.history.doc();
        let Some(tr) = doc.tracks.get(&t).filter(|tr| tr.kind == TrackKind::Track) else { return };
        if tr.frozen.is_some() {
            return self.edit("unfreeze", vec![Op::SetFrozen { id: t, frozen: None }]);
        }
        if self.jobs.cancel_freeze(Some(t)) {
            return;
        }
        let name = tr.name.clone();
        let was = Box::new(jobs::Heard::of(doc, t));
        let (doc, sounds, stretches, rate) = self.render_copy();
        self.jobs.add(format!("freezing {name}"), jobs::For::Freeze(t, was), move |p| {
            let plugins = plugins::Hosts::for_render(&doc, rate);
            let (l, r) = sat_compile::render_track_with(&doc, &sounds, &plugins, &stretches, rate, t, p)
                .map_err(|e| format!("cannot freeze {name}: {e}"))?;
            Ok(jobs::Done::Sound(sat_disk::Ready::new(sat_disk::Sample { rate: rate as f32, l, r })))
        });
    }

    fn export(&mut self, span: export::Span) {
        let what = if span == export::Span::Loop { "loop" } else { "song" };
        let mut dialog = places::Dialog::new()
            .set_title(format!("Export the {what} as WAV"))
            .add_filter("WAV audio", &["wav", "WAV"])
            .set_file_name(format!(
                "{}{}.wav",
                self.project.name,
                if span == export::Span::Loop { " loop" } else { "" }
            ));
        if let Some(dir) = self.project.path.as_ref().and_then(|p| p.parent()) {
            dialog = dialog.set_directory(dir);
        }
        let Some(path) = dialog.save_file() else { return };
        let (doc, sounds, stretches, rate) = self.render_copy();
        self.jobs.add(format!("exporting the {what}"), jobs::For::Export, move |p| {
            let plugins = plugins::Hosts::for_render(&doc, rate);
            export::export(&doc, &sounds, &plugins, &stretches, rate, span, &path, p)
                .map(|secs| jobs::Done::Said(format!("exported {} ({secs:.1} s)", path.display())))
                .map_err(|e| format!("export failed: {e}"))
        });
    }

    /// Live positions of the modulated knobs on the patch zone showing, and
    /// what the scopes on screen hear.
    fn live_mods(&self) -> patch::LiveMods {
        let doc = self.history.doc();
        let mut out = patch::LiveMods::new();
        out.rate = self.playback.compiled.schedule.sample_rate();
        let track = match self.view {
            MainView::Grid(g) => doc.zones.get(&g).map(|z| z.track),
            MainView::Arrange => None,
        };
        let panel = self.arrange.selected_track.filter(|_| self.panel == PanelView::Quick);
        let zones = [track, panel].into_iter().flatten().filter_map(|t| doc.tracks.get(&t)).flat_map(|t| &t.fx_zones);
        for m in zones.flat_map(|z| doc.modules_on(*z)) {
            if let Some(w) = self.playback.compiled.watch(m.id) {
                out.watches.insert(m.id, w.clone());
            }
        }
        out.probes = Some(self.playback.probes.clone());
        out.frozen = self.frozen.clone();
        out.memory = self.pictures.clone();
        if self.playback.playing {
            let at = self.playback.playhead();
            out.playing =
                [track, panel].into_iter().flatten().filter_map(|t| Some((t, self.sounding(t, at)?))).collect();
        }
        if track.is_none() {
            return out;
        }
        let on_track = |r: &&ModRoute| doc.zones.get(&r.zone).map(|z| z.track) == track;
        for r in doc.mod_routes.values().filter(on_track) {
            if let std::collections::hash_map::Entry::Vacant(e) = out.knobs.entry((r.module, r.param.clone())) {
                let v = self.playback.compiled.live_mod(r.module, &r.param);
                if !v.is_empty() {
                    e.insert(v);
                }
            }
        }
        out
    }

    /// The clip `track` plays at `at`, and how far in it is.
    fn sounding(&self, track: TrackId, at: Ticks) -> Option<(ClipId, Ticks, u64)> {
        use sat_modules::dice;
        let doc = self.history.doc();
        if self.session.following.contains(&track) {
            let clip = doc.clips.get(self.session.playing.get(&track)?)?;
            let first = self.session.pass.get(&track).copied().unwrap_or(0);
            let rel = at - *self.session.started.get(&track)?;
            let (into, pass) = dice::place(clip, dice::passes(doc, clip.id), first, rel);
            Some((clip.id, into, pass))
        } else {
            let mine =
                |pl: &sat_doc::Placement| doc.clips.get(&pl.clip).is_some_and(|c| c.track == track && !c.is_auto());
            let on = |pl: &&sat_doc::Placement| at >= pl.start && at < pl.start + pl.length && mine(pl);
            let pl = doc.placements.values().find(on)?;
            let (into, len) = (at - pl.start + pl.offset, doc.clips.get(&pl.clip)?.length.0.max(1));
            let pass = dice::first_pass(doc, pl) + into.0.div_euclid(len).max(0) as u64;
            Some((pl.clip, Ticks(into.0.rem_euclid(len)), pass))
        }
    }

    /// Starts another take of the song, for play to start with: what is
    /// random rolls its dice anew.
    fn new_take(&mut self) {
        self.take(sat_doc::Performance { play: now_nanos(), lap: 0 });
    }

    /// The song looped `laps` times: the next lap goes on rolling.
    fn new_lap(&mut self, laps: u16) {
        let now = self.history.doc().take;
        self.take(sat_doc::Performance { lap: now.lap + laps as u64, ..now });
    }

    fn take(&mut self, to: sat_doc::Performance) {
        self.history.set_take(to);
        if sat_modules::dice::rolls(self.history.doc()) {
            self.playback.recompile(self.history.doc());
        }
    }

    fn redraw(&mut self) {
        let Some(g) = &self.gfx else { return };
        let size = g.window.inner_size();
        if size.width == 0 || size.height == 0 {
            return;
        }
        let scale = g.window.scale_factor() * self.ui_scale;
        let scene = self.lay_out(size.width as f64 / scale, size.height as f64 / scale);
        self.present(&scene, scale);
    }

    /// Follows what is playing and recording, and draws a frame of `w` by
    /// `h` points, keeping where everything on it is.
    fn lay_out(&mut self, w: f64, h: f64) -> Scene {
        self.poll_recording();
        self.run_session();
        self.poll_slot();
        if self.input.is_none() && !self.input_failed && monitored(self.history.doc()) {
            self.ensure_input();
        }
        // a clip dragged out of a slot or into one, once it has moved, and where it would land
        let drag_clip = self
            .slot_drag
            .filter(|(_, from)| (self.cursor - *from).hypot() > 4.0)
            .map(|(c, _)| (c, self.cursor, self.drop_target(c).map(|(r, ok, _)| (r, ok))))
            .or_else(|| self.over_launcher().map(|(c, _, cell)| (c, self.cursor, cell.map(|r| (r, true)))));
        self.browse_view();
        let drag_item = self.browser_ghost();
        let settings = self.settings.map(|s| self.settings_view(s));
        let live_mods = self.live_mods();
        let dt = self.last_frame.elapsed().as_secs_f32().min(0.25);
        self.playback.update_levels(self.history.doc(), &mut self.levels, dt);
        // the bottom panel takes the height of the editor it shows, at once
        if self.dock_drag.is_none() {
            let doc = self.history.doc();
            self.dock.fit(shell::panel_kind(doc, self.panel, self.arrange.selected_clip, self.arrange.panel_source));
        }
        if std::mem::take(&mut self.grid_fit)
            && let MainView::Grid(z) = self.view
            && let Some(z) = self.history.doc().zones.get(&z)
        {
            let canvas = ShellLayout::new(w, h, &self.dock).arrange;
            let (zoom, scroll) = patch::fit(self.history.doc(), z.track, canvas.size());
            // f goes to full size, at the zone it was opened for
            self.grid_back = (zoom < 1.0).then_some((1.0, self.grid.scroll));
            self.grid.zoom = zoom;
            self.grid.scroll = scroll;
        }
        let plugin_views = self.playback.hosts.views();
        let selected = self.arrange.selected_clip.and_then(|c| self.history.doc().clips.get(&c)).map(|c| c.track);
        let heard = selected
            .filter(|_| self.playback.playing)
            .and_then(|t| self.sounding(t, self.playback.playhead()))
            .filter(|h| Some(h.0) == self.arrange.selected_clip);
        self.steps.pass = heard.map_or(0, |h| h.2);
        // modules of the patch on screen are pale while they are off
        let at = selected.and_then(|t| self.sounding(t, self.playback.playhead()));
        self.grid.moment = match at {
            Some((c, t, _)) if self.playback.playing || Some(c) == self.arrange.selected_clip => Moment::At(c, t),
            None if self.playback.playing => Moment::Rest,
            _ => Moment::Region,
        };
        let frame = Frame {
            context: self.context.as_ref().map(|(m, _)| m),
            doc: self.history.doc(),
            name: &self.project.name,
            arrange: &self.arrange,
            transport: TransportView {
                playhead: self.playback.playhead(),
                playing: self.playback.playing,
                recording: self.rec.is_some(),
                metronome: self.playback.click.0,
                overdub: self.overdub,
                count_in: self.playback.counting_in(),
                heard,
            },
            dock: self.dock,
            pop: self.pop,
            pointer: self.cursor,
            job: self.jobs.now().map(|(what, done, _)| (what, done)),
            status: self.notice.as_ref().map_or(&self.playback.status, |n| &n.0),
            midi: self.playback.midi.listening().then(|| self.playback.midi.lit()),
            midi_map: self
                .midi_map
                .as_ref()
                .map(|t| t.as_ref().map(|t| sat_ui::automation::full_name(self.history.doc(), t))),
            ui_scale: self.ui_scale,
            panel: self.panel,
            quick: &self.quick,
            mixer_scroll: self.mixer_scroll,
            levels: &self.levels,
            live_mods: &live_mods,
            edited: self.project.edited(self.history.version()),
            roll: &self.roll,
            steps: &self.steps,
            chords: &self.chords,
            view: self.view,
            grid: &self.grid,
            learn: self.learn,
            sounds: &self.playback.pool,
            plugins: &plugin_views,
            session: &self.session,
            palette: self.palette.as_ref(),
            browser: &self.browser,
            settings: settings.as_ref(),
            file_menu: matches!(self.context, Some((_, Target::File(_)))),
            drag_clip,
            drag_item,
            auto_point: match &self.audio_drag {
                Some(AudioDrag::AutoPoint { index, .. }) => Some(*index),
                _ => None,
            },
            stretching: self.playback.stretches.waiting() > 0,
        };
        let mut scene = Scene::new();
        let drawn = shell::draw(&mut scene, &mut self.fonts, &self.theme, &frame, w, h);
        self.shell = Some(drawn.shell);
        self.layout = Some(drawn.arrange);
        if let Some(m) = &drawn.mixer {
            self.mixer_scroll = self.mixer_scroll.min(m.max_scroll);
        }
        self.mixer = drawn.mixer;
        if let Some(q) = &drawn.quick {
            self.quick.scroll = self.quick.scroll.min(q.max_scroll);
        }
        self.quick_layout = drawn.quick;
        if self.roll.lo.is_none()
            && let Some(g) = &drawn.roll
        {
            // hold the rows still once shown, so edits do not re-fit them
            self.roll.lo = Some(g.layout.lo);
        }
        self.roll_geom = drawn.roll;
        self.audio_layout = drawn.audio;
        self.auto_layout = drawn.auto;
        self.step_geom = drawn.steps;
        self.chord_geom = drawn.chords;
        if matches!(self.view, MainView::Grid(_)) && drawn.grid.is_none() && drawn.shell.main_shown() {
            // the track went away (undo): back to the arrangement
            let (view, other) = (&mut self.view, &mut self.other_panel);
            pop::switch_view(view, MainView::Arrange, &mut self.panel, &mut self.dock, other);
        }
        self.grid_layout = drawn.grid;
        // what the card was about may be gone (undo)
        if drawn.pop.is_none() {
            self.pop = None;
            // nothing shows the name being typed
            if matches!(self.arrange.renaming, Some((Rename::Setting(..), _))) {
                self.arrange.renaming = None;
            }
        }
        self.pop_layout = drawn.pop;
        self.palette_layout = drawn.palette;
        if let Some(b) = &drawn.browser {
            self.browser.scroll = b.scroll;
            self.browser.reveal = false;
        }
        self.browser_layout = drawn.browser;
        self.settings_layout = drawn.settings;
        // the engine keeps pictures of what is on screen, and of nothing else
        let looked = signals::looked_at(self.history.doc(), self.grid_layout.as_ref(), self.quick_layout.as_ref());
        // a frozen scope lets go once it is out of sight
        self.frozen.retain(|k| looked.contains(k));
        self.playback.probes.show(&looked, &self.frozen);
        scene
    }

    /// Puts a drawn frame on the window.
    fn present(&mut self, scene: &Scene, scale: f64) {
        let Some(g) = &mut self.gfx else { return };
        let size = g.window.inner_size();
        self.scene.reset();
        self.scene.append(scene, Some(vello::kurbo::Affine::scale(scale)));
        let dev = &self.ctx.devices[g.surface.dev_id];
        if g.surface.config.width != size.width || g.surface.config.height != size.height {
            self.ctx.resize_surface(&mut g.surface, size.width, size.height);
        }
        let params = RenderParams {
            base_color: color(self.theme.c.bg_base),
            width: size.width,
            height: size.height,
            antialiasing_method: AaConfig::Area,
        };
        if let Err(e) =
            g.renderer.render_to_texture(&dev.device, &dev.queue, &self.scene, &g.surface.target_view, &params)
        {
            eprintln!("render: {e}");
            return;
        }
        let st = match g.surface.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(st) | wgpu::CurrentSurfaceTexture::Suboptimal(st) => st,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                // reconfigure on the next frame
                self.ctx.resize_surface(&mut g.surface, size.width, size.height);
                g.window.request_redraw();
                return;
            }
            _ => return,
        };
        let mut enc = dev.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("blit") });
        let view = st.texture.create_view(&Default::default());
        g.surface.blitter.copy(&dev.device, &mut enc, &g.surface.target_view, &view);
        dev.queue.submit([enc.finish()]);
        g.window.pre_present_notify();
        dev.queue.present(st);
        self.last_frame = Instant::now();
    }

    /// Play or pause; pausing ends a recording.
    /// Space: plays, or stops and (unless `pause`, or the other way round
    /// when the setting says stay) returns to where play started.
    fn toggle_play(&mut self, pause: bool) {
        if self.playback.playing {
            self.stop_recording();
            self.playback.stop_at(self.stop_returns != pause);
        } else {
            self.new_take();
            self.playback.toggle();
        }
    }

    /// Starts recording onto the armed tracks (arming the selected track if
    /// none is), starting the transport if it is stopped, after a count-in
    /// if one is set. Tracks with an instrument record the notes played on
    /// controllers; the others record audio.
    fn start_recording(&mut self) {
        self.run_session();
        let doc = self.history.doc();
        let mut tracks: Vec<TrackId> = doc
            .tracks_in_order()
            .into_iter()
            .filter(|t| doc.tracks[t].armed && doc.tracks[t].kind == TrackKind::Track)
            .collect();
        if tracks.is_empty() {
            match self.arrange.selected_track.filter(|t| doc.tracks.get(t).is_some_and(|x| x.kind == TrackKind::Track))
            {
                Some(t) => {
                    self.toggle_flag(t, TrackFlag::Arm);
                    tracks.push(t);
                }
                None => return self.say("arm a track to record on first".into()),
            }
        }
        let doc = self.history.doc();
        let (midi_tracks, tracks): (Vec<TrackId>, Vec<TrackId>) =
            tracks.into_iter().partition(|t| sat_ui::midi_record::records_notes(doc, *t));
        let audio = !tracks.is_empty();
        if audio {
            self.input_failed = false;
            if !self.ensure_input() && midi_tracks.is_empty() {
                return;
            }
            if let Some(i) = &mut self.input {
                i.clear();
            }
        }
        let tracks = if self.input.is_some() { tracks } else { Vec::new() };
        // what was sung at a moment lines up with what was heard then
        let latency = self.input.as_ref().map_or(0.0, |i| i.latency()) + self.playback.latency();
        let doc = self.history.doc();
        let tempo = &self.playback.compiled.tempo;
        let here = self.playback.playhead();
        let start = tempo.tick_to_secs(here.0 as f64);
        let lr = doc.loop_range;
        let looping = lr.enabled.then(|| (tempo.tick_to_secs(lr.start.0 as f64), tempo.tick_to_secs(lr.end.0 as f64)));
        let loop_ticks = (lr.enabled && lr.end > lr.start).then_some((lr.start, lr.end));
        let count_in = if self.playback.playing { 0 } else { self.count_in };
        // the input runs through the count-in: that much is dropped
        let skip = match (&self.input, count_in) {
            (Some(i), n) if n > 0 && audio => {
                let sig = doc.meter_map().map(|m| m.sig_at(here)).unwrap_or(sat_doc::sat_time::TimeSig::FOUR_FOUR);
                let beats = sig.num as f64 * n as f64 * sig.beat_len().0 as f64 / sat_doc::sat_time::PPQ as f64;
                (beats * 60.0 / tempo.bpm_at(here) * i.rate as f64).round() as usize
            }
            _ => 0,
        };
        // what comes in first was sung before the start: a clip begins on it
        let late = self.input.as_ref().map_or(0, |i| (latency * i.rate as f64).max(0.0).round() as usize);
        let skip = skip + late;
        // armed tracks playing a launched clip overdub into it
        let (session_clips, midi_tracks): (Vec<TrackId>, Vec<TrackId>) = midi_tracks
            .into_iter()
            .partition(|t| self.session.following.contains(t) && self.session.playing.contains_key(t));
        let session_clips: Vec<(TrackId, ClipId, Ticks)> = session_clips
            .into_iter()
            .filter_map(|t| Some((t, *self.session.playing.get(&t)?, *self.session.started.get(&t)?)))
            .collect();
        self.session.overdub = session_clips.iter().map(|(t, _, _)| *t).collect();
        self.rec = Some(Recording::new(here, loop_ticks, tracks, start, looping, skip, midi_tracks, session_clips));
        if let (Some(i), Some(rec)) = (&self.input, &mut self.rec)
            && !rec.tracks.is_empty()
        {
            rec.keeper = Some(takes::Keeper::start(i.rate, here, skip));
        }
        self.playback.send(Command::SetRecording(true));
        if !self.playback.playing {
            self.new_take();
            if count_in > 0 {
                let doc = self.history.doc().clone();
                self.playback.count_in(&doc, count_in);
            } else {
                self.playback.toggle();
            }
        }
    }

    /// Opens the input if it is not open, and lets the engine monitor it.
    /// False (after saying why) if there is none.
    fn ensure_input(&mut self) -> bool {
        if self.input.is_some() {
            return true;
        }
        if self.input_failed {
            return false;
        }
        match input::Input::open() {
            Ok(mut i) => {
                eprintln!("signals: input {} @ {} Hz", i.name, i.rate);
                if let (Some(o), Some(m)) = (&mut self.playback.output, i.take_monitor()) {
                    o.monitor(m);
                }
                self.input = Some(i);
                true
            }
            Err(e) => {
                self.say(format!("no audio input: {e}"));
                self.input_failed = true;
                false
            }
        }
    }

    /// Moves newly captured input and played notes into the recording.
    fn poll_recording(&mut self) {
        let Some(rec) = &mut self.rec else { return };
        if let Some(i) = &mut self.input {
            i.drain(&mut rec.l, &mut rec.r);
            if let Some(k) = &mut rec.keeper {
                k.keep(&rec.l, &rec.r);
            }
        }
        let pb = &mut self.playback;
        let sr = pb.compiled.schedule.sample_rate();
        // a note is heard one buffer after it is played, plus the output's own delay
        let comp = pb.output.as_ref().map_or(0.0, |o| o.buffer as f64) + pb.latency() * sr;
        let tempo = &pb.compiled.tempo;
        let here = match &pb.handle {
            Some(h) => Ticks(tempo.sample_to_tick(h.telemetry().playhead() as f64, sr).round() as i64),
            None => rec.last_tick,
        };
        if here < rec.last_tick && pb.counting_in().is_none() {
            rec.wrapped = true;
        }
        rec.last_tick = here;
        rec.lin_head = rec.head_unwrap.at(here);
        if let Some(h) = &mut pb.handle {
            while let Some(heard) = h.heard() {
                let raw = Ticks(tempo.sample_to_tick(heard.pos as f64, sr).round() as i64);
                let mut at = Ticks(tempo.sample_to_tick(heard.pos as f64 - comp, sr).round() as i64);
                if let Some((a, b)) = rec.loop_ticks
                    && at < a
                    && raw >= a
                    && rec.wrapped
                {
                    at += b - a;
                }
                let lin = rec.unwrap.at(Ticks(tempo.sample_to_tick(heard.pos as f64 - comp, sr).round() as i64));
                rec.lin.push(sat_ui::midi_record::Played { at: lin, msg: heard.msg });
                rec.played.push(sat_ui::midi_record::Played { at: at.max(Ticks::ZERO), msg: heard.msg });
            }
        }
    }

    /// Ends a recording, turning it into takes.
    fn stop_recording(&mut self) {
        self.poll_recording();
        let Some(mut rec) = self.rec.take() else { return };
        self.playback.send(Command::SetRecording(false));
        self.session.overdub.clear();
        if let Some(slot) = rec.slot.take() {
            return self.finish_slot(&rec, slot);
        }
        let mut ops = Vec::new();
        // notes over launched clips go into them
        for (_, clip, started) in &rec.session_clips {
            let doc = self.history.doc();
            ops.extend(sat_ui::midi_record::overdub_clip_ops(
                doc,
                *clip,
                *started,
                &rec.lin,
                rec.lin_head,
                self.rec_quantize,
            ));
        }
        // notes onto the tracks that play them
        let mut made = None;
        if !rec.midi_tracks.is_empty() {
            let looped = rec.wrapped.then_some(rec.loop_ticks).flatten();
            let take = sat_ui::midi_record::Take {
                played: std::mem::take(&mut rec.played),
                start: rec.start_tick,
                end: match looped {
                    Some((_, b)) => b,
                    None => rec.last_tick.max(rec.start_tick),
                },
                looping: looped,
                quantize: self.rec_quantize,
                overdub: self.overdub,
            };
            let mut batch = sat_ui::arrange_edit::Batch::new(self.history.doc());
            for t in &rec.midi_tracks {
                let (clip, track_ops) = sat_ui::midi_record::record_ops(batch.doc(), *t, &take);
                if batch.push(track_ops) {
                    made = made.or(clip);
                }
            }
            ops.extend(batch.ops);
        }
        let Some(i) = &self.input else {
            if !ops.is_empty() {
                self.edit("record", ops);
                if let Some(c) = made {
                    self.select_clip(c);
                }
            }
            return;
        };
        let skip = rec.skip.min(rec.l.len());
        rec.l.drain(..skip);
        rec.r.drain(..skip.min(rec.r.len()));
        let keeper = rec.keeper.take();
        let sample = sat_disk::Sample { rate: i.rate, l: rec.l, r: rec.r };
        for t in &rec.tracks {
            // each track records the input its recorder takes
            let doc = self.history.doc();
            let choice = sat_modules::recorder(doc, *t).and_then(|m| m.params.get("input").copied()).unwrap_or(0.0);
            let s = sat_ui::record::channels(&sample, choice);
            ops.extend(sat_ui::record::record(doc, &mut self.playback.pool, &[*t], &s, rec.start, rec.looping));
        }
        if ops.is_empty() {
            if let Some(k) = keeper {
                takes::remove(&k.end());
            }
            return;
        }
        let before = self.history.version();
        self.edit("record", ops);
        let v = self.history.version();
        if v == before {
            // it did not go in: the recording is still on disk
            if let Some(cut) = keeper.and_then(|k| takes::cut(k.end())) {
                self.say(format!("the recording is in {}", cut.set_aside().display()));
            }
            return;
        }
        if let Some(c) = made {
            self.select_clip(c);
        }
        if let Some(k) = keeper {
            self.project.autosave_take(self.history.doc(), self.playback.pool.sounds(), v, k.end());
        }
    }

    /// A press on a launcher slot that records: starts recording into it,
    /// or (on the slot recording) ends the recording at the next launch
    /// line, where the new clip starts playing.
    fn record_slot(&mut self, track: TrackId, scene: sat_doc::SceneId) {
        let here = self.run_session();
        let doc = self.history.doc();
        if let Some(rec) = &mut self.rec {
            if let Some(slot) = &mut rec.slot
                && slot.track == track
                && slot.scene == scene
            {
                if slot.end.is_none() {
                    let next = sat_ui::session::launch_tick(doc, here, self.playback.playing);
                    rec.lin_head = rec.head_unwrap.at(here);
                    let end = rec.lin_head + (next - here).max(Ticks::ZERO);
                    let bar = doc.meter_map().map_or(Ticks::quarters(4), |m| m.sig_at(here).bar_len());
                    // asked to end before it began: one bar
                    slot.end = Some(if end <= slot.start { slot.start + bar } else { end });
                }
                return;
            }
            self.stop_recording();
        }
        let doc = self.history.doc();
        let playing = self.playback.playing;
        let start_raw = sat_ui::session::launch_tick(doc, here, playing);
        let lr = doc.loop_range;
        let loop_ticks = (lr.enabled && lr.end > lr.start).then_some((lr.start, lr.end));
        // the track's clip stops where recording starts
        self.launch(vec![(ColKey::Track(track), None, None)], None);
        let mut rec = Recording::new(here, loop_ticks, Vec::new(), 0.0, None, 0, Vec::new(), Vec::new());
        let start = rec.lin_head + (start_raw - here).max(Ticks::ZERO);
        rec.slot = Some(SlotRec { track, scene, start, end: None, made: None });
        self.rec = Some(rec);
        self.session.recording = Some((track, scene, start_raw));
        self.playback.send(Command::SetRecording(true));
        if !playing {
            self.new_take();
            if self.count_in > 0 {
                let doc = self.history.doc().clone();
                self.playback.count_in(&doc, self.count_in);
            } else {
                self.playback.toggle();
            }
        }
    }

    /// Makes the recorded slot's clip just before its end, so it starts
    /// playing on the line; the notes played up to the end are written once
    /// they are all in.
    fn poll_slot(&mut self) {
        let Some(rec) = &self.rec else { return };
        let Some(slot) = &rec.slot else { return };
        let Some(end) = slot.end else { return };
        let sr = self.playback.compiled.schedule.sample_rate();
        let tempo = &self.playback.compiled.tempo;
        // a quarter second ahead, and the notes' own delay after
        let secs = |t: Ticks| tempo.tick_to_secs(t.0 as f64);
        let head = secs(rec.lin_head);
        let comp = self.playback.output.as_ref().map_or(0.0, |o| o.buffer as f64 / sr) + self.playback.latency();
        if slot.made.is_none() && head >= secs(end) - 0.25 {
            let (track, scene, start) = (slot.track, slot.scene, slot.start);
            let notes = sat_ui::midi_record::slot_notes(&rec.lin, start, end, self.rec_quantize);
            let doc = self.history.doc();
            let Some((clip, ops)) = sat_ui::midi_record::slot_clip_ops(doc, track, scene, notes, end - start) else {
                self.rec = None;
                return;
            };
            self.history.begin_gesture("record region");
            self.edit("record region", ops);
            // it plays from the end, on the line
            let here = self.run_session();
            let lin_here = self.rec.as_mut().map_or(here, |r| {
                r.lin_head = r.head_unwrap.at(here);
                r.lin_head
            });
            let k = ColKey::Track(track);
            let due = Due::new(Some(clip), here + (end - lin_here)).in_scene(Some(scene));
            if self.send_launch(&k, due) {
                self.session.queue(k, due);
            }
            if let Some(slot) = self.rec.as_mut().and_then(|r| r.slot.as_mut()) {
                slot.made = Some(clip);
            }
            self.select_clip(clip);
            return;
        }
        if slot.made.is_some() && head >= secs(end) + comp + 0.05 {
            self.stop_recording();
        }
    }

    /// Ends a launcher recording: its clip gets every note played up to its
    /// end (rounded up to whole bars when the transport stopped first).
    fn finish_slot(&mut self, rec: &Recording, slot: SlotRec) {
        self.session.recording = None;
        let doc = self.history.doc();
        let end = slot.end.unwrap_or_else(|| {
            let bar = doc.meter_map().map_or(Ticks::quarters(4), |m| m.sig_at(slot.start).bar_len()).0.max(1);
            let len = (rec.lin_head - slot.start).0.max(1);
            slot.start + Ticks(((len + bar - 1) / bar) * bar)
        });
        let notes = sat_ui::midi_record::slot_notes(&rec.lin, slot.start, end, self.rec_quantize);
        match slot.made {
            Some(clip) => {
                // the notes that came in since it was made
                if let Some(m) = sat_modules::editing_source(doc, clip) {
                    let now: Vec<sat_doc::Note> =
                        doc.pattern(m, clip).map(|p| p.notes.iter().copied().collect()).unwrap_or_default();
                    let (notes, mut ops) = notes;
                    if now != notes {
                        ops.push(Op::WritePattern { module: m, clip, notes: notes.into_iter().collect() });
                        self.edit("record region", ops);
                    }
                }
                self.history.end_gesture();
            }
            None => {
                if let Some((clip, ops)) =
                    sat_ui::midi_record::slot_clip_ops(doc, slot.track, slot.scene, notes, end - slot.start)
                {
                    self.edit("record region", ops);
                    self.select_clip(clip);
                }
            }
        }
    }

    fn toggle_flag(&mut self, t: TrackId, flag: TrackFlag) {
        let tr = &self.history.doc().tracks[&t];
        let on = match flag {
            TrackFlag::Mute => !tr.mixer.mute,
            TrackFlag::Solo => !tr.mixer.solo,
            TrackFlag::Arm => !tr.armed,
        };
        let label = match flag {
            TrackFlag::Mute => "mute",
            TrackFlag::Solo => "solo",
            TrackFlag::Arm => "arm",
        };
        self.edit(label, vec![Op::SetTrackFlag { id: t, flag, on }]);
    }

    /// Turns MIDI map mode on or off.
    fn toggle_midi_map(&mut self) {
        self.midi_map = if self.midi_map.is_some() { None } else { Some(None) };
        self.learn = false;
    }

    /// Acts on controller moves: in map mode the first one maps the picked
    /// control; otherwise mapped knobs set their values, gathered into one
    /// undo step until the controller rests.
    fn on_ccs(&mut self, ccs: Vec<midi::Cc>) {
        for cc in ccs {
            let key = sat_doc::MidiCc { channel: cc.channel, cc: cc.cc };
            if let Some(map) = &self.midi_map {
                if let Some(t) = map.clone() {
                    self.end_cc_gesture();
                    self.edit("midi map", vec![Op::MapMidi { cc: key, target: Some(t) }]);
                    self.midi_map = Some(None);
                }
                continue;
            }
            let Some((target, value)) = knob_value(self.history.doc(), key, cc.value) else { continue };
            // the mouse wins while it holds the same control
            if self.drag.as_ref().is_some_and(|d| d.target == target) {
                continue;
            }
            if self.cc_gesture.is_none() && !self.history.in_gesture() {
                self.history.begin_gesture("controller");
                self.cc_gesture = Some(Instant::now());
            }
            if let Some(t) = &mut self.cc_gesture {
                *t = Instant::now();
            }
            self.edit("controller", vec![Op::SetValue { target, value }]);
        }
    }

    /// Closes the undo step controller moves were gathered into.
    fn end_cc_gesture(&mut self) {
        if self.cc_gesture.take().is_some() {
            self.history.end_gesture();
            self.update_title();
        }
    }

    /// Starts dragging `target`; double-click resets it instead.
    fn begin_drag(&mut self, target: ParamTarget, axis: Axis, double: bool) {
        let doc = self.history.doc();
        if self.midi_map.is_some() {
            // map mode picks the control instead of moving it (a
            // macro-driven parameter is mapped through its macro)
            let target = match &target {
                ParamTarget::Module { module, param } => match sat_modules::macros::bound(doc, *module, param) {
                    Some((index, _)) => ParamTarget::Macro { zone: doc.modules[module].zone, index },
                    None => target,
                },
                _ => target,
            };
            if mappable(doc, &target) {
                self.midi_map = Some(Some(target));
            }
            return;
        }
        if let ParamTarget::Module { module, param } = &target {
            // learn mode maps the parameter to a free macro instead
            if self.learn
                && let Some((_, ops)) = sat_modules::macros::learn(doc, *module, param)
            {
                self.edit("map to macro", ops);
                return;
            }
            // a macro-driven parameter is played through its macro
            if let Some((index, _)) = sat_modules::macros::bound(doc, *module, param) {
                let grid = doc.modules[module].zone;
                return self.begin_drag(ParamTarget::Macro { zone: grid, index }, axis, double);
            }
        }
        // a send knob with no send yet creates one, silent, then drags it
        let mut ops = Vec::new();
        if let ParamTarget::SendLevel { track, target: ret } = target
            && !doc.tracks[&track].sends.iter().any(|s| s.target == ret)
        {
            if double {
                return;
            }
            ops.push(Op::AddSend { track, target: ret, level_db: SILENT_DB, pre_fader: false });
        }
        if double {
            self.edit(
                "reset",
                vec![Op::SetValue { target: target.clone(), value: default_value(self.history.doc(), &target) }],
            );
            return;
        }
        self.history.begin_gesture(match target {
            ParamTarget::Gain(_) => "fader",
            ParamTarget::Pan(_) => "pan",
            ParamTarget::Module { .. } => "knob",
            ParamTarget::Macro { .. } => "macro",
            _ => "send",
        });
        if !ops.is_empty() {
            self.edit("send", ops);
        }
        let start = position_of(self.history.doc(), &target);
        self.drag = Some(Drag { target, axis, from: self.cursor, start });
    }

    fn drag_to(&mut self) {
        let Some(d) = self.drag.clone() else { return };
        let fine = if self.mods.shift_key() { 0.25 } else { 1.0 };
        let delta = match d.axis {
            Axis::Vertical { travel } => (d.from.y - self.cursor.y) / travel,
            Axis::Horizontal { travel } => (self.cursor.x - d.from.x) / travel,
        };
        let pos = (d.start + delta * fine).clamp(0.0, 1.0);
        let doc = self.history.doc();
        let value = value_at(doc, &d.target, pos);
        if (value - value_at(doc, &d.target, position_of(doc, &d.target))).abs() > f32::EPSILON {
            self.edit("drag", vec![Op::SetValue { target: d.target, value }]);
        }
    }

    fn end_drag(&mut self) {
        self.end_quick_drag();
        if self.drag.take().is_some() | self.tempo_drag.take().is_some() | self.groove_drag.take().is_some() {
            self.history.end_gesture();
        }
        if let Some(d) = self.step_drag.take() {
            self.end_step_drag(d);
        }
        if let Some(d) = self.ring_drag.take() {
            self.end_ring_drag(d);
        }
        if self.roll_drag.take().is_some() {
            self.roll.rubber = None;
            self.history.end_gesture();
        }
        if let Some(d) = self.grid_drag.take() {
            self.end_grid_drag(d);
        }
        if self.audio_drag.take().is_some() || self.chance_drag.take().is_some() {
            self.history.end_gesture();
        }
        let scene = self.over_launcher().map(|(_, s, _)| s);
        if let Some(d) = self.clip_drag.take() {
            self.end_clip_drag(d, scene);
            self.history.end_gesture();
        }
        self.end_block_drag();
        if let Some(d) = self.sel_drag.take()
            && (self.cursor - d.press).hypot() < 3.0
            && !d.add
        {
            // a click on empty timeline: the insert point (and the playhead, when stopped)
            if let Some(ts) = &mut self.arrange.time_sel {
                ts.end = ts.start;
            }
            if !self.playback.playing {
                self.playback.locate(d.anchor);
            }
        }
        if let Some(d) = self.section_drag.take() {
            self.end_section_drag(d);
        }
        if let Some((scene, from)) = self.scene_drag.take() {
            self.end_scene_drag(scene, from);
        }
        if let Some(ViewDrag::Ruler { tick, moved: false, .. }) = self.view_drag {
            let snapped = Ticks(((tick as i64) / 960) * 960).max(Ticks::ZERO);
            self.playback.locate(snapped);
        }
        self.view_drag = None;
        if let Some(d) = self.loop_drag.take() {
            if d.part == LoopPart::Body && (self.cursor - d.press).hypot() < 3.0 {
                let mut range = d.from;
                range.enabled = !range.enabled;
                self.edit("loop", vec![Op::SetLoop { range }]);
            }
            self.history.end_gesture();
        }
        match self.auto_drag.take() {
            Some(AutoDrag::Box { .. }) => self.arrange.auto_box = None,
            Some(_) => {
                self.arrange.active_point = None;
                self.history.end_gesture();
            }
            None => {}
        }
    }

    /// Selects `clip`, wherever it was clicked (arrangement, launcher,
    /// a patch's clip list). Like Live, one selection drives every view:
    /// its track becomes the selected track (mixer strip, inspector, grids),
    /// the launcher highlights it, the note editor edits it, and a
    /// patch on screen moves to its track.
    fn select_clip(&mut self, clip: ClipId) {
        self.set_clip(Some(clip));
        let track = self.history.doc().clips.get(&clip).map(|c| c.track);
        self.arrange.selected_track = track;
        if let Some(t) = track {
            self.last_clip.insert(t, clip);
        }
        self.track_focus = false;
        self.follow_clip();
    }

    /// Makes `clip` the edited clip without touching the track: resets the
    /// editors' per-clip state when it changes and keeps the arrangement's
    /// clip selection in step with it.
    fn set_clip(&mut self, clip: Option<ClipId>) {
        if self.arrange.selected_clip != clip {
            self.steps.page = 0;
            self.chords.selected = None;
            self.roll.selected.clear();
            self.roll.lo = None;
            self.roll.zoom = None;
            self.roll.x0 = Ticks::ZERO;
            self.roll.stretch = TimeZoom::default();
        }
        self.arrange.selected_clip = clip;
        // placements of another clip stay selected only alongside one of this clip
        let doc = self.history.doc();
        let of_clip = |p: &PlacementId| doc.placements.get(p).is_some_and(|p| Some(p.clip) == clip);
        if !self.arrange.selection.iter().any(of_clip) {
            self.arrange.selection.clear();
        }
    }

    /// Makes `t` the selected track, as clicking its header, mixer strip
    /// or one of its grids does. The edited clip follows: if
    /// it is on another track it becomes `t`'s clip (the one last picked
    /// there, else the one playing in the launcher, else the one under the
    /// playhead, else its first), or none when `t` has no clips. So the
    /// clip editor, grids, mixer and inspector never show two tracks.
    fn focus_track(&mut self, t: TrackId) {
        self.arrange.selected_track = Some(t);
        let doc = self.history.doc();
        let on = self.arrange.selected_clip.and_then(|c| doc.clips.get(&c)).map(|c| c.track);
        if on != Some(t) {
            let next = self.clip_for_track(t);
            self.set_clip(next);
        }
    }

    /// The clip that selecting track `t` shows.
    fn clip_for_track(&self, t: TrackId) -> Option<ClipId> {
        let doc = self.history.doc();
        let on_t = |c: &ClipId| doc.clips.get(c).is_some_and(|x| x.track == t);
        if let Some(c) = self.last_clip.get(&t).filter(|c| on_t(c)) {
            return Some(*c);
        }
        if let Some(c) = self.session.playing.get(&t).filter(|c| on_t(c)) {
            return Some(*c);
        }
        let at = self.playback.playhead();
        let mut placed: Vec<_> = doc.placements.values().filter(|p| on_t(&p.clip)).collect();
        placed.sort_by_key(|p| p.start);
        if let Some(p) = placed.iter().find(|p| p.start <= at && at < p.start + p.length) {
            return Some(p.clip);
        }
        if let Some(p) = placed.first() {
            return Some(p.clip);
        }
        doc.clips.iter().find(|(_, c)| c.track == t).map(|(id, _)| *id)
    }

    /// Drops selections that point at things an edit or undo removed.
    fn fix_selection(&mut self) {
        // nor modules that are gone in the patch
        let doc = self.history.doc();
        let gone = |m: &ModuleId| !doc.modules.contains_key(m);
        self.grid.selected = self.grid.selected.filter(|m| !gone(m));
        self.grid.picked.retain(|m| !gone(m));
        self.grid.knob = self.grid.knob.filter(|(m, _)| !gone(m));
        self.grid.mapping = self.grid.mapping.take().filter(|p| !gone(&p.module));
        let doc = self.history.doc();
        self.last_clip.retain(|t, c| doc.clips.get(c).is_some_and(|x| x.track == *t));
        self.arrange.selection.retain(|p| doc.placements.contains_key(p));
        if self.arrange.selected_track.is_some_and(|t| !doc.tracks.contains_key(&t)) {
            self.arrange.selected_track = None;
            self.track_focus = false;
        }
        if self.slot_focus.as_ref().is_some_and(|(k, s)| k.slot(doc, *s).is_none()) {
            self.slot_focus = None;
        }
        if self.arrange.selected_clip.is_some_and(|c| !doc.clips.contains_key(&c)) {
            // another clip of the track takes its place
            let next = self.arrange.selected_track.and_then(|t| self.clip_for_track(t));
            let selection = std::mem::take(&mut self.arrange.selection);
            self.set_clip(next);
            self.arrange.selection = selection;
        }
        let doc = self.history.doc();
        if let MainView::Grid(g) = self.view
            && !doc.zones.contains_key(&g)
        {
            self.go(MainView::Arrange);
        }
    }

    /// The clip panel edits source `module` (a tab in its bar).
    fn show_source(&mut self, module: sat_doc::ModuleId) {
        if self.arrange.panel_source != Some(module) {
            self.steps.page = 0;
            self.chords.selected = None;
            self.roll.selected.clear();
        }
        self.arrange.panel_source = Some(module);
    }

    /// A grid on screen moves to the selected clip's track: the same kind
    /// of grid if that track has one, else its instrument, else its fx.
    fn follow_clip(&mut self) {
        let MainView::Grid(g) = self.view else { return };
        let doc = self.history.doc();
        let Some(track) = self.arrange.selected_clip.and_then(|c| doc.clips.get(&c)).map(|c| c.track) else {
            return;
        };
        let Some(here) = doc.zones.get(&g) else { return };
        if here.track == track {
            return;
        }
        let kinds = patch::grid_kinds(doc, track);
        let kind =
            [here.kind, ZoneKind::Instrument, ZoneKind::Fx].into_iter().find(|k| kinds.iter().any(|(gk, _)| gk == k));
        if let Some(k) = kind {
            self.open_grid(Some(track), k);
        }
    }

    /// The edited clip, its source module, its notes and its length.
    fn roll_target(&self) -> Option<(ClipId, sat_doc::ModuleId, Vec<Note>, Ticks)> {
        let clip = self.arrange.selected_clip?;
        let len = self.history.doc().clips.get(&clip)?.length;
        let (module, notes) = clip_notes(self.history.doc(), clip, self.arrange.panel_source);
        Some((clip, module?, notes, len))
    }

    /// Writes edited notes into the clip's pattern and takes their selection.
    fn write_notes(&mut self, label: &str, e: Edited) {
        let Some((clip, module, notes, _)) = self.roll_target() else { return };
        if e.notes != notes {
            self.edit(label, vec![Op::WritePattern { module, clip, notes: im::Vector::from(e.notes) }]);
        }
        self.roll.selected = e.selected;
    }

    /// Where clip tick `tick` is in the curves of note `n`: on the grid
    /// (or at the note's end) unless `free`.
    fn curve_tick(&self, n: &Note, tick: Ticks, free: bool) -> Ticks {
        let snap = if free { None } else { self.roll.snap };
        let end = n.start + n.len;
        let on = roll_edit::snap_round(tick, snap);
        // short notes are finer than the grid: their ends count as lines
        let at = [n.start, end, on]
            .into_iter()
            .filter(|t| *t >= n.start && *t <= end)
            .min_by_key(|t| (t.0 - tick.0).abs())
            .filter(|_| snap.is_some())
            .unwrap_or(tick);
        (at - n.start).clamp(Ticks::ZERO, n.len) + n.expr.skip
    }

    /// Gives note `note` of `notes` its curve in dimension `dim`.
    fn set_note_curve(
        &mut self,
        label: &str,
        notes: &[Note],
        note: usize,
        id: sat_doc::CurveId,
        dim: sat_doc::Dim,
        points: &[Breakpoint],
    ) {
        let Some((clip, module, ..)) = self.roll_target() else { return };
        let ops = note_curves::set_ops(self.history.doc(), (module, clip), notes, note, id, dim, points);
        // a drag that has not moved the point changes nothing
        let same = ops.iter().all(|o| match o {
            Op::SetCurves { id, curves } => self.history.doc().curves.get(id) == Some(curves),
            _ => false,
        });
        if !same {
            self.edit(label, ops);
        }
    }

    fn press_roll(&mut self, pt: Point, double: bool) {
        let (Some(g), Some((_, _, notes, len))) = (self.roll_geom.clone(), self.roll_target()) else { return };
        let shift = self.mods.shift_key();
        let hit = g.hit(&notes, pt);
        // any press closes the cc picker (a press inside it, off an entry, keeps it)
        let was_cc_menu = std::mem::take(&mut self.roll.cc_menu);
        if was_cc_menu && matches!(hit, RollHit::Nothing) && g.cc_menu.as_ref().is_some_and(|m| m.rect.contains(pt)) {
            self.roll.cc_menu = true;
        }
        // the cc lane edits nothing until it has a target
        let hit = match hit {
            RollHit::Velocity { .. } if self.roll.lane.note_value().is_none() => RollHit::Nothing,
            h => h,
        };
        let key = self.clip_key();
        let scaled = (self.roll.in_key || self.roll.fold) && key.scale != 0;
        match hit {
            RollHit::CcMenu => {
                self.roll.lane = piano_roll::RollLane::Cc;
                self.roll.cc_menu = !was_cc_menu;
            }
            RollHit::CcPick(i) => {
                if let Some(t) = g.cc_menu.as_ref().and_then(|m| m.entries.get(i)).and_then(|e| e.target.clone()) {
                    self.roll.cc = Some(t);
                    self.roll.lane = piano_roll::RollLane::Cc;
                }
            }
            RollHit::Scale => {
                if let Some(m) = g.module {
                    self.open_pop(Pop::Setting(Place::Module(m)), Point::new(g.scale.x0, g.scale.y1 + 2.0));
                }
            }
            RollHit::Fold => {
                self.roll.fold = key.scale == 0 || !self.roll.fold;
                self.want_scale(&g);
            }
            RollHit::InKey => {
                self.roll.in_key = key.scale == 0 || !self.roll.in_key;
                self.want_scale(&g);
            }
            RollHit::Tool(t) => self.roll.tool = t,
            RollHit::Lane(k) => self.roll.lane = k,
            RollHit::Envelope { index, tick, pos } => {
                let Some((target, _)) = g.envelope.clone() else { return };
                let doc = self.history.doc();
                let points: Vec<Breakpoint> =
                    doc.clips[&g.clip].envelopes.get(&target).map_or_else(Vec::new, |p| p.iter().copied().collect());
                match index {
                    // double-click a point to delete it
                    Some(i) if double => {
                        let after = automation::remove(&points, i);
                        self.edit(
                            "delete point",
                            vec![Op::SetClipEnvelope { clip: g.clip, target, points: after.into() }],
                        );
                    }
                    Some(index) => {
                        self.history.begin_gesture("move point");
                        self.roll_drag = Some(RollDrag::Envelope { target, index, points });
                    }
                    None => {
                        let snap = if self.mods.alt_key() { None } else { self.roll.snap };
                        let tick = roll_edit::snap_round(tick, snap).clamp(Ticks::ZERO, len);
                        let value = automation::value_at(doc, &target, pos);
                        let (after, index) = automation::insert(&points, tick, value);
                        self.history.begin_gesture("add point");
                        self.edit(
                            "add point",
                            vec![Op::SetClipEnvelope {
                                clip: g.clip,
                                target: target.clone(),
                                points: after.clone().into(),
                            }],
                        );
                        self.roll_drag = Some(RollDrag::Envelope { target, index, points: after });
                    }
                }
            }
            RollHit::BendRange => {
                let now = g.curves.as_ref().map_or(12.0, |c| c.bend);
                self.roll.bend = note_curves::next_range(now);
            }
            RollHit::Curve { note: None, .. } => {
                if !shift {
                    self.roll.selected.clear();
                }
            }
            RollHit::Curve { note: Some(note), index, tick, pos } => {
                let Some(cl) = &g.curves else { return };
                if !self.roll.selected.contains(&note) {
                    self.roll.selected = vec![note];
                }
                let (dim, n) = (cl.dim, notes[note]);
                let points = note_curves::points(self.history.doc(), &n, dim);
                let id = sat_doc::CurveId::new();
                match index {
                    Some(i) if double => {
                        self.set_note_curve("delete point", &notes, note, id, dim, &automation::remove(&points, i));
                    }
                    Some(index) => {
                        self.history.begin_gesture("move point");
                        self.roll_drag = Some(RollDrag::Curve { notes, note, dim, id, index, points });
                    }
                    None => {
                        let free = self.mods.alt_key();
                        let at = self.curve_tick(&n, tick, free);
                        let value = note_curves::value_at(dim, pos, cl.bend, free);
                        let (points, index) = note_curves::insert(&points, dim, at, value);
                        self.history.begin_gesture("add point");
                        self.set_note_curve("add point", &notes, note, id, dim, &points);
                        // the drag goes on from the note as it is now
                        let notes = self.roll_target().map_or(notes, |t| t.2);
                        self.roll_drag = Some(RollDrag::Curve { notes, note, dim, id, index, points });
                    }
                }
            }
            RollHit::Side(k) => self.roll.side = if self.roll.side == Some(k) { None } else { Some(k) },
            RollHit::Dice => self.randomize_roll(),
            RollHit::Amount { param, value } => {
                let slider = g
                    .random
                    .as_ref()
                    .and_then(|rp| rp.rows.iter().find(|(p, ..)| *p == piano_roll::RandomRow::Now(param)))
                    .map(|r| r.2);
                // double-click turns a value off
                self.roll.random.set(param, if double { 0.0 } else { value });
                if let (Some(slider), false) = (slider, double) {
                    self.roll_drag = Some(RollDrag::Amount { param, slider });
                }
            }
            RollHit::Snap => self.roll.snap = next_snap(self.roll.snap),
            RollHit::Quantise => self.quantize_roll(),
            RollHit::QuantGrid(i) => self.roll.quant.grid = i,
            RollHit::QuantEdge(starts) => {
                if starts {
                    self.roll.quant.starts = !self.roll.quant.starts;
                } else {
                    self.roll.quant.ends = !self.roll.quant.ends;
                }
            }
            RollHit::QuantSlider { which, value } => {
                // double-click resets: full strength, no swing or humanize
                let reset = if which == piano_roll::QuantSlider::Strength { 1.0 } else { 0.0 };
                which.set(&mut self.roll.quant, if double { reset } else { value });
                let slider = g.quant.as_ref().and_then(|q| q.sliders.iter().find(|(k, ..)| *k == which)).map(|r| r.2);
                if let (Some(slider), false) = (slider, double) {
                    self.roll_drag = Some(RollDrag::Quant { which, slider });
                }
            }
            RollHit::Note { index, .. } if double => {
                self.write_notes("delete note", roll_edit::delete(&notes, &[index]));
            }
            RollHit::Note { index, .. } if shift => {
                if let Some(k) = self.roll.selected.iter().position(|&i| i == index) {
                    self.roll.selected.remove(k);
                } else {
                    self.roll.selected.push(index);
                }
            }
            RollHit::Note { index, edge } => {
                if !self.roll.selected.contains(&index) {
                    self.roll.selected = vec![index];
                }
                let (sel, anchor) = (self.roll.selected.clone(), notes[index]);
                self.history.begin_gesture(if edge { "resize notes" } else { "move notes" });
                self.roll_drag = Some(if edge {
                    RollDrag::Resize { notes, sel, anchor, from: pt }
                } else {
                    RollDrag::Move { notes, sel, anchor, from: pt }
                });
            }
            RollHit::Grid { tick, pitch } if self.roll.tool == Tool::Draw => {
                let pitch = if scaled { piano_roll::key_snap(pitch, key) } else { pitch };
                let start = roll_edit::snap_floor(tick, self.roll.snap);
                let note =
                    Note { start, len: self.note_len, pitch, velocity: 0.8, chance: 1.0, expr: sat_doc::Expr::NONE };
                self.history.begin_gesture("draw note");
                let e = roll_edit::add(&notes, note, len);
                let (sel, anchor) = (e.selected.clone(), e.notes[e.selected[0]]);
                let after = e.notes.clone();
                self.write_notes("draw note", e);
                // keep dragging to set its length
                self.roll_drag = Some(RollDrag::Resize { notes: after, sel, anchor, from: pt });
            }
            RollHit::Grid { .. } => {
                let keep = if shift { self.roll.selected.clone() } else { Vec::new() };
                self.roll.selected = keep.clone();
                self.roll_drag = Some(RollDrag::Box { from: pt, keep });
                self.history.begin_gesture("select");
            }
            RollHit::Velocity { index: Some(i), value: pos } => {
                if !self.roll.selected.contains(&i) {
                    self.roll.selected = vec![i];
                }
                let sel = self.roll.selected.clone();
                let value = self.roll.lane.note_value().unwrap_or(randomize::NoteValue::Velocity);
                // alt drags the range picked every play, out from the value
                let range = self.mods.alt_key().then_some(notes[i]);
                let label = if range.is_some() { "range" } else { value.label() };
                self.history.begin_gesture(label);
                let e = match range {
                    Some(a) => {
                        randomize::map_targets(&notes, &sel, |n| value.with_range_pos(n, pos as f64 - value.pos(&a)))
                    }
                    None => randomize::map_targets(&notes, &sel, |n| value.with_pos(n, pos as f64)),
                };
                self.write_notes(label, e);
                self.roll_drag = Some(RollDrag::Velocity { notes, sel, value, range });
            }
            RollHit::RandomMode(m) => self.roll.random_mode = m,
            RollHit::Range { value, amount } => {
                let sel = self.roll.selected.clone();
                // double-click turns a range off (chance back to always)
                let amount = match (double, value) {
                    (true, randomize::NoteValue::Chance) => 1.0,
                    (true, _) => 0.0,
                    _ => amount,
                };
                self.history.begin_gesture("range");
                self.write_notes("range", randomize::map_targets(&notes, &sel, |n| value.with_amount(n, amount)));
                let slider = g
                    .random
                    .as_ref()
                    .and_then(|rp| rp.rows.iter().find(|(k, ..)| *k == piano_roll::RandomRow::Play(value)))
                    .map(|r| r.2);
                if let (Some(slider), false) = (slider, double) {
                    self.roll_drag = Some(RollDrag::Range { notes, sel, value, slider });
                }
            }
            RollHit::Key(pitch) => {
                self.roll.selected =
                    notes.iter().enumerate().filter(|(_, n)| n.pitch == pitch).map(|(i, _)| i).collect();
            }
            RollHit::Velocity { index: None, .. } | RollHit::Nothing => {
                if !shift {
                    self.roll.selected.clear();
                }
            }
        }
    }

    fn roll_drag_to(&mut self) {
        let (Some(d), Some(g), Some((_, _, _, len))) =
            (self.roll_drag.clone(), self.roll_geom.clone(), self.roll_target())
        else {
            return;
        };
        let l = &g.layout;
        let snap = if self.mods.alt_key() { None } else { self.roll.snap };
        let pt = self.cursor;
        match d {
            RollDrag::Move { notes, sel, anchor, from } => {
                let raw = l.tick_at(pt.x).0 - l.tick_at(from.x).0;
                let start = roll_edit::snap_round(Ticks(anchor.start.0 + raw), snap);
                let key = self.clip_key();
                let dt = start.0 - anchor.start.0;
                let (a, b) = (l.pitch_at(from.y), l.pitch_at(pt.y));
                let e = if (self.roll.in_key || self.roll.fold) && key.scale != 0 {
                    let steps = roll_edit::degree(b, key) - roll_edit::degree(a, key);
                    roll_edit::move_in_key(&notes, &sel, dt, steps, key, len)
                } else {
                    roll_edit::move_by(&notes, &sel, dt, b as i32 - a as i32, len)
                };
                self.write_notes("move notes", e);
            }
            RollDrag::Resize { notes, sel, anchor, from } => {
                let raw = l.tick_at(pt.x).0 - l.tick_at(from.x).0;
                let end = anchor.start + anchor.len;
                let new_end = roll_edit::snap_round(Ticks(end.0 + raw), snap);
                let min = snap.unwrap_or(Ticks(sat_doc::sat_time::PPQ / 16));
                let e = roll_edit::resize_by(&notes, &sel, new_end.0 - end.0, min, len);
                if let Some(&i) = e.selected.first() {
                    self.note_len = e.notes[i].len;
                }
                self.write_notes("resize notes", e);
            }
            RollDrag::Velocity { notes, sel, value, range } => {
                let pos = l.vel_at(pt.y) as f64;
                let e = match range {
                    Some(a) => randomize::map_targets(&notes, &sel, |n| value.with_range_pos(n, pos - value.pos(&a))),
                    None => randomize::map_targets(&notes, &sel, |n| value.with_pos(n, pos)),
                };
                self.write_notes(if range.is_some() { "range" } else { value.label() }, e);
            }
            RollDrag::Range { notes, sel, value, slider } => {
                let a = piano_roll::RandomPanel::amount_at(slider, pt.x);
                self.write_notes("range", randomize::map_targets(&notes, &sel, |n| value.with_amount(n, a)));
            }
            RollDrag::Box { from, keep } => {
                let notes = self.roll_target().map(|t| t.2).unwrap_or_default();
                let b = Rect::from_points(from, pt).intersect(l.grid);
                let mut sel = roll_edit::in_box(
                    &notes,
                    l.tick_at(b.x0),
                    l.tick_at(b.x1),
                    l.pitch_at(b.y1 - 0.5),
                    l.pitch_at(b.y0 + 0.5),
                );
                for k in keep {
                    if !sel.contains(&k) {
                        sel.push(k);
                    }
                }
                self.roll.rubber = Some(b);
                self.roll.selected = sel;
            }
            RollDrag::Envelope { target, index, points } => {
                let doc = self.history.doc();
                let tick = roll_edit::snap_round(l.tick_at(pt.x), snap).clamp(Ticks::ZERO, len);
                let value = automation::value_at(doc, &target, piano_roll::env_pos(l, pt.y));
                let after = automation::move_point(&points, index, tick, value);
                let now = doc.clips.get(&g.clip).and_then(|c| c.envelopes.get(&target));
                if now.is_none_or(|p| p.iter().ne(after.iter())) {
                    self.edit("move point", vec![Op::SetClipEnvelope { clip: g.clip, target, points: after.into() }]);
                }
            }
            RollDrag::Curve { notes, note, dim, id, index, points } => {
                let (Some(n), Some(cl)) = (notes.get(note), &g.curves) else { return };
                let free = self.mods.alt_key();
                let at = self.curve_tick(n, l.tick_at(pt.x), free);
                let value = note_curves::value_at(dim, piano_roll::env_pos(l, pt.y), cl.bend, free);
                let after = automation::move_point(&points, index, at, value);
                self.set_note_curve("move point", &notes, note, id, dim, &after);
            }
            RollDrag::Quant { which, slider } => {
                which.set(&mut self.roll.quant, piano_roll::RandomPanel::amount_at(slider, pt.x));
            }
            RollDrag::Amount { param, slider } => {
                self.roll.random.set(param, piano_roll::RandomPanel::amount_at(slider, pt.x));
            }
        }
    }

    /// Quantizes the selected notes (every note when none is selected)
    /// with the quantize page's settings, as one undo step.
    fn quantize_roll(&mut self) {
        let Some((_, _, notes, len)) = self.roll_target() else { return };
        let q = self.roll.quant.clone();
        if !q.starts && !q.ends {
            return;
        }
        let e = sat_ui::quantize::apply(&notes, &self.roll.selected, &q, self.roll.random.seed, len);
        self.roll.random.seed = self.roll.random.seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
        self.write_notes("quantize", e);
    }

    /// Randomizes the selected notes (every note when none is selected) by
    /// the randomize panel's amounts, as one undo step, then moves the seed
    /// on so the next roll falls differently.
    fn randomize_roll(&mut self) {
        let Some((clip, module, notes, len)) = self.roll_target() else { return };
        let r = self.roll.random.clone();
        if !r.any() || notes.is_empty() {
            return;
        }
        let key = self.clip_key();
        let keyed = (self.roll.in_key || self.roll.fold) && key.scale != 0;
        let grid = self.roll.snap.unwrap_or(Ticks::sixteenths(1));
        let e = randomize::notes(&notes, &self.roll.selected, &r, grid, keyed.then_some(key), len);
        if e.notes != notes {
            self.edit("randomize", vec![Op::WritePattern { module, clip, notes: im::Vector::from(e.notes.clone()) }]);
        }
        self.roll.selected = e.selected;
        self.roll.random.seed = self.roll.random.seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
    }

    /// Zooms the piano roll's time by `k` around screen x `x`.
    fn zoom_roll(&mut self, g: &RollGeom, k: f64, x: f64) {
        match g.layout.zoomed(k, x) {
            Some((z, o)) => {
                self.roll.zoom = Some(z);
                self.roll.x0 = o;
            }
            None => {
                self.roll.zoom = None;
                self.roll.x0 = Ticks::ZERO;
            }
        }
    }

    /// Ctrl+V pastes the copied notes: at the grid line by the pointer when
    /// that is over the notes (also when the keys go elsewhere), else behind
    /// the selected notes, or where they came from.
    fn paste_notes(&mut self, key: &Key) -> bool {
        let ctrl = self.mods.control_key() || self.mods.super_key();
        if !ctrl
            || self.mods.shift_key()
            || self.mods.alt_key()
            || !matches!(key, Key::Character(c) if c.eq_ignore_ascii_case("v"))
            || self.panel != PanelView::Clip
            || self.roll_drag.is_some()
            || self.note_clipboard.is_empty()
        {
            return false;
        }
        let Some(g) = self.roll_geom.as_ref() else { return false };
        let over = g.layout.grid.contains(self.cursor).then(|| g.layout.tick_at(self.cursor.x));
        if over.is_none() && !self.panel_focus {
            return false;
        }
        let Some((_, _, notes, len)) = self.roll_target() else { return false };
        let at = match over {
            Some(t) => roll_edit::snap_floor(t, self.roll.snap),
            None if self.roll.selected.is_empty() => self.note_clipboard.from,
            None => roll_edit::Copied::of(&notes, &self.roll.selected, self.roll.snap).behind(),
        };
        let e = self.note_clipboard.paste(&notes, at, len);
        self.add_notes("paste notes", e);
        true
    }

    /// Writes notes that were copied in, or says that there was no room.
    fn add_notes(&mut self, label: &str, e: Option<Edited>) {
        match e {
            Some(e) => self.write_notes(label, e),
            None => self.say("no room for the notes there: make the region longer".into()),
        }
    }

    /// Keys for the piano roll; returns whether the key was used.
    fn roll_key(&mut self, key: &Key) -> bool {
        if self.panel != PanelView::Clip || self.roll_drag.is_some() || self.mods.alt_key() || !self.panel_focus {
            return false;
        }
        let Some((_, _, notes, len)) = self.roll_target() else { return false };
        let sel = self.roll.selected.clone();
        let ctrl = self.mods.control_key() || self.mods.super_key();
        let step = self.roll.snap.unwrap_or(Ticks::sixteenths(1)).0;
        let octave = if self.mods.shift_key() { 12 } else { 1 };
        match key {
            Key::Named(NamedKey::Delete | NamedKey::Backspace) if !sel.is_empty() => {
                self.write_notes("delete notes", roll_edit::delete(&notes, &sel));
            }
            Key::Named(NamedKey::ArrowUp | NamedKey::ArrowDown) if !sel.is_empty() => {
                let up = matches!(key, Key::Named(NamedKey::ArrowUp));
                let dk = self.clip_key();
                let e = if (self.roll.in_key || self.roll.fold) && dk.scale != 0 && octave == 1 {
                    // one degree of the key
                    roll_edit::move_in_key(&notes, &sel, 0, if up { 1 } else { -1 }, dk, len)
                } else {
                    roll_edit::move_by(&notes, &sel, 0, if up { octave } else { -octave }, len)
                };
                self.write_notes("transpose", e);
            }
            Key::Named(NamedKey::ArrowLeft) if !sel.is_empty() => {
                self.write_notes("move notes", roll_edit::move_by(&notes, &sel, -step, 0, len));
            }
            Key::Named(NamedKey::ArrowRight) if !sel.is_empty() => {
                self.write_notes("move notes", roll_edit::move_by(&notes, &sel, step, 0, len));
            }
            Key::Named(NamedKey::Escape) => self.roll.selected.clear(),
            Key::Character(c)
                if ctrl && !sel.is_empty() && (c.eq_ignore_ascii_case("c") || c.eq_ignore_ascii_case("x")) =>
            {
                self.note_clipboard = roll_edit::Copied::of(&notes, &sel, self.roll.snap);
                if c.eq_ignore_ascii_case("x") {
                    self.write_notes("cut notes", roll_edit::delete(&notes, &sel));
                }
            }
            Key::Character(c) if ctrl && !self.mods.shift_key() && !sel.is_empty() && c.eq_ignore_ascii_case("d") => {
                let copy = roll_edit::Copied::of(&notes, &sel, self.roll.snap);
                self.add_notes("duplicate notes", copy.paste(&notes, copy.behind(), len));
            }
            Key::Character(c) if !ctrl && c.eq_ignore_ascii_case("q") => self.quantize_roll(),
            Key::Character(c) if ctrl && c.eq_ignore_ascii_case("a") => self.roll.selected = (0..notes.len()).collect(),
            _ => return false,
        }
        true
    }

    fn press(&mut self) {
        // a mouse gesture starts its own undo step
        self.end_cc_gesture();
        let now = Instant::now();
        let pt = self.cursor;
        let double =
            self.last_click.is_some_and(|(t, p)| now.duration_since(t) < DOUBLE_CLICK && (p - pt).hypot() < 4.0);
        self.last_click = Some((now, pt));
        if self.palette.is_some() {
            let hit = self.palette_layout.as_ref().and_then(|l| l.hit(pt)).map(|e| e.action);
            self.palette = None;
            if let Some(a) = hit {
                self.run(a);
            }
            return;
        }
        if self.settings.is_some() {
            if let Some(h) = self.settings_layout.as_ref().map(|l| l.hit(pt)) {
                self.press_settings(h);
            }
            return;
        }
        if let Some((m, target)) = self.context.take() {
            if let Some(act) = m.hit(pt) {
                self.run_act(act, target);
            }
            return self.update_title();
        }
        if self.press_pop(pt, double) {
            return self.update_title();
        }
        if self.arrange.renaming.is_some()
            && !matches!(
                self.layout.as_ref().map(|l| l.hit_with(Some(self.history.doc()), pt)),
                Some(Hit::Section { .. })
            )
        {
            self.commit_rename();
        }
        let Some(sl) = self.shell else { return };
        if !sl.panel.contains(pt) {
            self.end_typing();
        }
        // a press anywhere but in the browser takes the keys away from it
        self.browser.typing = false;
        self.browser.focus = false;
        if let Some(h) = sl.handle_at(pt) {
            if double {
                match h {
                    Handle::Panel => self.dock.toggle_panel(),
                    Handle::Left => self.dock.set_side(Side::Left, false),
                }
            } else {
                self.dock_drag = Some(h);
            }
            return;
        }
        // the bottom bar: what the panel shows, and the patch
        if self.jobs.now().is_some() && shell::job_cancel(&sl).contains(pt) {
            return self.jobs.cancel();
        }
        if sl.status.contains(pt) {
            match shell::bottom_buttons(&sl, self.in_patch()).into_iter().find(|(_, r)| r.contains(pt)).map(|(b, _)| b)
            {
                Some(BottomButton::Show(v)) => self.toggle_show(v),
                Some(BottomButton::Patch) => self.toggle_patch(),
                None => {}
            }
            return;
        }
        let slot = sl.slot_at(pt);
        self.panel_focus = slot == Some(Slot::Panel);
        // a press on a header or strip sets it again
        self.track_focus = false;
        self.slot_focus = None;
        if slot == Some(Slot::Left) {
            return self.press_browser(pt, double);
        }
        if sl.panel.contains(pt) {
            return self.press_panel(sl, pt, double);
        }
        if let Some(sl) = self.shell
            && sl.topbar.contains(pt)
        {
            let bar = shell::transport(sl.topbar);
            match bar.buttons.into_iter().find(|(_, r)| r.contains(pt)).map(|(b, _)| b) {
                Some(TransportButton::Stop) => {
                    self.stop_recording();
                    if self.playback.playing {
                        self.playback.stop_at(self.stop_returns);
                    } else {
                        self.playback.locate(Ticks::ZERO);
                    }
                    return;
                }
                Some(TransportButton::Play) => return self.toggle_play(false),
                Some(TransportButton::Record) => {
                    return if self.rec.is_some() { self.stop_recording() } else { self.start_recording() };
                }
                Some(TransportButton::Loop) => return self.toggle_loop(),
                Some(TransportButton::Metronome) => return self.toggle_metronome(),
                None => {}
            }
            if bar.tempo.contains(pt) {
                if double {
                    // type a number: the palette reads it as a tempo
                    self.palette = Some(PaletteView::default());
                } else {
                    self.history.begin_gesture("tempo");
                    self.tempo_drag = Some((pt, self.bpm()));
                }
                return;
            }
            if let Some((sort, r)) =
                shell::song_settings(sl.topbar, self.history.doc()).into_iter().find(|(_, r)| r.contains(pt))
            {
                return self.open_pop(Pop::Setting(Place::Shared(sort, Uses::Song)), Point::new(r.x0, sl.topbar.y1));
            }
            if bar.metre.contains(pt) {
                return self.open_metre_menu(bar.metre);
            }
            match shell::top_buttons(sl.topbar).into_iter().find(|(_, r)| r.contains(pt)) {
                Some((TopButton::Side, _)) => self.dock.toggle_side(Side::Left),
                Some((TopButton::File, r)) => self.open_file_menu(r),
                Some((TopButton::Find, _)) => self.palette = Some(PaletteView::default()),
                Some((TopButton::Settings, _)) => self.settings = Some(Section::Interface),
                None => {}
            }
            return;
        }
        if matches!(self.view, MainView::Grid(_)) {
            return self.press_grid(pt, double);
        }
        let Some(layout) = self.layout.clone() else { return };
        let hit = layout.hit_with(Some(self.history.doc()), pt);
        if !matches!(hit, Hit::AutoPoint { .. } | Hit::AutoLane { .. }) {
            self.arrange.auto_sel = None;
        }
        if matches!(hit, Hit::Block(_) | Hit::BlockEdge { .. } | Hit::BlockRow(..) | Hit::RowRemove(_)) {
            return self.press_blocks(hit, double);
        }
        self.clear_blocks();
        match hit {
            // (taken above)
            Hit::Block(_) | Hit::BlockEdge { .. } | Hit::BlockRow(..) | Hit::RowRemove(_) => {}
            Hit::Session(h) => self.session_hit(h, double, pt),
            Hit::Clip { placement, clip } => {
                self.arrange.selected_section = None;
                let add = self.mods.shift_key() || self.mods.control_key() || self.mods.super_key();
                self.arrange.time_sel = None;
                if add && self.arrange.selection.remove(&placement) {
                    return;
                }
                if !add && !self.arrange.selection.contains(&placement) {
                    self.arrange.selection.clear();
                }
                self.arrange.selection.insert(placement);
                self.select_clip(clip);
                if double && !add {
                    return self.open_editor();
                }
                self.begin_clip_drag(placement, None, add);
            }
            Hit::ClipEdge { placement, clip, right } => {
                self.select_clip(clip);
                self.arrange.time_sel = None;
                self.arrange.selection = [placement].into();
                self.begin_clip_drag(placement, Some(right), false);
            }
            Hit::Section { id, edge } => {
                self.arrange.selection.clear();
                self.arrange.time_sel = None;
                if self.arrange.renaming.as_ref().is_some_and(|(r, _)| *r != Rename::Section(id)) {
                    self.commit_rename();
                }
                if double && !edge {
                    return self.start_rename(Rename::Section(id));
                }
                self.arrange.selected_section = Some(id);
                if let Some(sc) = self.history.doc().sections.iter().find(|s| s.id == id)
                    && !self.playback.playing
                {
                    self.playback.locate(sc.start);
                }
                if edge {
                    self.history.begin_gesture("resize section");
                }
                self.section_drag = Some(SectionDrag { id, press: pt, edge });
            }
            Hit::SectionLane(at) => {
                self.commit_rename();
                self.arrange.selected_section = None;
                if double {
                    let (at, bar) = sat_ui::song::bar_at(self.history.doc(), at.max(Ticks::ZERO));
                    if let Some((id, ops)) = sat_ui::song::add_section(self.history.doc(), at, Ticks(bar.0 * 8)) {
                        self.edit("add section", ops);
                        self.arrange.selected_section = Some(id);
                    }
                }
            }
            Hit::LoopStrip(part, at) => {
                let at = self.snap_tick(at);
                self.history.begin_gesture("loop");
                self.loop_drag = Some(LoopDrag { part, from: self.history.doc().loop_range, at, press: pt });
            }
            Hit::AutoToggle(t) => self.toggle_lanes(t),
            Hit::LaneAdd(t) => self.open_lane_picker(t, None),
            Hit::LaneRemove(id) => self.remove_lane(id),
            hit @ (Hit::AutoPoint { .. } | Hit::AutoLane { .. }) => self.press_lane(hit, double),
            Hit::Tool(t) => self.press_tool(t, &layout),
            Hit::AddTrack => {
                let ready = sat_ui::starter::STARTERS.iter().enumerate();
                let mut rows: Vec<ctx::Row> =
                    ready.map(|(i, s)| ctx::item(s.name, s.made_of, Act::Pick(i as u16))).collect();
                rows.extend([
                    ctx::Row::Line,
                    ctx::item("empty track", "ctrl t", Act::AddTrack),
                    ctx::item("group", "", Act::AddGroup),
                    ctx::item("return", "", Act::AddReturn),
                    ctx::item("vca", "", Act::AddVca),
                ]);
                self.menu_under(rows, Target::NewTrack, layout.add_track);
            }
            Hit::Back(None) => {
                if self.session.any_launcher() {
                    self.back_to_arrangement();
                }
            }
            Hit::Back(Some(t)) => self.track_back(t),
            Hit::BackLane(id) => {
                if let Some(x) = self.history.doc().lanes.get(&id).map(|l| l.target.clone()) {
                    self.lane_back(x);
                }
            }
            Hit::Fold(t) => {
                if !self.arrange.collapsed.remove(&t) {
                    self.arrange.collapsed.insert(t);
                }
            }
            Hit::Mute(t) => self.toggle_flag(t, TrackFlag::Mute),
            Hit::Solo(t) => self.toggle_flag(t, TrackFlag::Solo),
            Hit::Arm(t) => self.toggle_flag(t, TrackFlag::Arm),
            Hit::Volume(t) => self.begin_drag(ParamTarget::Gain(t), Axis::Vertical { travel: KNOB_TRAVEL }, double),
            Hit::Pan(t) => self.begin_drag(ParamTarget::Pan(t), Axis::Vertical { travel: KNOB_TRAVEL }, double),
            Hit::Lane(t, at) if double && layout.row_at(pt.y).is_some_and(|r| r.kind == RowKind::Track) => {
                self.draw_clip(t, at)
            }
            Hit::Take { placement, clip, take, at } => {
                self.select_clip(clip);
                let doc = self.history.doc();
                let (Some(c), Some(p)) = (doc.clips.get(&clip), doc.placements.get(&placement)) else { return };
                let Some(a) = c.audio.clone() else { return };
                let after = comp_segment(&a, at, take, c.length);
                let origin = p.start - p.offset;
                self.history.begin_gesture("comp");
                if after != a {
                    self.edit("comp", vec![Op::SetClipAudio { clip, audio: Some(after) }]);
                }
                self.audio_drag = Some(AudioDrag::Comp { clip, take, origin, from: snap16(at), start: Box::new(a) });
            }
            Hit::Fade { placement, clip, out } => {
                self.select_clip(clip);
                let Some(p) = self.history.doc().placements.get(&placement) else { return };
                let origin = p.start - p.offset;
                self.history.begin_gesture("fade");
                self.audio_drag = Some(AudioDrag::Fade { clip, origin, out });
            }
            Hit::Header(t) if double => self.open_track(t),
            Hit::Header(t) => {
                // a track header selects the track, not its clips (as in Live)
                self.arrange.selection.clear();
                self.arrange.time_sel = None;
                self.arrange.selected_section = None;
                self.focus_track(t);
                self.track_focus = true;
            }
            Hit::Ruler(t) => {
                // a click locates (on release); a drag zooms and scrolls
                let px_per_bar = self.arrange.px_per_bar;
                self.view_drag = Some(ViewDrag::Ruler { press: pt, tick: t.0 as f64, px_per_bar, moved: false });
            }
            Hit::RowEdge(size) => {
                let Some(row) = layout.rows.iter().find(|r| r.size() == size) else { return };
                if double {
                    self.arrange.sizes.remove(&size);
                } else {
                    self.view_drag = Some(ViewDrag::RowEdge { size, h: row.clip_h, y: pt.y });
                }
            }
            Hit::Lane(_, at)
                if layout.row_at(pt.y).is_some_and(|r| matches!(r.kind, RowKind::Track | RowKind::Group)) =>
            {
                let add = self.mods.shift_key();
                let anchor = self.snap_tick(at);
                let tracks = layout.tracks_between(self.history.doc(), pt.y, pt.y);
                if let Some(r) = layout.row_at(pt.y).filter(|r| r.kind == RowKind::Track) {
                    self.focus_track(r.track);
                }
                self.track_focus = false;
                if !add {
                    self.arrange.selection.clear();
                }
                self.arrange.selected_section = None;
                self.arrange.time_sel = Some(TimeSel { start: anchor, end: anchor, tracks });
                self.sel_drag = Some(SelDrag { anchor, y: pt.y, press: pt, add });
            }
            Hit::Lane(..) | Hit::Nothing => {
                self.arrange.selection.clear();
                self.arrange.time_sel = None;
            }
        }
    }

    /// The knob (or choice) at `pt` in the editor of a euclid, a turing or a
    /// chord builder.
    fn editor_knob(&self, pt: Point) -> Option<(ModuleId, &'static str)> {
        if self.panel != PanelView::Clip || self.shell.and_then(|sl| sl.slot_at(pt)) != Some(Slot::Panel) {
            return None;
        }
        let steps = self.step_geom.as_ref().and_then(|g| Some((g.module, g.param_at(pt)?)));
        let chords = || {
            let g = self.chord_geom.as_ref()?;
            let on = g.knobs.iter().chain(&g.drops).find(|(_, r)| r.contains(pt))?;
            Some((g.module, on.0))
        };
        steps.or_else(chords)
    }

    /// A right-click: in the arrangement, a menu for what is under the
    /// pointer (selecting it first, as a left click would).
    fn right_press(&mut self) {
        let pt = self.cursor;
        self.capture_target = None;
        if self.context.take().is_some() || self.palette.is_some() || self.settings.is_some() {
            return;
        }
        self.commit_rename();
        // the metronome and record buttons: their settings
        if let Some(sl) = self.shell
            && shell::transport(sl.topbar)
                .buttons
                .iter()
                .any(|(b, r)| matches!(b, TransportButton::Metronome | TransportButton::Record) && r.contains(pt))
        {
            self.settings = Some(Section::Record);
            return;
        }
        // a send knob: its own menu
        if self.shell.and_then(|sl| sl.slot_at(pt)) == Some(Slot::Panel)
            && self.panel == PanelView::Mixer
            && let Some(MixHit::Knob(t, Knob::Send(ret))) = self.mixer.as_ref().map(|m| m.hit(pt))
        {
            self.select_track(t);
            let rows = send_menu(self.history.doc(), t, ret);
            return self.open_menu(rows, Target::Send(t, ret), pt);
        }
        if let Some((rows, target)) = self.quick_menu(pt).or_else(|| self.browser_menu(pt)) {
            return self.open_menu(rows, target, pt);
        }
        // a knob in a note module's editor: what moves it
        if let Some((m, key)) = self.editor_knob(pt) {
            let doc = self.history.doc();
            if doc.modules.get(&m).is_some_and(|x| sat_modules::live::takes_live(&x.kind, key)) {
                let rows = vec![ctx::item("modulation\u{2026}", "", Act::Modulation)];
                return self.open_menu(rows, Target::Knob(m, key), pt);
            }
        }
        // a mixer strip: the track's menu
        let on_track = match self.shell.and_then(|sl| sl.slot_at(pt)) {
            Some(Slot::Panel) if self.panel == PanelView::Mixer => match self.mixer.as_ref().map(|m| m.hit(pt)) {
                Some(MixHit::Strip(t)) => Some(t),
                _ => None,
            },
            _ => None,
        };
        if let Some(t) = on_track {
            self.select_track(t);
            let (w, h) = self.window_size();
            let rows = header_menu(self.history.doc(), t);
            self.context = Some((ContextMenu::new(rows, pt, Rect::new(0.0, 0.0, w, h)), Target::Header(t)));
            return;
        }
        // a modulation band in the patch view: remove the route
        if matches!(self.view, MainView::Grid(_))
            && let Some(PatchHit::ModDepth(id)) = self.grid_layout.as_ref().map(|l| l.hit(pt))
        {
            self.edit("remove modulation", vec![Op::SetModRoute { id, route: None }]);
            return;
        }
        // a cable, a port or a scope: pin what goes through it. A grouped
        // module's port: show it on the group's card, or stop
        if matches!(self.view, MainView::Grid(_))
            && let Some(l) = self.grid_layout.as_ref()
        {
            let doc = self.history.doc();
            let signal = match l.hit(pt) {
                PatchHit::Pin(i) | PatchHit::Scope(i) => l.tiles.get(i).map(|t| t.port.clone()),
                PatchHit::Out(m, key) => Some(PortRef::new(m, key)),
                PatchHit::In(m, key) => sat_modules::signals::into(doc, m, key),
                _ => l.cable_at(doc, pt).map(|(p, _)| p),
            };
            let pin = signal.map(|p| {
                let label = if sat_modules::signals::pinned(doc, &p).is_some() {
                    "take scope off the panel"
                } else {
                    "pin scope to the panel"
                };
                (ctx::item(label, "", Act::PinScope), p)
            });
            let item = match l.hit(pt) {
                PatchHit::In(m, key) | PatchHit::Out(m, key) => Some((m, key)),
                _ => None,
            };
            if let Some((module, key)) = item
                && let Some(g) = doc.group_of(module)
            {
                let shown = g.ports.iter().any(|(m, k)| *m == module && k == key);
                let label = if shown { "hide port from group card" } else { "show port on group card" };
                let mut rows = vec![ctx::item(label, "", Act::ToggleOnGroup)];
                rows.extend(pin.map(|(row, _)| row));
                self.open_menu(rows, Target::GroupItem { module, key, port: true }, pt);
                return;
            }
            if let Some((row, port)) = pin {
                // take a cable out: each one that ends here, or runs here
                let cables = match l.hit(pt) {
                    PatchHit::In(m, key) => {
                        let to = PortRef::new(m, key);
                        doc.cables.values().filter(|k| k.to == to).map(|k| k.id).collect()
                    }
                    _ => l.cables_at(doc, pt),
                };
                let mut rows = vec![row];
                rows.extend(cables.iter().enumerate().map(|(i, k)| {
                    let from = doc.cables.get(k).and_then(|k| doc.modules.get(&k.from.module));
                    let name = from.map_or("cable", |m| m.name.as_str());
                    ctx::item(format!("unplug {name}"), "", Act::Unplug(i as u32))
                }));
                return self.open_menu(rows, Target::Signal(port, cables), pt);
            }
        }
        // a knob in the patch: what modulates it, and a macro for it, or none
        if matches!(self.view, MainView::Grid(_))
            && let Some((m, key)) = self.grid_layout.as_ref().and_then(|l| l.moves_at(self.history.doc(), pt))
        {
            let doc = self.history.doc();
            let free = doc.modules.get(&m).is_some_and(|x| sat_modules::macros::free_slot(doc, x.zone).is_some());
            let row = if sat_modules::macros::bound(doc, m, key).is_some() {
                ctx::item("take off its macro", "", Act::Delete)
            } else if free {
                ctx::item("map to a macro", "", Act::Pick(0))
            } else {
                ctx::off("map to a macro", "16 mapped")
            };
            let mut rows = vec![row];
            if doc.modules.get(&m).is_some_and(|x| patch::mod_knobs(x).contains(&key)) {
                rows.insert(0, ctx::item("modulation\u{2026}", "", Act::Modulation));
            }
            if let Some(g) = doc.group_of(m).filter(|_| self.grid_layout.as_ref().is_some_and(|l| l.is_knob(m, key))) {
                let shown = g.knobs.iter().any(|(x, k)| *x == m && k == key);
                let label = if shown { "hide knob from group card" } else { "show knob on group card" };
                rows.push(ctx::item(label, "", Act::ToggleOnGroup));
            }
            let turns = self.plugin_knob_rows(m, key);
            if !turns.is_empty() {
                rows.push(ctx::Row::Line);
                rows.extend(turns);
            }
            return self.open_menu(rows, Target::Knob(m, key), pt);
        }
        // a module in the patch view: save it (or the picked ones, or the
        // whole patch) as a preset
        if matches!(self.view, MainView::Grid(_))
            && let Some(l) = self.grid_layout.as_ref()
            && let Some(id) = l.cards.iter().find(|c| c.rect.contains(l.to_world(pt))).map(|c| c.module)
        {
            let track = l.track;
            let doc = self.history.doc();
            let group = doc.group_of(id);
            // a group's card saves the group
            if let Some(g) = group.filter(|g| !g.open) {
                self.grid.picked = g.members.iter().copied().collect();
            }
            let n = if self.grid.picked.contains(&id) { self.grid.picked.len() } else { 1 };
            let label = if n > 1 { format!("save {n} modules as preset") } else { "save as preset".to_string() };
            let mut rows = vec![
                ctx::item(label, "", Act::SavePreset),
                ctx::item("save patch as preset", "", Act::SavePatchPreset),
            ];
            let moves =
                |m: &sat_doc::Module| sat_modules::ports(&m.kind).iter().any(|p| !p.input && p.kind == PortKind::Mod);
            if doc.modules.get(&id).is_some_and(moves) {
                rows.insert(0, ctx::item("what it moves\u{2026}", "", Act::Modulation));
            }
            match group {
                Some(g) => {
                    rows.push(ctx::item(if g.open { "close group" } else { "open group" }, "", Act::ToggleGroup));
                    rows.push(ctx::item("ungroup", "", Act::Ungroup));
                }
                None if n > 1 && self.grid.picked.iter().all(|m| doc.group_of(*m).is_none()) => {
                    rows.push(ctx::item(format!("group {n} modules"), "ctrl g", Act::Group));
                }
                None => {}
            }
            self.open_menu(rows, Target::PatchModule(id, track), pt);
            return;
        }
        if self.view != MainView::Arrange || !self.shell.is_some_and(|sl| sl.arrange.contains(pt)) {
            return;
        }
        let Some(layout) = self.layout.clone() else { return };
        self.panel_focus = false;
        let doc = self.history.doc().clone();
        let has_clip = !self.clipboard.items.is_empty();
        let paste = || if has_clip { ctx::item("paste", "ctrl v", Act::Paste) } else { ctx::off("paste", "ctrl v") };
        let hit = layout.hit_with(Some(&doc), pt);
        let module_row = layout.row_at(pt.y).is_some_and(|r| matches!(r.kind, RowKind::Module(_)));
        if module_row && !matches!(hit, Hit::Session(_) | Hit::Ruler(_)) {
            if let Some((rows, target)) = self.block_menu(hit, &layout) {
                self.open_menu(rows, target, pt);
            }
            return;
        }
        let (rows, target) = match hit {
            Hit::Clip { placement, clip } | Hit::ClipEdge { placement, clip, .. } => {
                if !self.arrange.selection.contains(&placement) {
                    self.arrange.selection = [placement].into();
                }
                self.arrange.time_sel = None;
                self.arrange.selected_section = None;
                self.select_clip(clip);
                let shared = !sat_ui::links::unique_placements(&doc, &self.arrange.selection).is_empty();
                let rows = vec![
                    ctx::item("split at playhead", "ctrl e", Act::Split),
                    ctx::item("duplicate", "ctrl d", Act::Duplicate),
                    ctx::item("duplicate linked", "alt d", Act::DuplicateLinked),
                    if shared { ctx::item("make unique", "", Act::MakeUnique) } else { ctx::off("make unique", "") },
                    ctx::item("consolidate", "ctrl j", Act::Consolidate),
                    ctx::item("loop selection", "ctrl l", Act::LoopSelection),
                    ctx::Row::Line,
                    ctx::item("copy", "ctrl c", Act::Copy),
                    ctx::item("cut", "ctrl x", Act::Cut),
                    paste(),
                    ctx::item("delete", "del", Act::Delete),
                    ctx::Row::Line,
                    ctx::item("rename", "ctrl r", Act::RenameClip),
                    ctx::item("colour", "", Act::ColorClip),
                    ctx::item("loop region on / off", "", Act::ToggleClipLoop),
                    ctx::item("region settings", "", Act::ClipSettings),
                    ctx::item("edit in the patch", "double-click", Act::OpenClip),
                    if doc.clips.get(&clip).is_some_and(|c| c.audio.is_some()) {
                        ctx::item("audio to midi…", "", Act::ClipToMidi)
                    } else {
                        ctx::item("export as midi…", "", Act::ClipMidi)
                    },
                ];
                (rows, Target::Clips)
            }
            Hit::Lane(t, at) => {
                let in_range = self
                    .arrange
                    .time_sel
                    .as_ref()
                    .is_some_and(|r| r.is_range() && at >= r.start && at <= r.end && r.tracks.contains(&t));
                let is_track = doc.tracks.get(&t).is_some_and(|x| x.kind == TrackKind::Track);
                if !in_range {
                    let anchor = self.snap_tick(at);
                    self.arrange.selection.clear();
                    self.arrange.time_sel =
                        Some(TimeSel { start: anchor, end: anchor, tracks: layout.tracks_between(&doc, pt.y, pt.y) });
                }
                if is_track {
                    self.focus_track(t);
                }
                self.track_focus = false;
                let time =
                    |label, hint, act| if in_range { ctx::item(label, hint, act) } else { ctx::off(label, hint) };
                let rows = vec![
                    paste(),
                    if is_track {
                        ctx::item("new region here", "double-click", Act::NewClip)
                    } else {
                        ctx::off("new region here", "")
                    },
                    time("consolidate", "ctrl j", Act::Consolidate),
                    ctx::Row::Line,
                    time("insert time", "ctrl i", Act::InsertTime),
                    time("delete time", "ctrl shift del", Act::DeleteTime),
                    time("duplicate time", "ctrl shift d", Act::DuplicateTime),
                    time("loop selection", "ctrl l", Act::LoopSelection),
                    ctx::Row::Line,
                    ctx::item("add a section here", "", Act::AddSection),
                    ctx::item("select all regions", "ctrl a", Act::SelectAll),
                ];
                let range = self.arrange.time_sel.as_ref().filter(|_| in_range && is_track).map(|r| (r.start, r.end));
                if let Some((start, end)) = range {
                    let mut rows = rows;
                    rows.insert(8, time("automation to launcher clips", "", Act::AutomationClip));
                    return self.open_menu(rows, Target::Capture { track: t, start, end, scene: None }, pt);
                }
                (rows, Target::Lane(is_track.then_some(t), at))
            }
            Hit::Header(t)
            | Hit::AutoToggle(t)
            | Hit::Fold(t)
            | Hit::Mute(t)
            | Hit::Solo(t)
            | Hit::Arm(t)
            | Hit::Volume(t)
            | Hit::Pan(t) => {
                self.arrange.selection.clear();
                self.arrange.time_sel = None;
                self.focus_track(t);
                self.track_focus = true;
                let rows = header_menu(&doc, t);
                if doc.tracks[&t].kind == TrackKind::Track {
                    let mut rows = rows;
                    let (start, end) = loop_or_song(&doc);
                    rows.insert(14, ctx::item("automation to launcher clips", "loop", Act::AutomationClip));
                    // the header's other acts still go to the header
                    self.capture_target = Some(Target::Capture { track: t, start, end, scene: None });
                    return self.open_menu(rows, Target::Header(t), pt);
                }
                (rows, Target::Header(t))
            }
            Hit::Section { id, .. } => {
                self.arrange.selected_section = Some(id);
                self.arrange.selection.clear();
                self.arrange.time_sel = None;
                let rows = vec![
                    ctx::item("rename", "ctrl r", Act::RenameSection),
                    ctx::item("colour", "", Act::ColorSection),
                    ctx::Row::Line,
                    ctx::item("duplicate with its music", "ctrl d", Act::DuplicateSection),
                    ctx::item("delete with its music", "del", Act::DeleteSection),
                    ctx::item("remove the marker only", "alt del", Act::RemoveMarker),
                    ctx::item("loop it", "ctrl l", Act::LoopSection),
                ];
                (rows, Target::Section(id))
            }
            Hit::AutoPoint { lane, index } => {
                let mut which = self.picked(lane);
                if !which.contains(&index) {
                    which = vec![index];
                    self.arrange.auto_sel = Some((lane, which.clone()));
                }
                let n = which.len();
                let pl = if n > 1 { "s" } else { "" };
                let rows = vec![
                    ctx::Row::Heading(if n > 1 {
                        format!("{n} points: curve after each")
                    } else {
                        "curve to the next point".into()
                    }),
                    ctx::item("linear", "", Act::CurveLinear),
                    ctx::item("hold, then jump", "", Act::CurveHold),
                    ctx::item("bend up", "alt drag", Act::CurveUp),
                    ctx::item("bend down", "alt drag", Act::CurveDown),
                    ctx::Row::Line,
                    ctx::item(format!("delete point{pl}"), "del", Act::DeletePoints),
                    ctx::item("select all points", "", Act::SelectLanePoints),
                ];
                (rows, Target::Points(lane, which))
            }
            Hit::AutoLane { lane: Some(lane), tick, .. } => {
                let pts: Vec<Breakpoint> =
                    doc.lanes.get(&lane).map(|l| l.points.iter().copied().collect()).unwrap_or_default();
                let track = layout.autos.iter().find(|a| a.lane == Some(lane)).map(|a| a.track);
                if let Some(t) = track {
                    self.focus_track(t);
                }
                let mut rows = Vec::new();
                let target = match automation::segment_at(&pts, tick) {
                    Some(i) => {
                        rows.extend([
                            ctx::Row::Heading("this segment".into()),
                            ctx::item("linear", "", Act::CurveLinear),
                            ctx::item("hold, then jump", "", Act::CurveHold),
                            ctx::item("bend up", "alt drag", Act::CurveUp),
                            ctx::item("bend down", "alt drag", Act::CurveDown),
                            ctx::Row::Line,
                        ]);
                        Target::Points(lane, vec![i])
                    }
                    None => Target::AutoLane(lane),
                };
                let some = !pts.is_empty();
                let can = |b: bool, label: &str, hint, act| {
                    if b { ctx::item(label, hint, act) } else { ctx::off(label, hint) }
                };
                rows.extend([
                    can(some, "select all points", "shift drag", Act::SelectLanePoints),
                    can(some, "clear the lane", "", Act::ClearLane),
                    ctx::item("remove the lane", "", Act::RemoveLane),
                ]);
                // the time selection over it can become an automation clip
                if let Some(r) =
                    self.arrange.time_sel.clone().filter(|r| r.is_range() && r.start <= tick && tick < r.end)
                {
                    rows.insert(0, ctx::item("automation clip from the selection", "", Act::LaneClip));
                    rows.insert(1, ctx::Row::Line);
                    self.capture_target = Some(Target::LaneRange { lane, start: r.start, end: r.end, scene: None });
                }
                if track.is_some() {
                    rows.push(ctx::Row::Line);
                    rows.push(ctx::item("automate a parameter…", "+", Act::AddLane));
                }
                (rows, target)
            }
            Hit::SectionLane(at) | Hit::Ruler(at) | Hit::LoopStrip(_, at) => {
                (vec![ctx::item("add a section here", "", Act::AddSection)], Target::Lane(None, at))
            }
            Hit::Session(
                SessionHit::Launch(_, scene, clip)
                | SessionHit::LaneLaunch(_, scene, clip)
                | SessionHit::Select(scene, clip),
            ) => {
                self.select_clip(clip);
                let Some(k) = doc.clips.get(&clip).map(ColKey::of) else { return };
                (launcher::slot_menu(&doc, clip), Target::Slot(k, scene))
            }
            Hit::Session(SessionHit::LaneStop(lane, scene)) => {
                // an empty automation slot: a new clip, or the lane's loop as one
                let (start, end) = loop_or_song(&doc);
                let has = doc.lanes.get(&lane).is_some_and(|l| !l.points.is_empty());
                let rows = vec![
                    ctx::item("new automation clip", "double-click", Act::NewAutoClip),
                    if has {
                        ctx::item("the lane's loop as a clip", "", Act::LaneClip)
                    } else {
                        ctx::off("the lane's loop as a clip", "")
                    },
                ];
                (rows, Target::LaneRange { lane, start, end, scene: Some(scene) })
            }
            Hit::Session(SessionHit::Stop(t, _) | SessionHit::Record(t, _))
                if doc.tracks.get(&t).is_some_and(|x| x.kind == TrackKind::Track) =>
            {
                // an empty slot: an automation clip of the loop's automation
                let scene = layout.scene_heads.iter().find(|(_, h)| (h.x0..h.x1).contains(&pt.x)).map(|(s, _)| *s);
                let (start, end) = loop_or_song(&doc);
                let rows = vec![
                    ctx::item("new region", "double-click", Act::NewClip),
                    ctx::item("new automation clip", "from the loop", Act::AutomationClip),
                ];
                (rows, Target::Capture { track: t, start, end, scene })
            }
            _ => return,
        };
        self.open_menu(rows, target, pt);
    }

    /// Removes an automation lane, with the automation clips that sit in it.
    fn remove_lane(&mut self, id: LaneId) {
        let doc = self.history.doc();
        let Some(target) = doc.lanes.get(&id).map(|l| l.target.clone()) else { return };
        let mut ops: Vec<Op> = doc.auto_clips(&target).map(|c| Op::RemoveClip { id: c.id }).collect();
        ops.push(Op::RemoveLane { id });
        self.edit("remove lane", ops);
    }

    /// A menu that drops down from the button at `r`.
    fn menu_under(&mut self, rows: Vec<ctx::Row>, target: Target, r: Rect) {
        self.open_menu(rows, target, Point::new(r.x0, r.y1 + 2.0));
    }

    /// Presses a button of the song view's toolbar.
    fn press_tool(&mut self, t: SongTool, l: &ArrangeLayout) {
        let Some(r) = l.tools.iter().find(|(x, _)| *x == t).map(|(_, r)| *r) else { return };
        let pick = |on: bool, label: &str, n: usize| ctx::item(label, if on { "now" } else { "" }, Act::Pick(n as u16));
        let st = &mut self.arrange;
        let mid = (l.timeline.x0 + l.timeline.x1) / 2.0;
        match t {
            // one of the two always shows: hiding the last brings the other back
            SongTool::Launcher => {
                st.launcher = !st.launcher;
                st.timeline |= !st.launcher;
            }
            SongTool::Timeline => {
                st.timeline = !st.timeline;
                st.launcher |= !st.timeline;
            }
            SongTool::ZoomIn => st.zoom_at(1.5, mid, l.timeline.x0),
            SongTool::ZoomOut => st.zoom_at(1.0 / 1.5, mid, l.timeline.x0),
            SongTool::Fit => {
                st.reset_heights();
                let (start, end) = sat_ui::arrange::song_span(self.history.doc());
                st.zoom_to(start, end, l.timeline.width());
            }
            SongTool::Snap => {
                let now = st.snap;
                let rows = sat_ui::arrange::SNAPS.iter().enumerate();
                let rows = rows.map(|(i, s)| pick(*s == now, sat_ui::arrange::snap_label(*s), i)).collect();
                self.menu_under(rows, Target::Snap, r);
            }
            SongTool::Launch => {
                let now = self.history.doc().launch_quant;
                let rows = sat_doc::LaunchQuant::ALL.iter().enumerate();
                let rows = rows.map(|(i, q)| pick(*q == now, q.label(), i)).collect();
                self.menu_under(rows, Target::LaunchQuant, r);
            }
        }
    }

    /// The metres, under the top bar's metre: the one picked goes in where
    /// the playhead is, from the last change on.
    fn open_metre_menu(&mut self, r: Rect) {
        let at = self.playback.playhead();
        let now = self.history.doc().meter_map().unwrap_or_default().sig_at(at);
        let rows = sat_ui::song::METRES.iter().enumerate().map(|(i, (n, d))| {
            let hint = if (now.num, now.den) == (*n, *d) { "now" } else { "" };
            ctx::item(format!("{n}/{d}"), hint, Act::Pick(i as u16))
        });
        self.menu_under(rows.collect(), Target::Metre(at), r);
    }

    fn open_menu(&mut self, rows: Vec<ctx::Row>, target: Target, pt: Point) {
        let window = self.shell.map_or(Rect::ZERO, |sl| Rect::new(0.0, 0.0, sl.topbar.x1, sl.status.y1));
        self.context = Some((ContextMenu::new(rows, pt, window), target));
    }

    /// Makes an automation clip of `track`'s automation from `start` to
    /// `end` in the launcher, and selects it.
    fn capture_automation(&mut self, track: TrackId, start: Ticks, end: Ticks, scene: Option<sat_doc::SceneId>) {
        let doc = self.history.doc();
        let Some((id, ops)) = arrange_edit::automation_clip_ops(doc, track, start, end, scene) else { return };
        self.edit("automation clip", ops);
        self.select_clip(id);
    }

    /// Runs `key` as if pressed with `mods` held.
    fn press_key(&mut self, mods: ModifiersState, key: Key) {
        let held = std::mem::replace(&mut self.mods, mods);
        self.key(&key);
        self.mods = held;
    }

    /// Does what a right-click menu row says, on what the menu was opened on.
    fn run_act(&mut self, act: Act, target: Target) {
        let capture = self.capture_target.take();
        match (act, &target) {
            (act, Target::Slot(k, scene)) => return self.slot_act(act, k.clone(), *scene),
            (Act::RemoveFolder, Target::Folder(path)) => return self.remove_folder(path),
            (Act::FindPlugins, _) => return self.find_plugins(),
            (Act::TurnLast, Target::Knob(m, key)) => return self.turn_last(*m, key),
            (Act::TurnOther, Target::Knob(m, key)) => return self.open_turns(*m, key, None),
            (Act::Pick(i), Target::TurnGroup(m, key, groups)) => {
                let group = groups.get(i as usize).cloned();
                return self.open_turns(*m, key, group.as_deref());
            }
            (Act::Pick(i), Target::Turn(m, key, params)) => {
                if let Some(p) = params.get(i as usize) {
                    self.turn(*m, key, p.clone());
                }
                return;
            }
            (act, Target::QuickAdd(_) | Target::QuickMacro(_) | Target::QuickCard(..)) => {
                return self.quick_act(act, &target);
            }
            (Act::PinScope, Target::Signal(p, _)) => return self.toggle_pin(p),
            (Act::Unplug(i), Target::Signal(_, cables)) => {
                if let Some(id) = cables.get(i as usize).copied() {
                    self.edit("unplug", vec![Op::Disconnect { id }]);
                }
                return;
            }
            (Act::PinScope, Target::GroupItem { module, key, .. }) => {
                let out = PortRef::new(*module, *key);
                let port = sat_modules::signals::into(self.history.doc(), *module, key).unwrap_or(out);
                return self.toggle_pin(&port);
            }
            (Act::Pick(i), Target::Look(of, part)) => return self.set_look(*of, *part, i as u8),
            (Act::Pick(i), Target::Places(v)) => {
                if let Some(p) = v.get(i as usize).copied() {
                    self.go_to_place(p);
                }
                return;
            }
            (Act::Modulation, Target::Knob(m, key)) => {
                return self.open_pop(Pop::Mods(Focus::Knob(*m, key)), self.cursor);
            }
            (Act::Modulation, Target::PatchModule(m, _)) => {
                return self.open_pop(Pop::Mods(Focus::Source(*m)), self.cursor);
            }
            (act @ (Act::Pick(_) | Act::Delete), Target::Knob(m, key)) => return self.knob_act(act, *m, key),
            (Act::Pick(n), Target::BlockRow(m, t)) => return self.block_act(n, *m, *t),
            (Act::Pick(n), Target::Snap) => {
                if let Some(s) = sat_ui::arrange::SNAPS.get(n as usize) {
                    self.arrange.snap = *s;
                }
                return;
            }
            (Act::Pick(n), Target::LaunchQuant) => {
                if let Some(quant) = sat_doc::LaunchQuant::ALL.get(n as usize) {
                    self.edit("launch quantization", vec![Op::SetLaunchQuant { quant: *quant }]);
                }
                return;
            }
            (Act::Pick(n), Target::Metre(at)) => {
                if let Some((num, den)) = sat_ui::song::METRES.get(n as usize) {
                    let sig = sat_doc::sat_time::TimeSig { num: *num, den: *den };
                    let op = sat_ui::song::set_metre(self.history.doc(), *at, sig);
                    self.edit("metre", vec![op]);
                }
                return;
            }
            (act, Target::NewTrack) => {
                let near = self.arrange.selected_track;
                return match act {
                    Act::Pick(n) => self.add_ready(n as usize),
                    Act::AddTrack => self.add_track_after(TrackKind::Track, near),
                    Act::AddGroup => self.add_track_after(TrackKind::Group, near),
                    Act::AddReturn => self.add_track(TrackKind::Return),
                    Act::AddVca => self.add_track(TrackKind::Vca),
                    _ => {}
                };
            }
            (Act::Pick(n), Target::ClipLaunch(clip, list)) => return self.pick_launch(*clip, *list, n as usize),
            _ => {}
        }
        if act == Act::NewAutoClip
            && let Target::LaneRange { lane, scene: Some(scene), .. } = target
        {
            if let Some(t) = self.history.doc().lanes.get(&lane).map(|l| l.target.clone()) {
                self.new_auto_clip(t, scene, Vec::new(), Ticks::quarters(16));
            }
            return;
        }
        if act == Act::LaneClip {
            let target = if matches!(target, Target::LaneRange { .. }) { Some(target) } else { capture };
            let Some(Target::LaneRange { lane, start, end, scene }) = target else { return };
            let doc = self.history.doc();
            match scene {
                Some(scene) => {
                    let Some(l) = doc.lanes.get(&lane) else { return };
                    let pts: Vec<Breakpoint> = l.points.iter().copied().collect();
                    let cut = arrange_edit::cut_points(&pts, start, end);
                    let t = l.target.clone();
                    self.new_auto_clip(t, scene, cut, end - start);
                }
                None => {
                    let Some((id, pid, ops)) = arrange_edit::lane_to_clip_ops(doc, lane, start, end) else { return };
                    self.edit("automation clip", ops);
                    self.select_clip(id);
                    self.arrange.selection = [pid].into();
                    self.arrange.time_sel = None;
                }
            }
            return;
        }
        if let (Act::NewClip, Target::Capture { track, scene, .. }) = (act, &target) {
            return self.new_slot_clip(*track, *scene);
        }
        if act == Act::AutomationClip {
            let target = if matches!(target, Target::Capture { .. }) { Some(target) } else { capture };
            if let Some(Target::Capture { track, start, end, scene }) = target {
                self.capture_automation(track, start, end, scene);
            }
            return;
        }
        let ctrl = ModifiersState::CONTROL;
        let ch = |c: &str| Key::Character(c.into());
        let doc = self.history.doc().clone();
        let clips: Vec<sat_doc::ClipId> = self
            .arrange
            .selection
            .iter()
            .filter_map(|p| doc.placements.get(p).map(|p| p.clip))
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        match act {
            Act::Split => self.press_key(ctrl, ch("e")),
            Act::Duplicate | Act::DuplicateSection => self.press_key(ctrl, ch("d")),
            Act::DuplicateLinked => self.press_key(ModifiersState::ALT, ch("d")),
            Act::MakeUnique => {
                let ops = sat_ui::links::unique_placements(&doc, &self.arrange.selection);
                self.edit("make unique", ops);
                let first = self.arrange.selection.first().and_then(|p| self.history.doc().placements.get(p));
                if let Some(c) = first.map(|p| p.clip) {
                    self.select_clip(c);
                }
            }
            Act::Copy => self.press_key(ctrl, ch("c")),
            Act::Cut => self.press_key(ctrl, ch("x")),
            Act::Paste => self.press_key(ctrl, ch("v")),
            Act::SelectAll => self.press_key(ctrl, ch("a")),
            Act::LoopSelection | Act::LoopSection => self.press_key(ctrl, ch("l")),
            Act::Delete | Act::DeleteSection => self.press_key(ModifiersState::empty(), Key::Named(NamedKey::Delete)),
            Act::RemoveMarker => self.press_key(ModifiersState::ALT, Key::Named(NamedKey::Delete)),
            Act::InsertTime => self.press_key(ctrl, ch("i")),
            Act::DeleteTime => self.press_key(ctrl | ModifiersState::SHIFT, Key::Named(NamedKey::Delete)),
            Act::DuplicateTime => self.press_key(ctrl | ModifiersState::SHIFT, ch("d")),
            Act::Consolidate => self.press_key(ctrl, ch("j")),
            Act::ToggleClipLoop => {
                let ops = clips
                    .iter()
                    .filter_map(|c| doc.clips.get(c))
                    .map(|c| Op::UpdateClip {
                        id: c.id,
                        props: sat_doc::ClipProps { looped: Some(!c.looped), ..Default::default() },
                    })
                    .collect();
                self.edit("loop region", ops);
            }
            Act::ColorClip => {
                let ops = clips
                    .iter()
                    .filter_map(|c| doc.clips.get(c))
                    .map(|c| Op::UpdateClip {
                        id: c.id,
                        props: sat_doc::ClipProps {
                            color: Some(sat_ui::tracks::next_color(c.color)),
                            ..Default::default()
                        },
                    })
                    .collect();
                self.edit("region colour", ops);
            }
            Act::RenameClip => {
                if let Some(c) = self.arrange.selected_clip {
                    self.start_rename(Rename::Clip(c));
                }
            }
            Act::OpenClip => self.open_editor(),
            Act::ClipSettings => self.open_clip_settings(self.cursor),
            Act::NewClip => {
                if let Target::Lane(Some(t), at) = target {
                    self.draw_clip(t, at);
                }
            }
            Act::AddSection => {
                let at = match target {
                    Target::Lane(_, at) => at,
                    _ => self.playback.playhead(),
                };
                let (at, bar) = sat_ui::song::bar_at(&doc, at.max(Ticks::ZERO));
                match sat_ui::song::add_section(&doc, at, Ticks(bar.0 * 8)) {
                    Some((id, ops)) => {
                        self.edit("add section", ops);
                        self.arrange.selected_section = Some(id);
                        self.start_rename(Rename::Section(id));
                    }
                    None => self.say("a section is already there".into()),
                }
            }
            Act::RenameSection => {
                if let Target::Section(id) = target {
                    self.start_rename(Rename::Section(id));
                }
            }
            Act::ColorSection => {
                if let Target::Section(id) = target {
                    let sections = doc
                        .sections
                        .iter()
                        .map(|s| {
                            if s.id == id {
                                sat_doc::Section { color: sat_ui::tracks::next_color(s.color), ..s.clone() }
                            } else {
                                s.clone()
                            }
                        })
                        .collect();
                    self.edit("section colour", vec![Op::SetSections { sections }]);
                }
            }
            Act::SavePreset => {
                if let Target::PatchModule(id, _) = target {
                    let ids = if self.grid.picked.contains(&id) { self.grid.picked.clone() } else { vec![id] };
                    self.name_preset(ids);
                }
            }
            Act::Group => self.group_picked(),
            Act::ToggleOnGroup => {
                let item = match target {
                    Target::GroupItem { module, key, port } => Some((module, key, port)),
                    Target::Knob(module, key) => Some((module, key, false)),
                    _ => None,
                };
                if let Some((module, key, port)) = item
                    && let Some(mut g) = doc.group_of(module).cloned()
                {
                    let list = if port { &mut g.ports } else { &mut g.knobs };
                    match list.iter().position(|(m, k)| *m == module && k == key) {
                        Some(i) => {
                            list.remove(i);
                        }
                        None => list.push_back((module, key.to_string())),
                    }
                    let label = if port { "group port" } else { "group knob" };
                    self.edit(label, vec![Op::SetGroup { id: g.id, group: Some(g) }]);
                }
            }
            Act::ToggleGroup => {
                if let Target::PatchModule(id, _) = target
                    && let Some(g) = doc.group_of(id)
                {
                    self.toggle_group(g.id);
                }
            }
            Act::Ungroup => {
                if let Target::PatchModule(id, _) = target
                    && let Some(g) = doc.group_of(id)
                {
                    self.edit("ungroup", vec![Op::SetGroup { id: g.id, group: None }]);
                }
            }
            Act::SavePatchPreset => {
                if let Target::PatchModule(_, track) = target {
                    self.name_preset(sat_modules::preset::track_modules(&doc, track));
                }
            }
            Act::NewProject => self.new_project(),
            Act::OpenProject => self.open(),
            Act::Recover if matches!(target, Target::Take(_)) => {
                if let Target::Take(cut) = target {
                    self.take_back(&cut);
                }
            }
            Act::Pick(_) if matches!(target, Target::Take(_)) => {
                if let Target::Take(cut) = target {
                    let at = cut.set_aside();
                    self.say(format!("the recording is in {}", at.display()));
                }
            }
            Act::Pick(_) if matches!(target, Target::Unsaved(_)) => self.offer_take(),
            Act::Recover => {
                let dir = match target {
                    Target::Unsaved(dir) => Some(dir),
                    _ => recover::found(self.project.kept().as_deref()).into_iter().next().map(|f| f.dir),
                };
                if let Some(dir) = dir {
                    self.open_unsaved(&dir);
                    self.offer_take();
                }
            }
            Act::SaveProject => self.save(false),
            Act::SaveAs => self.save(true),
            Act::ExportSong => self.export(export::Span::Song),
            Act::ExportLoop => self.export(export::Span::Loop),
            Act::ExportStems => self.export_stems(sat_compile::Stems::Groups),
            Act::ExportTracks => self.export_stems(sat_compile::Stems::Tracks),
            Act::ExportMidi => self.export_midi(None),
            Act::Import => self.import(),
            Act::ClipMidi => self.export_midi(self.arrange.selected_clip),
            Act::ClipToMidi => {
                if let Some(clip) = self.arrange.selected_clip {
                    self.open_audio_menu(clip, sat_ui::audio_edit::AudioTool::Midi, self.cursor);
                }
            }
            Act::Pick(n) if matches!(target, Target::File(_)) => {
                if let Target::File(list) = target
                    && let Some(p) = list.get(n as usize)
                {
                    self.open_path(p);
                }
            }
            Act::Pick(n) if matches!(target, Target::WarpMode(_)) => {
                if let Target::WarpMode(clip) = target
                    && let Some(mode) = sat_doc::WarpMode::ALL.get(n as usize)
                    && let Some(a) = sat_ui::audio_edit::with_mode(&doc, clip, *mode)
                {
                    self.edit("warp mode", vec![Op::SetClipAudio { clip, audio: Some(a) }]);
                }
            }
            Act::Pick(n) if matches!(target, Target::ToMidi(_)) => {
                if let Target::ToMidi(clip) = target {
                    self.audio_to_midi(clip, n as usize);
                }
            }
            Act::Pick(n) if matches!(target, Target::Choice(..)) => {
                if let Target::Choice(module, key) = target {
                    let target = ParamTarget::Module { module, param: key.into() };
                    self.edit("choose", vec![Op::SetValue { target, value: n as f32 }]);
                }
            }
            Act::Pick(n) if matches!(target, Target::Progression(..)) => {
                let Target::Progression(module, clip) = target else { return };
                let Some(len) = self.history.doc().clips.get(&clip).map(|c| c.length) else { return };
                let v = sat_modules::chords::lay_out(sat_modules::chords::preset(n as usize), len);
                self.chords.selected = None;
                let op = sat_modules::chords::write(module, clip, v.into_iter().collect());
                self.edit("progression", vec![op]);
            }
            Act::Pick(n) if matches!(target, Target::Groove(_)) => {
                if let Target::Groove(place) = target {
                    self.set_groove(place, n as usize);
                }
            }
            Act::Pick(n) if matches!(target, Target::ScaleRoot(_) | Target::ScaleName(_)) => {
                let (Target::ScaleRoot(place) | Target::ScaleName(place)) = target else { return };
                let Some(key) = place.key(self.history.doc()) else { return };
                let key = match target {
                    Target::ScaleRoot(_) => sat_doc::Key { root: n as u8, ..key },
                    _ => sat_doc::Key { scale: n as u8, ..key },
                };
                self.edit("scale", place.put_key(self.history.doc(), key));
            }
            Act::Pick(n) if matches!(target, Target::ModSource { .. }) => {
                if let Target::ModSource { zone, module, knob, sources } = target
                    && let Some(src) = sources.get(n as usize)
                {
                    match (module, knob) {
                        (Some(m), Some(k)) => {
                            if !self.history.doc().routes_to(m, k).any(|r| r.from == *src) {
                                let id = ModRouteId::new();
                                let route = ModRoute::new(id, zone, src.clone(), m, k, patch::DEFAULT_DEPTH);
                                self.edit("modulate", vec![Op::SetModRoute { id, route: Some(route) }]);
                            }
                        }
                        _ => self.pick_mod_knob(zone, module, src.clone()),
                    }
                }
            }
            Act::Pick(n) if matches!(target, Target::ModKnob { .. }) => {
                if let Target::ModKnob { zone, source, knobs } = target
                    && let Some((module, key)) = knobs.get(n as usize).copied()
                {
                    let doc = self.history.doc();
                    if !doc.routes_to(module, key).any(|r| r.from == source) {
                        let id = ModRouteId::new();
                        let zone = sat_modules::route_zone(doc, &source, module).unwrap_or(zone);
                        let route = ModRoute::new(id, zone, source, module, key, patch::DEFAULT_DEPTH);
                        self.edit("modulate", vec![Op::SetModRoute { id, route: Some(route) }]);
                    }
                    self.grid.knob = Some((module, key));
                }
            }
            Act::Pick(n) if matches!(target, Target::Via(..)) => {
                if let Target::Via(id, outs) = target
                    && let Some(r) = self.history.doc().mod_routes.get(&id)
                {
                    let via = if n == 0 { None } else { outs.get(n as usize - 1).cloned() };
                    if r.via != via {
                        let r = ModRoute { via, ..r.clone() };
                        self.edit("modulation via", vec![Op::SetModRoute { id, route: Some(r) }]);
                    }
                }
            }
            Act::Pick(n) if matches!(target, Target::Vca(..)) => {
                let Target::Vca(t, vcas) = target else { return };
                match (n as usize).checked_sub(1) {
                    None => self.edit("take off its vca", vec![Op::SetVca { id: t, vca: None }]),
                    Some(i) => match vcas.get(i) {
                        Some(v) => self.edit("put on a vca", vec![Op::SetVca { id: t, vca: Some(*v) }]),
                        None => {
                            self.add_track_with(TrackKind::Vca, None, |_, v| vec![Op::SetVca { id: t, vca: Some(v) }])
                        }
                    },
                }
            }
            Act::Pick(n) => {
                if let Target::Lanes(t, picks) = target {
                    match picks.get(n as usize).cloned() {
                        Some(LanePick::Add(x)) => self.add_lane_for(t, x),
                        Some(LanePick::Module(m)) => self.open_lane_picker(t, Some(m)),
                        None => {}
                    }
                }
            }
            Act::CurveLinear | Act::CurveHold | Act::CurveUp | Act::CurveDown | Act::DeletePoints => {
                let Target::Points(lane, which) = target else { return };
                let Some(l) = doc.lanes.get(&lane) else { return };
                let pts: Vec<Breakpoint> = l.points.iter().copied().collect();
                let (label, after, sel) = match act {
                    Act::DeletePoints => ("delete points", automation::remove_all(&pts, &which), Vec::new()),
                    _ => {
                        let curve = match act {
                            Act::CurveHold => Curve::Hold,
                            Act::CurveUp => Curve::Bend(-0.5),
                            Act::CurveDown => Curve::Bend(0.5),
                            _ => Curve::Linear,
                        };
                        // a bend bows the same way whichever way the segment runs
                        let after: Vec<Breakpoint> = which.iter().fold(pts.clone(), |v, &i| {
                            let rising = pts.get(i + 1).is_some_and(|n| n.value >= pts[i].value);
                            let c = match curve {
                                Curve::Bend(k) if !rising => Curve::Bend(-k),
                                c => c,
                            };
                            automation::set_curve(&v, &[i], c)
                        });
                        ("curve", after, which.clone())
                    }
                };
                self.set_points(label, lane, after, sel);
            }
            Act::SelectLanePoints => {
                let lane = match target {
                    Target::AutoLane(l) | Target::Points(l, _) => l,
                    _ => return,
                };
                let n = doc.lanes.get(&lane).map_or(0, |l| l.points.len());
                self.arrange.auto_sel = (n > 0).then(|| (lane, (0..n).collect()));
            }
            Act::ClearLane => {
                if let Target::AutoLane(lane) | Target::Points(lane, _) = target {
                    self.set_points("clear lane", lane, Vec::new(), Vec::new());
                }
            }
            Act::AddLane if matches!(target, Target::AutoLane(_) | Target::Points(..)) => {
                let (Target::AutoLane(lane) | Target::Points(lane, _)) = target else { return };
                let t =
                    self.layout.as_ref().and_then(|l| l.autos.iter().find(|a| a.lane == Some(lane)).map(|a| a.track));
                if let Some(t) = t {
                    self.open_lane_picker(t, None);
                }
            }
            Act::AddLane | Act::SendPre | Act::RemoveSend if matches!(target, Target::Send(..)) => {
                let Target::Send(track, ret) = target else { return };
                let send = doc.tracks.get(&track).and_then(|t| t.sends.iter().find(|s| s.target == ret));
                match (act, send) {
                    (Act::AddLane, _) => {
                        self.add_lane_for(track, ParamTarget::SendLevel { track, target: ret });
                        self.go(MainView::Arrange);
                    }
                    (Act::SendPre, Some(s)) => {
                        let pre_fader = !s.pre_fader;
                        self.edit("send pre / post", vec![Op::SetSendPre { track, target: ret, pre_fader }]);
                    }
                    (Act::RemoveSend, Some(_)) => {
                        self.edit("remove send", vec![Op::RemoveSend { track, target: ret }]);
                    }
                    _ => {}
                }
            }
            Act::RemoveLane => {
                if let Target::AutoLane(lane) | Target::Points(lane, _) = target {
                    self.arrange.auto_sel = None;
                    self.remove_lane(lane);
                }
            }
            _ => {
                let Target::Header(t) = target else { return };
                self.track_act(act, t);
            }
        }
    }

    /// A track header's menu row, for track `t`.
    fn track_act(&mut self, act: Act, t: TrackId) {
        let doc = self.history.doc().clone();
        let Some(tr) = doc.tracks.get(&t) else { return };
        match act {
            Act::RenameTrack => self.start_rename(Rename::Track(t)),
            Act::ColorTrack => self
                .edit("track colour", vec![Op::SetTrackColor { id: t, color: sat_ui::tracks::next_color(tr.color) }]),
            Act::DuplicateTrack => {
                if let Some((id, ops)) = sat_ui::tracks::duplicate_track(&doc, t) {
                    self.edit("duplicate track", ops);
                    self.focus_track(id);
                    self.track_focus = true;
                }
            }
            Act::DeleteTrack => self.delete_track(t),
            Act::AddTrack => self.add_track_after(TrackKind::Track, Some(t)),
            Act::AddGroup => self.add_track_after(TrackKind::Group, Some(t)),
            Act::AddReturn => self.add_track(TrackKind::Return),
            Act::AddVca => self.add_track(TrackKind::Vca),
            Act::AssignVca => {
                let (rows, vcas) = vca_menu(&doc, t);
                self.open_menu(rows, Target::Vca(t, vcas), self.cursor);
            }
            Act::MoveUp | Act::MoveDown => {
                if let Some(op) = sat_ui::tracks::move_by(&doc, t, act == Act::MoveDown) {
                    self.edit("move track", vec![op]);
                }
            }
            Act::Automation => self.toggle_lanes(t),
            Act::AddLane => self.open_lane_picker(t, None),
            Act::Freeze => self.toggle_freeze(t),
            Act::OpenTrack => self.open_track(t),
            _ => {}
        }
    }

    /// `t` on the arrange snap (a sixteenth when snap is off, none with Alt).
    fn snap_tick(&self, t: Ticks) -> Ticks {
        let snap = if self.mods.alt_key() { None } else { Some(self.arrange.snap.unwrap_or(Ticks::sixteenths(1))) };
        sat_ui::song::snap_round(self.history.doc(), t, snap).max(Ticks::ZERO)
    }

    /// Draws the time selection to the pointer, selecting the clips in it.
    fn sel_drag_to(&mut self) {
        let Some(d) = self.sel_drag else { return };
        let Some(l) = self.layout.as_ref() else { return };
        let doc = self.history.doc();
        let t = self.snap_tick(l.tick_at(self.cursor.x));
        let (start, end) = if t < d.anchor { (t, d.anchor) } else { (d.anchor, t) };
        let tracks = l.tracks_between(doc, d.y, self.cursor.y.clamp(l.timeline.y0, l.timeline.y1 - 1.0));
        let inside: Vec<PlacementId> =
            arrange_edit::placements_in(doc, &tracks, start, end).into_iter().map(|p| p.id).collect();
        if !d.add {
            self.arrange.selection.clear();
        }
        self.arrange.selection.extend(inside);
        self.arrange.time_sel = Some(TimeSel { start, end, tracks });
    }

    /// Where a dragged section would land.
    fn section_target(&self, d: SectionDrag) -> Option<Ticks> {
        let t = self.layout.as_ref()?.tick_at(self.cursor.x);
        sat_ui::song::landing(self.history.doc(), t, Some(d.id))
    }

    /// Drags a section: its right edge resizes the marker; its body shows
    /// where it would land.
    fn section_drag_to(&mut self) {
        let Some(d) = self.section_drag else { return };
        if (self.cursor - d.press).hypot() < 3.0 {
            return;
        }
        if d.edge {
            let Some(l) = self.layout.as_ref() else { return };
            let end = self.snap_tick(l.tick_at(self.cursor.x));
            if let Some(ops) = sat_ui::song::resize_section(self.history.doc(), d.id, end) {
                let doc = self.history.doc();
                if doc.sections.iter().any(|s| s.id == d.id && s.end() != end) {
                    self.edit("resize section", ops);
                }
            }
            return;
        }
        self.arrange.section_drop = self.section_target(d);
    }

    /// Drops a dragged section: its music moves where it was dropped.
    fn end_section_drag(&mut self, d: SectionDrag) {
        if d.edge {
            self.history.end_gesture();
            return;
        }
        let Some(to) = self.arrange.section_drop.take() else { return };
        if let Some(ops) = sat_ui::song::move_section(self.history.doc(), d.id, to) {
            self.edit("move section", ops);
        }
    }

    /// Starts typing a new name for a section, track or clip.
    fn start_rename(&mut self, what: Rename) {
        let doc = self.history.doc();
        let name = match what {
            Rename::Section(id) => doc.sections.iter().find(|s| s.id == id).map(|s| s.name.clone()),
            Rename::Track(t) => doc.tracks.get(&t).map(|t| t.name.clone()),
            Rename::Clip(c) => doc.clips.get(&c).map(|c| c.name.clone()),
            Rename::Setting(sort, n) => {
                sat_modules::shared::named(doc, sort).into_iter().find(|(s, _)| *s == n).map(|(_, name)| name)
            }
        };
        self.arrange.renaming = name.map(|n| (what, n));
        // the typing goes to the name
        self.browser.typing = false;
        self.browser.focus = false;
    }

    /// Starts renaming what is selected: in the patch its region (or its
    /// track, with none), in the song a track clicked last, a section, a
    /// region, else the selected track.
    fn rename_selected(&mut self) {
        if self.dock.zoom == Some(Zoom::Panel) {
            // names are typed where the main view shows them
            self.dock.zoom = None;
        }
        let doc = self.history.doc();
        let a = &self.arrange;
        let track = a
            .selected_track
            .filter(|t| doc.tracks.get(t).is_some_and(|t| t.kind != TrackKind::Master))
            .map(Rename::Track);
        let clip = a.selected_clip.map(Rename::Clip);
        let what = if let (true, Some(l)) = (self.in_patch(), &self.grid_layout) {
            patch::shown_clip(doc, l.track, a.selected_clip).map_or(Rename::Track(l.track), Rename::Clip)
        } else {
            let region = clip.filter(|_| self.slot_focus.is_some() || !a.selection.is_empty());
            let section = a.selected_section.map(Rename::Section);
            let of_track = track.filter(|_| self.track_focus);
            let Some(what) = of_track.or(section).or(region).or(track) else { return };
            what
        };
        self.start_rename(what);
    }

    /// Ends renaming, keeping the typed name (an empty one is ignored).
    fn commit_rename(&mut self) {
        let Some((what, name)) = self.arrange.renaming.take() else { return };
        let name = name.trim().to_string();
        if name.is_empty() {
            return;
        }
        let doc = self.history.doc();
        let ops = match what {
            Rename::Section(id) => sat_ui::song::rename_section(doc, id, &name),
            Rename::Track(id) => Some(vec![Op::RenameTrack { id, name }]),
            Rename::Setting(sort, n) => sat_modules::shared::rename(doc, sort, n, name).map(|op| vec![op]),
            Rename::Clip(id) => {
                Some(vec![Op::UpdateClip { id, props: sat_doc::ClipProps { name: Some(name), ..Default::default() } }])
            }
        };
        if let Some(ops) = ops {
            self.edit("rename", ops);
        }
    }

    /// Keys while a preset is being named: type, Backspace, Enter saves,
    /// Esc cancels.
    fn preset_key(&mut self, key: &Key) -> bool {
        let Some(text) = self.grid.naming.as_mut() else { return false };
        match key {
            Key::Named(NamedKey::Enter) => self.save_preset(),
            Key::Named(NamedKey::Escape) => self.grid.naming = None,
            Key::Named(NamedKey::Backspace) => {
                text.pop();
            }
            Key::Named(NamedKey::Space) => text.push(' '),
            Key::Character(c) if !(self.mods.control_key() || self.mods.super_key()) && text.chars().count() < 40 => {
                text.push_str(c);
            }
            _ => {}
        }
        true
    }

    /// Shows the browser with its search taking the keys, cleared: where
    /// modules are found and added.
    fn search_browser(&mut self) {
        if self.dock.zoom == Some(Zoom::Main) {
            self.dock.zoom = None;
        }
        self.dock.set_side(Side::Left, true);
        self.browser.query.clear();
        self.browser.like = None;
        self.browser.scroll = 0.0;
        self.browser.typing = true;
        self.browser.focus = true;
    }

    /// Opens a closed group, or closes an opened one.
    fn toggle_group(&mut self, id: sat_doc::GroupId) {
        let Some(g) = self.history.doc().groups.get(&id).cloned() else { return };
        let label = if g.open { "close group" } else { "open group" };
        self.edit(label, vec![Op::SetGroup { id, group: Some(sat_doc::Group { open: !g.open, ..g }) }]);
    }

    /// Groups the picked modules (none of them grouped yet) as one card.
    fn group_picked(&mut self) {
        let doc = self.history.doc();
        let picked: Vec<ModuleId> = self.grid.picked.iter().copied().filter(|m| doc.modules.contains_key(m)).collect();
        if picked.len() < 2 || picked.iter().any(|m| doc.group_of(*m).is_some()) {
            return;
        }
        let id = sat_doc::GroupId::new();
        let group = sat_doc::Group::new(id, "group", picked);
        self.edit("group", vec![Op::SetGroup { id, group: Some(group) }]);
    }

    /// Starts naming a preset of `ids`.
    fn name_preset(&mut self, ids: Vec<ModuleId>) {
        if ids.is_empty() {
            return;
        }
        let doc = self.history.doc();
        let name = match ids.as_slice() {
            [one] => doc.modules.get(one).map_or_else(String::new, |m| m.name.clone()),
            _ => doc.modules.get(&ids[0]).and_then(|m| self.track_of_zone(m.zone)).map_or_else(
                || "patch".to_string(),
                |t| doc.tracks.get(&t).map_or_else(|| "patch".to_string(), |t| t.name.clone()),
            ),
        };
        self.preset_ids = ids;
        self.grid.naming = Some(name);
    }

    /// Saves the preset being named, and lists it.
    fn save_preset(&mut self) {
        let Some(name) = self.grid.naming.take() else { return };
        let name = name.trim().to_string();
        if name.is_empty() {
            return;
        }
        self.settle_plugins();
        let p = sat_modules::preset::capture(self.history.doc(), &self.preset_ids, &name);
        if let Err(e) = presets::save(&p) {
            return self.say(format!("preset {name} not saved: {e}"));
        }
        self.load_presets();
    }

    /// Reads the saved presets again.
    fn load_presets(&mut self) {
        self.presets = presets::load();
        self.browser.presets = self.presets.iter().map(|p| p.name.clone()).collect();
    }

    /// The track a zone belongs to.
    fn track_of_zone(&self, zone: sat_doc::ZoneId) -> Option<TrackId> {
        let doc = self.history.doc();
        doc.tracks
            .values()
            .find(|t| t.source_zone == Some(zone) || t.instrument_zone == Some(zone) || t.fx_zones.contains(&zone))
            .map(|t| t.id)
    }

    /// Keys while a section is being renamed: type, Backspace, Enter, Esc.
    fn rename_key(&mut self, key: &Key) -> bool {
        let Some((_, text)) = self.arrange.renaming.as_mut() else { return false };
        match key {
            Key::Named(NamedKey::Enter) => self.commit_rename(),
            Key::Named(NamedKey::Escape) => self.arrange.renaming = None,
            Key::Named(NamedKey::Backspace) => {
                text.pop();
            }
            Key::Named(NamedKey::Space) => text.push(' '),
            Key::Character(c) if !(self.mods.control_key() || self.mods.super_key()) && text.chars().count() < 32 => {
                text.push_str(c);
            }
            _ => {}
        }
        true
    }

    /// Keys for the selected section: Delete removes it and its music
    /// (Alt+Delete only the marker), Ctrl+D duplicates it, Ctrl+L loops
    /// it, Enter renames it, Esc deselects.
    fn section_key(&mut self, key: &Key) -> bool {
        if self.panel_focus || self.view != MainView::Arrange {
            return false;
        }
        let Some(id) = self.arrange.selected_section else { return false };
        let doc = self.history.doc();
        let Some(sc) = doc.sections.iter().find(|s| s.id == id).cloned() else {
            self.arrange.selected_section = None;
            return false;
        };
        let ctrl = self.mods.control_key() || self.mods.super_key();
        match key {
            Key::Named(NamedKey::Delete | NamedKey::Backspace) if self.mods.alt_key() => {
                if let Some(ops) = sat_ui::song::remove_section(doc, id) {
                    self.edit("remove section marker", ops);
                }
                self.arrange.selected_section = None;
            }
            Key::Named(NamedKey::Delete | NamedKey::Backspace) => {
                if let Some(ops) = sat_ui::song::delete_section(doc, id) {
                    self.edit("delete section", ops);
                }
                self.arrange.selected_section = None;
            }
            Key::Character(c) if ctrl && c.eq_ignore_ascii_case("d") => {
                if let Some((copy, ops)) = sat_ui::song::duplicate_section(doc, id) {
                    self.edit("duplicate section", ops);
                    self.arrange.selected_section = Some(copy);
                }
            }
            Key::Character(c) if ctrl && c.eq_ignore_ascii_case("l") => {
                let range = sat_doc::LoopRange { start: sc.start, end: sc.end(), enabled: true };
                self.edit("loop section", vec![Op::SetLoop { range }]);
            }
            Key::Named(NamedKey::Enter) => self.start_rename(Rename::Section(id)),
            Key::Named(NamedKey::Escape) => self.arrange.selected_section = None,
            _ => return false,
        }
        true
    }

    /// Drags the loop brace: an edge, the whole brace, or a new loop.
    /// Follows a row resize or a ruler zoom.
    fn view_drag_to(&mut self) {
        let Some(d) = self.view_drag else { return };
        match d {
            ViewDrag::RowEdge { size, h, y } => {
                let kind = match size {
                    RowSize::Lane(id) => RowKind::Lane(id),
                    RowSize::Module(id) => RowKind::Module(id),
                    RowSize::Track(t) => match self.history.doc().tracks.get(&t).map(|t| t.kind) {
                        Some(TrackKind::Group) => RowKind::Group,
                        Some(TrackKind::Return) => RowKind::Return,
                        Some(TrackKind::Vca) => RowKind::Vca,
                        Some(TrackKind::Master) => RowKind::Master,
                        _ => RowKind::Track,
                    },
                };
                let (lo, hi) = sat_ui::arrange::size_range(kind);
                self.arrange.sizes.insert(size, (h + self.cursor.y - y).clamp(lo, hi));
            }
            ViewDrag::Ruler { press, tick, px_per_bar, moved } => {
                let Some(l) = &self.layout else { return };
                if !moved && (self.cursor - press).hypot() < 3.0 {
                    return;
                }
                // drag down zooms in, up zooms out; the grabbed tick stays under the pointer
                let (lo, hi) = sat_ui::arrange::PX_PER_BAR_RANGE;
                let ppb = (px_per_bar * (0.012 * (self.cursor.y - press.y)).exp()).clamp(lo, hi);
                let dx = (self.cursor.x - l.timeline.x0).max(0.0);
                self.arrange.px_per_bar = ppb;
                self.arrange.origin = Ticks((tick - dx * 3840.0 / ppb).max(0.0) as i64);
                self.view_drag = Some(ViewDrag::Ruler { press, tick, px_per_bar, moved: true });
            }
        }
    }

    fn loop_drag_to(&mut self) {
        let Some(d) = self.loop_drag else { return };
        let Some(l) = self.layout.as_ref() else { return };
        let t = self.snap_tick(l.tick_at(self.cursor.x));
        let min = sat_ui::song::snap_len(self.history.doc(), t, self.arrange.snap);
        let from = d.from;
        let range = match d.part {
            LoopPart::Start => sat_doc::LoopRange { start: t.min(from.end - min), ..from },
            LoopPart::End => sat_doc::LoopRange { end: t.max(from.start + min), ..from },
            LoopPart::Body => {
                let delta = Ticks((t - d.at).0.max(-from.start.0));
                sat_doc::LoopRange { start: from.start + delta, end: from.end + delta, ..from }
            }
            LoopPart::New => {
                if t == d.at {
                    return;
                }
                sat_doc::LoopRange { start: t.min(d.at), end: t.max(d.at), enabled: true }
            }
        };
        if range != self.history.doc().loop_range {
            self.edit("loop", vec![Op::SetLoop { range }]);
        }
    }

    /// The track's lanes: shown or hidden, or a gain lane started when it has none.
    fn toggle_lanes(&mut self, t: TrackId) {
        let doc = self.history.doc();
        if automation::has_lanes(doc, t) || !sat_ui::blockrow::rows(doc, t).is_empty() {
            if !self.arrange.hidden_lanes.remove(&t) {
                self.arrange.hidden_lanes.insert(t);
            }
        } else {
            self.edit("add lane", vec![Op::AddLane { id: LaneId::new(), target: ParamTarget::Gain(t) }]);
            self.arrange.hidden_lanes.remove(&t);
        }
    }

    /// Opens the lane picker for track `t` at the pointer: gain, pan and
    /// the track's macros, then its modules (each opens its parameters);
    /// with `module`, that module's parameters.
    fn open_lane_picker(&mut self, t: TrackId, module: Option<ModuleId>) {
        let doc = self.history.doc();
        let mut rows = Vec::new();
        let mut picks = Vec::new();
        let free = |x: &ParamTarget| automation::lane_of(doc, x).is_none();
        let mut pick = |rows: &mut Vec<ctx::Row>, label: String, hint: &'static str, p: LanePick, on: bool| {
            if on {
                rows.push(ctx::item(label, hint, Act::Pick(picks.len() as u16)));
                picks.push(p);
            } else {
                rows.push(ctx::off(label, "added"));
            }
        };
        match module {
            Some(m) => {
                let Some(md) = doc.modules.get(&m) else { return };
                rows.push(ctx::Row::Heading(md.name.clone()));
                for sp in sat_modules::params_of(&md.kind) {
                    let x = ParamTarget::Module { module: m, param: sp.key.into() };
                    let on = free(&x);
                    pick(&mut rows, sp.label.to_string(), "", LanePick::Add(x), on);
                }
            }
            None => {
                rows.push(ctx::Row::Heading("mixer".into()));
                for x in automation::lane_targets(t) {
                    let on = free(&x);
                    pick(&mut rows, automation::target_name(&x).to_string(), "", LanePick::Add(x), on);
                }
                for x in automation::send_targets(doc, t) {
                    let on = free(&x);
                    pick(&mut rows, automation::lane_name(doc, &x), "", LanePick::Add(x), on);
                }
                let mut heading = None;
                for (x, label) in sat_ui::piano_roll::cc_targets(doc, t) {
                    match x {
                        None => heading = Some(label),
                        Some(x @ ParamTarget::Macro { .. }) => {
                            if let Some(h) = heading.take() {
                                rows.push(ctx::Row::Heading(h));
                            }
                            let on = free(&x);
                            pick(&mut rows, label, "", LanePick::Add(x), on);
                        }
                        Some(ParamTarget::Module { module, .. }) => {
                            // one row per module; its parameters open in a second menu
                            if heading.take().is_some() {
                                if !rows.iter().any(|r| matches!(r, ctx::Row::Heading(h) if h == "modules")) {
                                    rows.push(ctx::Row::Heading("modules".into()));
                                }
                                let name = doc.modules.get(&module).map_or_else(String::new, |m| m.name.clone());
                                pick(&mut rows, format!("{name} ›"), "", LanePick::Module(module), true);
                            }
                        }
                        Some(_) => {}
                    }
                }
            }
        }
        let window = self.shell.map_or(Rect::ZERO, |sl| Rect::new(0.0, 0.0, sl.topbar.x1, sl.status.y1));
        self.context = Some((ContextMenu::new(rows, self.cursor, window), Target::Lanes(t, picks)));
    }

    /// Adds a lane for `target` under track `t` and shows the track's lanes.
    fn add_lane_for(&mut self, t: TrackId, target: ParamTarget) {
        let doc = self.history.doc();
        if automation::lane_of(doc, &target).is_none() {
            let mut ops: Vec<Op> = automation::missing_send(doc, &target).into_iter().collect();
            ops.push(Op::AddLane { id: LaneId::new(), target });
            self.edit("add lane", ops);
        }
        self.arrange.hidden_lanes.remove(&t);
    }

    /// Sets the lane's points, selecting `sel` among them.
    fn set_points(&mut self, label: &str, lane: LaneId, pts: Vec<Breakpoint>, sel: Vec<usize>) {
        self.edit(label, vec![Op::SetLanePoints { id: lane, points: pts.into() }]);
        self.arrange.auto_sel = (!sel.is_empty()).then_some((lane, sel));
    }

    /// The selected points of `lane`.
    fn picked(&self, lane: LaneId) -> Vec<usize> {
        self.arrange.auto_sel.as_ref().filter(|(id, _)| *id == lane).map(|(_, v)| v.clone()).unwrap_or_default()
    }

    /// A press on a lane: on a point, drag it (with the other selected
    /// points; shift toggles it in the selection, double-click deletes it);
    /// alt on a segment bends it; shift on empty space box-selects; on
    /// empty space, add a point there (creating the lane if needed) and drag it.
    fn press_lane(&mut self, hit: Hit, double: bool) {
        let alt = self.mods.alt_key();
        let shift = self.mods.shift_key();
        let snap = if alt { None } else { Some(Ticks::sixteenths(1)) };
        match hit {
            Hit::AutoPoint { lane, index } => {
                let Some(l) = self.history.doc().lanes.get(&lane) else { return };
                let pts: Vec<Breakpoint> = l.points.iter().copied().collect();
                let mut sel = self.picked(lane);
                if double {
                    let which = if sel.contains(&index) { sel } else { vec![index] };
                    self.set_points("delete point", lane, automation::remove_all(&pts, &which), Vec::new());
                    self.arrange.active_point = None;
                    return;
                }
                if shift {
                    match sel.iter().position(|i| *i == index) {
                        Some(k) => {
                            sel.remove(k);
                        }
                        None => sel.push(index),
                    }
                    self.arrange.auto_sel = (!sel.is_empty()).then_some((lane, sel));
                    return;
                }
                self.history.begin_gesture("move point");
                if sel.len() > 1 && sel.contains(&index) {
                    self.auto_drag = Some(AutoDrag::Many { lane, sel, pts, press: self.cursor });
                    return;
                }
                self.arrange.auto_sel = Some((lane, vec![index]));
                self.arrange.active_point = Some((lane, index));
                self.auto_drag = Some(AutoDrag::Point { lane, index, pts });
            }
            Hit::AutoLane { lane: Some(lane), .. } if shift => {
                let keep = self.picked(lane);
                self.auto_drag = Some(AutoDrag::Box { lane, from: self.cursor, keep });
            }
            Hit::AutoLane { lane: Some(lane), tick, .. }
                if alt
                    && self.history.doc().lanes.get(&lane).is_some_and(|l| {
                        automation::segment_at(&l.points.iter().copied().collect::<Vec<_>>(), tick).is_some()
                    }) =>
            {
                let pts: Vec<Breakpoint> = self.history.doc().lanes[&lane].points.iter().copied().collect();
                let Some(index) = automation::segment_at(&pts, tick) else { return };
                let start = match pts[index].curve {
                    Curve::Bend(k) => k,
                    _ => 0.0,
                };
                let rising = pts[index + 1].value >= pts[index].value;
                self.history.begin_gesture("bend");
                self.arrange.auto_sel = None;
                self.auto_drag = Some(AutoDrag::Bend { lane, index, pts, press: self.cursor, start, rising });
            }
            Hit::AutoLane { track, lane, tick, pos } => {
                self.arrange.auto_sel = None;
                let doc = self.history.doc();
                let mut ops = Vec::new();
                let (id, target, pts) = match lane.and_then(|id| doc.lanes.get(&id)) {
                    Some(l) => (l.id, l.target.clone(), l.points.iter().copied().collect::<Vec<_>>()),
                    None => {
                        let id = LaneId::new();
                        ops.push(Op::AddLane { id, target: ParamTarget::Gain(track) });
                        (id, ParamTarget::Gain(track), Vec::new())
                    }
                };
                let tick = arrange_edit::snap_round(tick, snap).max(Ticks::ZERO);
                let (after, index) = automation::insert(&pts, tick, automation::value_at(doc, &target, pos));
                ops.push(Op::SetLanePoints { id, points: after.clone().into() });
                self.history.begin_gesture("add point");
                self.edit("add point", ops);
                self.arrange.active_point = Some((id, index));
                self.auto_drag = Some(AutoDrag::Point { lane: id, index, pts: after });
            }
            _ => {}
        }
    }

    fn auto_drag_to(&mut self) {
        let (Some(d), Some(l)) = (self.auto_drag.clone(), self.layout.as_ref()) else { return };
        let doc = self.history.doc();
        let lane = match &d {
            AutoDrag::Point { lane, .. }
            | AutoDrag::Many { lane, .. }
            | AutoDrag::Bend { lane, .. }
            | AutoDrag::Box { lane, .. } => *lane,
        };
        let Some(target) = doc.lanes.get(&lane).map(|x| x.target.clone()) else { return };
        let Some(a) = l.autos.iter().find(|a| a.lane == Some(lane)) else { return };
        let snap = if self.mods.alt_key() { None } else { Some(Ticks::sixteenths(1)) };
        let (after, sel) = match d {
            AutoDrag::Point { index, pts, .. } => {
                let tick = arrange_edit::snap_round(l.tick_at(self.cursor.x), snap).max(Ticks::ZERO);
                let value = automation::value_at(doc, &target, automation::pos_at(a.rect, self.cursor.y));
                (automation::move_point(&pts, index, tick, value), vec![index])
            }
            AutoDrag::Many { sel, pts, press, .. } => {
                let dt = l.tick_at(self.cursor.x) - l.tick_at(press.x);
                let dt = arrange_edit::snap_round(dt, snap);
                let dpos = automation::pos_at(a.rect, self.cursor.y) - automation::pos_at(a.rect, press.y);
                automation::move_points(doc, &target, &pts, &sel, dt, dpos)
            }
            AutoDrag::Bend { index, pts, press, start, rising, .. } => {
                let k = automation::bend_for(start, press.y - self.cursor.y, rising);
                let curve = if k == 0.0 { Curve::Linear } else { Curve::Bend(k) };
                (automation::set_curve(&pts, &[index], curve), Vec::new())
            }
            AutoDrag::Box { from, keep, .. } => {
                let b = Rect::from_points(from, self.cursor);
                self.arrange.auto_box = Some(b);
                let mut sel = keep;
                sel.extend(a.points.iter().enumerate().filter(|(_, q)| b.contains(**q)).map(|(i, _)| i));
                sel.sort_unstable();
                sel.dedup();
                self.arrange.auto_sel = (!sel.is_empty()).then_some((lane, sel));
                return;
            }
        };
        if doc.lanes.get(&lane).is_some_and(|x| x.points.iter().ne(after.iter())) {
            self.edit("move point", vec![Op::SetLanePoints { id: lane, points: after.into() }]);
        }
        if !sel.is_empty() {
            if sel.len() == 1 {
                self.arrange.active_point = Some((lane, sel[0]));
            }
            self.arrange.auto_sel = Some((lane, sel));
        }
    }

    /// Starts moving the selection (grabbed by `placement`) or, given an
    /// edge (`Some(right)`), trimming `placement`. Alt-dragging a clip's body
    /// drags copies and leaves the originals.
    fn begin_clip_drag(&mut self, placement: PlacementId, edge: Option<bool>, add: bool) {
        let doc = self.history.doc();
        let Some(p) = doc.placements.get(&placement).cloned() else { return };
        let from = Span::of(&p);
        let x = self.cursor.x;
        if let Some(right) = edge {
            self.history.begin_gesture("trim region");
            self.clip_drag = Some(ClipDrag::Trim { placement, from, x, right });
            return;
        }
        let items: Vec<(PlacementId, Span)> =
            self.arrange.selection.iter().filter_map(|id| doc.placements.get(id).map(|q| (*id, Span::of(q)))).collect();
        let copy = self.mods.alt_key();
        self.history.begin_gesture(if copy { "copy region" } else { "move region" });
        self.clip_drag = Some(ClipDrag::Move {
            anchor: placement,
            items,
            press: self.cursor,
            copy: if copy { Copies::ToMake } else { Copies::No },
            add,
        });
    }

    fn clip_drag_to(&mut self) {
        let Some(mut d) = self.clip_drag.clone() else { return };
        if let ClipDrag::Move { anchor, items, press, copy: Copies::ToMake, add } = &d {
            if (self.cursor - *press).hypot() < 3.0 {
                return;
            }
            // the copies are made once, where the originals are, then dragged
            let doc = self.history.doc();
            let mut batch = arrange_edit::Batch::new(doc);
            let mut copies = Vec::new();
            let mut new_anchor = *anchor;
            for (id, span) in items {
                let Some(p) = doc.placements.get(id) else { continue };
                if let Some((_, pid, ops)) = arrange_edit::copy_ops(batch.doc(), p, *span)
                    && batch.push(ops)
                {
                    if id == anchor {
                        new_anchor = pid;
                    }
                    copies.push((pid, *span));
                }
            }
            self.edit("copy region", batch.ops);
            self.arrange.selection = copies.iter().map(|(id, _)| *id).collect();
            if let Some(c) = self.history.doc().placements.get(&new_anchor).map(|p| p.clip) {
                self.select_clip(c);
            }
            d = ClipDrag::Move { anchor: new_anchor, items: copies, press: *press, copy: Copies::Made, add: *add };
            self.clip_drag = Some(d.clone());
        }
        // over the launcher the clips stay where they were: it gets copies
        let away = self.over_launcher().is_some();
        let Some(l) = self.layout.as_ref() else { return };
        // alt trims off the grid (alt at the press already chose a copy for moves)
        let snap = if self.mods.alt_key() && matches!(d, ClipDrag::Trim { .. }) { None } else { self.arrange.snap };
        let doc = self.history.doc();
        match d {
            ClipDrag::Move { anchor, items, press, .. } => {
                let Some(&(_, from)) = items.iter().find(|(id, _)| *id == anchor) else { return };
                let delta = l.tick_at(self.cursor.x).0 - l.tick_at(press.x).0;
                // the grabbed clip snaps; the others keep their distance to it
                let first = items.iter().map(|(_, s)| s.start.0).min().unwrap_or(0);
                let shift = (arrange_edit::moved(doc, from, delta, snap).start.0 - from.start.0).max(-first);
                let shift = if away { 0 } else { shift };
                let ops: Vec<Op> = items
                    .iter()
                    .filter(|(id, s)| doc.placements.get(id).is_some_and(|p| p.start.0 != s.start.0 + shift))
                    .map(|(id, s)| Span { start: Ticks(s.start.0 + shift), ..*s }.op(*id))
                    .collect();
                if !ops.is_empty() {
                    self.edit("region", ops);
                }
                self.arrange.drag_rows = if away { 0 } else { self.drag_rows(&items, press) };
            }
            ClipDrag::Trim { placement, from, x, right } => {
                let Some(clip) = doc.placements.get(&placement).and_then(|p| doc.clips.get(&p.clip)) else { return };
                let delta = l.tick_at(self.cursor.x).0 - l.tick_at(x).0;
                let span = arrange_edit::trimmed(doc, from, clip, right, delta, snap);
                if doc.placements.get(&placement).is_some_and(|p| Span::of(p) != span) {
                    self.edit("region", vec![span.op(placement)]);
                }
            }
        }
    }

    /// Clips of the arrangement being dragged over the launcher: the one
    /// held, the scene under the pointer and the slot it goes in there (its
    /// own track's, whichever row the pointer is on), if that shows.
    fn over_launcher(&self) -> Option<(ClipId, sat_doc::SceneId, Option<Rect>)> {
        let Some(ClipDrag::Move { anchor, press, .. }) = &self.clip_drag else { return None };
        let l = self.layout.as_ref()?;
        let pt = self.cursor;
        l.scenes_view().filter(|r| r.contains(pt) && (pt - *press).hypot() > 4.0)?;
        let i = l.scene_heads.iter().position(|(_, h)| (h.x0..h.x1).contains(&pt.x))?;
        let doc = self.history.doc();
        let c = doc.clips.get(&doc.placements.get(anchor)?.clip)?;
        let row = l.rows.iter().find(|r| match (&c.auto, r.kind) {
            (None, RowKind::Track) => r.track == c.track,
            (Some(x), RowKind::Lane(id)) => doc.lanes.get(&id).is_some_and(|l| l.target == *x),
            _ => false,
        });
        Some((c.id, l.scene_heads[i].0, row.and_then(|r| l.slot_rect(r, i))))
    }

    /// How many clip tracks up or down the pointer has moved the dragged
    /// clips since `press`, kept so that every clip lands on a track.
    fn drag_rows(&self, items: &[(PlacementId, Span)], press: Point) -> i32 {
        let Some(l) = self.layout.as_ref() else { return 0 };
        let doc = self.history.doc();
        let order = arrange_edit::clip_tracks(doc);
        let index = |y: f64| {
            let r = l.rows.iter().filter(|r| r.kind == RowKind::Track).find(|r| y >= r.y && y < r.y + r.h)?;
            order.iter().position(|t| *t == r.track)
        };
        let (Some(a), Some(b)) = (index(press.y), index(self.cursor.y)) else { return self.arrange.drag_rows };
        // automation clips stay in their lanes
        let auto =
            |id: &PlacementId| doc.placements.get(id).and_then(|p| doc.clips.get(&p.clip)).is_some_and(|c| c.is_auto());
        if items.iter().any(|(id, _)| auto(id)) {
            return 0;
        }
        let at: Vec<usize> = items
            .iter()
            .filter_map(|(id, _)| doc.placements.get(id).and_then(|p| doc.clips.get(&p.clip)))
            .filter_map(|c| order.iter().position(|t| *t == c.track))
            .collect();
        let (lo, hi) = (at.iter().min().copied().unwrap_or(0) as i32, at.iter().max().copied().unwrap_or(0) as i32);
        (b as i32 - a as i32).clamp(-lo, order.len() as i32 - 1 - hi)
    }

    /// Ends a clip drag: clips dragged to other tracks move there (in the
    /// same undo step), and a click on a clip of a larger selection selects
    /// just it.
    fn end_clip_drag(&mut self, d: ClipDrag, scene: Option<sat_doc::SceneId>) {
        if let (Some(scene), ClipDrag::Move { items, copy, .. }) = (scene, &d) {
            self.arrange.drag_rows = 0;
            let ids: Vec<PlacementId> = items.iter().map(|(id, _)| *id).collect();
            let Some((made, mut ops)) = sat_ui::join::to_slots(self.history.doc(), &ids, scene) else { return };
            if *copy == Copies::Made {
                // the copies made for the drag went to the launcher
                ops.extend(ids.iter().map(|id| Op::RemovePlacement { id: *id }));
            }
            self.edit("region to launcher", ops);
            if let Some(c) = made.first() {
                self.select_clip(*c);
                let k = self.history.doc().clips.get(c).map(ColKey::of);
                self.slot_focus = k.map(|k| (k, scene));
            }
            return;
        }
        let rows = std::mem::take(&mut self.arrange.drag_rows);
        let (anchor, items, press, add) = match d {
            ClipDrag::Move { anchor, items, press, add, .. } => (anchor, items, press, add),
            ClipDrag::Trim { placement, .. } => {
                let doc = self.history.doc();
                let ops = arrange_edit::with_room(doc, Vec::new(), &[placement].into());
                if !ops.is_empty() {
                    self.edit("trim region", ops);
                }
                return;
            }
        };
        if rows == 0 {
            if (self.cursor - press).hypot() < 3.0 {
                if !add {
                    self.arrange.selection = [anchor].into();
                }
                return;
            }
            let placed: std::collections::BTreeSet<PlacementId> = items.iter().map(|(id, _)| *id).collect();
            let ops = arrange_edit::with_room(self.history.doc(), Vec::new(), &placed);
            if !ops.is_empty() {
                self.edit("move region", ops);
            }
            return;
        }
        let doc = self.history.doc().clone();
        let mut batch = arrange_edit::Batch::new(&doc);
        let mut moved = std::collections::BTreeSet::new();
        let mut focus = None;
        for (id, _) in &items {
            let Some(p) = doc.placements.get(id) else { continue };
            let Some(target) = doc.clips.get(&p.clip).and_then(|c| arrange_edit::track_offset(&doc, c.track, rows))
            else {
                continue;
            };
            if let Some((pid, ops)) = arrange_edit::move_ops(batch.doc(), p, target, Span::of(p))
                && batch.push(ops)
            {
                moved.insert(pid);
                if *id == anchor {
                    focus = Some(pid);
                }
            }
        }
        let ops = arrange_edit::with_room(&doc, batch.ops, &moved);
        self.edit("move region", ops);
        self.arrange.selection = moved;
        if let Some(c) = focus.and_then(|f| self.history.doc().placements.get(&f)).map(|p| p.clip) {
            self.select_clip(c);
        }
    }

    /// Double-click on an empty lane: a new looping clip there, a bar (or one
    /// snap step, if longer) long, with note modules of its own.
    fn draw_clip(&mut self, track: TrackId, at: Ticks) {
        let doc = self.history.doc();
        let snap = self.arrange.snap.unwrap_or(Ticks::sixteenths(1));
        let start = sat_ui::song::snap_floor(doc, at, Some(snap));
        let length = sat_ui::song::bar_at(doc, start).1;
        let Some((id, mut ops)) = self.new_clip_ops(track, length) else { return };
        let pid = PlacementId::new();
        ops.push(Op::AddPlacement { id: pid, clip: id, start, offset: Ticks::ZERO, length });
        self.edit("draw region", ops);
        self.select_clip(id);
        self.arrange.selection = [pid].into();
    }

    /// Ops for a new looping clip on `track`, `length` long, with note modules
    /// of its own; its id and the ops.
    fn new_clip_ops(&self, track: TrackId, length: Ticks) -> Option<(ClipId, Vec<Op>)> {
        let doc = self.history.doc();
        let tr = doc.tracks.get(&track).filter(|t| t.kind == TrackKind::Track)?;
        let id = ClipId::new();
        let n = doc.clips_on(track).count();
        let mut ops = vec![Op::AddClip {
            id,
            track,
            name: format!("region {}", n + 1),
            color: tr.color,
            length,
            looped: true,
            seed: 1,
        }];
        // (what the region in view enables it does too: see `follow`)
        ops.extend(sat_ui::midi_record::first_source(doc, track, id));
        Some((id, ops))
    }

    /// Places `clip` in the arrangement at `start`, whole, and selects it.
    fn place_clip(&mut self, clip: ClipId, start: Ticks) {
        let Some(length) = self.history.doc().clips.get(&clip).map(|c| c.length) else { return };
        let id = PlacementId::new();
        self.edit(
            "place region",
            vec![Op::AddPlacement { id, clip, start: start.max(Ticks::ZERO), offset: Ticks::ZERO, length }],
        );
        self.select_clip(clip);
        self.arrange.selection = [id].into();
    }

    /// Where a clip dragged out of a launcher slot would land under the pointer:
    /// its outline, whether it may land there (only on its own track), and
    /// what dropping does.
    fn drop_target(&self, clip: ClipId) -> Option<(Rect, bool, Drop)> {
        let doc = self.history.doc();
        let c = doc.clips.get(&clip)?;
        let pt = self.cursor;
        match self.view {
            MainView::Arrange => {
                let l = self.layout.as_ref()?;
                if let Some(x) = &c.auto {
                    // an automation clip lands in its own lane: a slot, or the timeline
                    let lane = automation::lane_of(doc, x)?.id;
                    let row = l.row_at(pt.y).filter(|r| r.kind == RowKind::Lane(lane));
                    if let Some(lr) = l.launcher
                        && lr.contains(pt)
                    {
                        let i = l.scene_heads.iter().position(|(_, h)| (h.x0..h.x1).contains(&pt.x))?;
                        let any = l.row_at(pt.y)?;
                        let cell = l.slot_rect(any, i)?;
                        return Some((cell, row.is_some(), Drop::Slot(l.scene_heads[i].0)));
                    }
                    if !l.timeline.contains(pt) {
                        return None;
                    }
                    let any = l.row_at(pt.y)?;
                    let start =
                        sat_ui::song::snap_round(doc, l.tick_at(pt.x - 20.0), self.arrange.snap).max(Ticks::ZERO);
                    let r = Rect::new(l.x_of(start), any.y + 2.0, l.x_of(start + c.length), any.y + any.h - 3.0);
                    return Some((r, row.is_some(), Drop::Arrange(start)));
                }
                if let Some(lr) = l.launcher
                    && lr.contains(pt)
                {
                    // a slot in the launcher
                    let row = l.row_at(pt.y).filter(|r| r.kind == RowKind::Track)?;
                    let i = l.scene_heads.iter().position(|(_, h)| (h.x0..h.x1).contains(&pt.x))?;
                    let cell = l.slot_rect(row, i)?;
                    return Some((cell, row.track == c.track, Drop::Slot(l.scene_heads[i].0)));
                }
                if !l.timeline.contains(pt) {
                    return None;
                }
                let row = l.row_at(pt.y).filter(|r| r.kind == RowKind::Track)?;
                // the card is held 20 px in from its left edge
                let start = sat_ui::song::snap_round(doc, l.tick_at(pt.x - 20.0), self.arrange.snap).max(Ticks::ZERO);
                let r = Rect::new(l.x_of(start), row.y, l.x_of(start + c.length), row.y + row.h - 1.0);
                Some((r, row.track == c.track, Drop::Arrange(start)))
            }
            MainView::Grid(_) => None,
        }
    }

    /// Drops a clip dragged out of a launcher slot.
    fn drop_clip(&mut self, clip: ClipId) {
        match self.drop_target(clip) {
            Some((_, true, Drop::Arrange(start))) => self.place_clip(clip, start),
            Some((_, true, Drop::Slot(scene))) => {
                let doc = self.history.doc();
                let Some(k) = doc.clips.get(&clip).map(ColKey::of) else { return };
                // the same clip, linked; with alt a copy of its own
                let copy = if self.mods.alt_key() { sat_ui::links::copy_to_slot(doc, &k, scene, clip) } else { None };
                let (clip, ops) = copy.unwrap_or_else(|| (clip, vec![k.set_slot(scene, Some(clip))]));
                self.edit("slot region", ops);
                self.select_clip(clip);
            }
            _ => {}
        }
    }

    /// Time edits over the time selection's range, on every track:
    /// Ctrl+Shift+D duplicates it (moving the rest of the song later; with
    /// regions selected instead, the time they span),
    /// Ctrl+Shift+Delete cuts it out (closing the gap), Ctrl+I inserts its
    /// length of silence at its start.
    fn time_key(&mut self, key: &Key) -> bool {
        if self.panel_focus || self.view != MainView::Arrange {
            return false;
        }
        let ctrl = self.mods.control_key() || self.mods.super_key();
        let shift = self.mods.shift_key();
        let doc = self.history.doc();
        let twice = ctrl && shift && matches!(key, Key::Character(c) if c.eq_ignore_ascii_case("d"));
        let sel = || self.arrange.selection.iter().filter_map(|p| doc.placements.get(p)).filter(|_| twice);
        let spanned = || {
            Some(TimeSel {
                start: sel().map(|p| p.start).min()?,
                end: sel().map(|p| p.start + p.length).max()?,
                tracks: sel().filter_map(|p| doc.clips.get(&p.clip)).map(|c| c.track).collect(),
            })
        };
        let Some(r) = self.arrange.time_sel.clone().filter(|t| t.is_range()).or_else(spanned) else { return false };
        let len = r.end - r.start;
        match key {
            _ if twice => {
                self.edit("duplicate time", sat_ui::song::duplicate_time(doc, r.start, r.end));
                self.arrange.time_sel = Some(TimeSel { start: r.end, end: r.end + len, ..r });
            }
            Key::Named(NamedKey::Delete | NamedKey::Backspace) if ctrl && shift => {
                self.edit("delete time", sat_ui::song::delete_time(doc, r.start, r.end));
                self.arrange.time_sel = Some(TimeSel { end: r.start, ..r });
            }
            Key::Character(c) if ctrl && c.eq_ignore_ascii_case("i") => {
                self.edit("insert time", sat_ui::song::insert_time(doc, r.start, len));
            }
            _ => return false,
        }
        self.arrange.selection.clear();
        true
    }

    /// Whether `key` is Alt+D, which duplicates regions linked (a Mac types
    /// ∂ with it).
    fn linked_key(&self, key: &Key) -> bool {
        let ctrl = self.mods.control_key() || self.mods.super_key();
        self.mods.alt_key()
            && !ctrl
            && matches!(key, Key::Character(c) if c.eq_ignore_ascii_case("d") || c.as_str() == "∂")
    }

    /// Arrangement keys while the main view has focus. With a time
    /// selection they act on the range (over its tracks), else on the
    /// selected clips: Delete, Ctrl+D duplicate (Alt+D: linked), Ctrl+E split (at the
    /// range's edges, or at the insert point or playhead), Ctrl+J consolidate, Ctrl+C / X / V,
    /// Ctrl+A select all, Ctrl+L loop, Left / Right nudge by the snap,
    /// Up / Down move to the next track, Esc deselect.
    fn arrange_key(&mut self, key: &Key) -> bool {
        if self.panel_focus || self.view != MainView::Arrange || self.clip_drag.is_some() {
            return false;
        }
        if let Some((lane, which)) = self.arrange.auto_sel.clone() {
            match key {
                Key::Named(NamedKey::Delete | NamedKey::Backspace) => {
                    if let Some(l) = self.history.doc().lanes.get(&lane) {
                        let pts: Vec<Breakpoint> = l.points.iter().copied().collect();
                        self.set_points("delete points", lane, automation::remove_all(&pts, &which), Vec::new());
                    }
                    self.arrange.active_point = None;
                    return true;
                }
                Key::Named(NamedKey::Escape) => {
                    self.arrange.auto_sel = None;
                    return true;
                }
                _ => {}
            }
        }
        let doc = self.history.doc().clone();
        let ctrl = self.mods.control_key() || self.mods.super_key();
        let alt = self.mods.alt_key();
        let sel: Vec<sat_doc::Placement> =
            self.arrange.selection.iter().filter_map(|id| doc.placements.get(id)).copied().collect();
        let point = self.arrange.time_sel.clone();
        let range = point.clone().filter(|t| t.is_range());
        let near = sel.iter().map(|p| p.start).min().unwrap_or(self.playback.playhead());
        let step = sat_ui::song::snap_len(&doc, near, self.arrange.snap).0;
        let ch = |c: &str| matches!(key, Key::Character(k) if ctrl && k.eq_ignore_ascii_case(c));
        let linked = self.linked_key(key);
        if ch("a") {
            self.arrange.selection = doc.placements.keys().copied().collect();
            self.arrange.time_sel = None;
            return true;
        }
        if ch("v") {
            if self.clipboard.items.is_empty() {
                return true;
            }
            let at = point.as_ref().map_or(self.playback.playhead(), |t| t.start);
            let onto =
                self.arrange.selected_track.filter(|t| doc.tracks.get(t).is_some_and(|x| x.kind == TrackKind::Track));
            let (made, ops) = self.clipboard.paste(&doc, at, onto);
            let made: std::collections::BTreeSet<PlacementId> = made.into_iter().collect();
            self.edit("paste", arrange_edit::with_room(&doc, ops, &made));
            self.arrange.selection = made;
            self.arrange.time_sel = None;
            return true;
        }
        if range.is_none() && sel.is_empty() {
            if matches!(key, Key::Named(NamedKey::Escape)) && point.is_some() {
                self.arrange.time_sel = None;
                return true;
            }
            return false;
        }
        match key {
            Key::Named(NamedKey::Delete | NamedKey::Backspace) => {
                let ops = match &range {
                    Some(r) => arrange_edit::clear_range(&doc, &r.tracks, r.start, r.end),
                    None => sel.iter().flat_map(|p| arrange_edit::remove_ops(&doc, p.id)).collect(),
                };
                self.edit("delete", ops);
                self.arrange.selection.clear();
            }
            Key::Character(c) if ctrl && (c.eq_ignore_ascii_case("c") || c.eq_ignore_ascii_case("x")) => {
                self.clipboard = match &range {
                    Some(r) => arrange_edit::Clipboard::of_range(&doc, &r.tracks, r.start, r.end),
                    None => arrange_edit::Clipboard::of(&doc, sel.iter().map(|p| p.id)),
                };
                if c.eq_ignore_ascii_case("x") {
                    let ops = match &range {
                        Some(r) => arrange_edit::clear_range(&doc, &r.tracks, r.start, r.end),
                        None => sel.iter().flat_map(|p| arrange_edit::remove_ops(&doc, p.id)).collect(),
                    };
                    self.edit("cut", ops);
                    self.arrange.selection.clear();
                }
            }
            // (with a time selection linked copies have no meaning)
            _ if (ch("d") && !self.mods.shift_key()) || (linked && range.is_none()) => match &range {
                Some(r) => {
                    let len = r.end - r.start;
                    let (made, ops) = arrange_edit::copy_range(&doc, &r.tracks, r.start, r.end, r.end);
                    // the copy replaces what was after the range on those tracks
                    let ops = [arrange_edit::clear_range(&doc, &r.tracks, r.end, r.end + len), ops].concat();
                    self.edit("duplicate", ops);
                    self.arrange.selection = made.into_iter().collect();
                    self.arrange.time_sel = Some(TimeSel { start: r.end, end: r.end + len, tracks: r.tracks.clone() });
                }
                None => {
                    let first = sel.iter().map(|p| p.start).min().unwrap_or(Ticks::ZERO);
                    let last = sel.iter().map(|p| p.start + p.length).max().unwrap_or(Ticks::ZERO);
                    let mut batch = arrange_edit::Batch::new(&doc);
                    let mut made = std::collections::BTreeSet::new();
                    for p in &sel {
                        let to = Span { start: p.start + (last - first), ..Span::of(p) };
                        // linked: the same clip again
                        let copy = if linked {
                            let (pid, op) = sat_ui::links::linked_placement(p, to);
                            Some((pid, vec![op]))
                        } else {
                            arrange_edit::copy_ops(batch.doc(), p, to).map(|(_, pid, ops)| (pid, ops))
                        };
                        if let Some((pid, ops)) = copy
                            && batch.push(ops)
                        {
                            made.insert(pid);
                        }
                    }
                    self.edit("duplicate", arrange_edit::with_room(&doc, batch.ops, &made));
                    self.arrange.selection = made;
                }
            },
            Key::Character(c) if ctrl && c.eq_ignore_ascii_case("e") => {
                let mut batch = arrange_edit::Batch::new(&doc);
                let mut made = std::collections::BTreeSet::new();
                match &range {
                    Some(r) => {
                        // split at the end first, so the start split cuts what is left
                        for p in arrange_edit::placements_in(&doc, &r.tracks, r.start, r.end) {
                            if let Some((_, ops)) = arrange_edit::split_ops(batch.doc(), &p, r.end) {
                                batch.push(ops);
                            }
                            let Some(q) = batch.doc().placements.get(&p.id).copied() else { continue };
                            match arrange_edit::split_ops(batch.doc(), &q, r.start) {
                                Some((mid, ops)) if batch.push(ops.clone()) => made.insert(mid),
                                _ => made.insert(p.id),
                            };
                        }
                    }
                    None => {
                        let at = point.as_ref().map_or(self.playback.playhead(), |t| t.start);
                        for p in &sel {
                            match arrange_edit::split_ops(batch.doc(), p, at) {
                                Some((right, ops)) if batch.push(ops.clone()) => made.insert(right),
                                _ => made.insert(p.id),
                            };
                        }
                    }
                }
                self.edit("split", batch.ops);
                self.arrange.selection = made;
            }
            Key::Character(c) if ctrl && c.eq_ignore_ascii_case("j") => {
                let at = match &range {
                    Some(r) => sat_ui::join::ranged(&doc, &r.tracks, r.start, r.end),
                    None => sat_ui::join::spanned(&doc, sel.iter().map(|p| &p.id)),
                };
                self.consolidate(at);
            }
            Key::Character(c) if ctrl && c.eq_ignore_ascii_case("l") => {
                let (start, end) = match &range {
                    Some(r) => (r.start, r.end),
                    None => (
                        sel.iter().map(|p| p.start).min().unwrap_or(Ticks::ZERO),
                        sel.iter().map(|p| p.start + p.length).max().unwrap_or(Ticks::ZERO),
                    ),
                };
                self.edit(
                    "loop to selection",
                    vec![Op::SetLoop { range: sat_doc::LoopRange { start, end, enabled: true } }],
                );
            }
            Key::Named(NamedKey::ArrowLeft | NamedKey::ArrowRight) if !alt && !sel.is_empty() => {
                let first = sel.iter().map(|p| p.start.0).min().unwrap_or(0);
                let d = if matches!(key, Key::Named(NamedKey::ArrowLeft)) { (-step).max(-first) } else { step };
                if d != 0 {
                    let ops = sel.iter().map(|p| Span { start: p.start + Ticks(d), ..Span::of(p) }.op(p.id)).collect();
                    let placed = sel.iter().map(|p| p.id).collect();
                    self.edit("nudge region", arrange_edit::with_room(&doc, ops, &placed));
                }
            }
            Key::Named(NamedKey::ArrowUp | NamedKey::ArrowDown) if !alt && !ctrl && !sel.is_empty() => {
                let rows = if matches!(key, Key::Named(NamedKey::ArrowUp)) { -1 } else { 1 };
                let targets: Option<Vec<TrackId>> = sel
                    .iter()
                    .map(|p| {
                        let c = doc.clips.get(&p.clip).filter(|c| !c.is_auto())?;
                        arrange_edit::track_offset(&doc, c.track, rows)
                    })
                    .collect();
                let Some(targets) = targets else { return true };
                let mut batch = arrange_edit::Batch::new(&doc);
                let mut moved = std::collections::BTreeSet::new();
                for (p, t) in sel.iter().zip(targets) {
                    if let Some((pid, ops)) = arrange_edit::move_ops(batch.doc(), p, t, Span::of(p))
                        && batch.push(ops)
                    {
                        moved.insert(pid);
                    }
                }
                self.edit("move region", arrange_edit::with_room(&doc, batch.ops, &moved));
                self.arrange.selection = moved;
            }
            Key::Named(NamedKey::Escape) => {
                self.arrange.selection.clear();
                self.arrange.time_sel = None;
            }
            _ => return false,
        }
        true
    }

    /// Makes each of these stretches of the arrangement one clip: notes and
    /// automation at once, as one step, audio when it has been rendered.
    fn consolidate(&mut self, at: Vec<sat_ui::join::Stretch>) {
        use sat_ui::join::{self, Join};
        if at.is_empty() {
            return self.say("no regions to consolidate there".into());
        }
        let mut batch = arrange_edit::Batch::new(self.history.doc());
        let mut made = std::collections::BTreeSet::new();
        let (mut renders, mut mixed) = (Vec::new(), false);
        for s in &at {
            match join::consolidate(batch.doc(), s) {
                Some(Join::Now(_, id, ops)) => {
                    if batch.push(ops) {
                        made.insert(id);
                    }
                }
                Some(Join::Render(j)) => renders.push(j),
                Some(Join::Mixed) => mixed = true,
                None => {}
            }
        }
        if !batch.ops.is_empty() {
            self.edit("consolidate", batch.ops);
            self.select_placed(made);
        }
        if mixed {
            self.say("audio and notes on one track do not go into one region: consolidate them separately".into());
        }
        for j in renders {
            let (_, sounds, stretches, rate) = self.render_copy();
            let doc = j.doc.clone();
            let (start, end) = (j.at.start, j.at.end);
            self.jobs.add(format!("consolidating {}", j.name()), jobs::For::Consolidate(j), move |p| {
                let none = plugins::Hosts::for_render(&doc, rate);
                let (l, r) =
                    sat_compile::render_range_with(&doc, &sounds, &none, &stretches, rate, start, end, false, p)
                        .map_err(|e| format!("cannot consolidate: {e}"))?;
                Ok(jobs::Done::Sound(sat_disk::Ready::new(sat_disk::Sample { rate: rate as f32, l, r })))
            });
        }
    }

    /// Selects these places in the arrangement, and the first one's clip.
    fn select_placed(&mut self, made: std::collections::BTreeSet<PlacementId>) {
        if let Some(c) = made.first().and_then(|p| self.history.doc().placements.get(p)).map(|p| p.clip) {
            self.select_clip(c);
        }
        self.arrange.selection = made;
        self.arrange.time_sel = None;
    }

    /// Makes `clip` a step longer or shorter (a bar, a beat below a bar).
    fn step_clip_length(&mut self, clip: ClipId, longer: bool) {
        let Some(len) = self.history.doc().clips.get(&clip).map(|c| c.length) else { return };
        let length = sat_ui::piano_roll::stepped_length(len, longer);
        if length != len {
            let props = sat_doc::ClipProps { length: Some(length), ..Default::default() };
            let mut ops = vec![Op::UpdateClip { id: clip, props }];
            // an automation clip's points past the new end go
            let c = &self.history.doc().clips[&clip];
            if let (Some(target), Some(points)) = (c.auto.clone(), c.auto_points()) {
                let kept: im::Vector<Breakpoint> = points.iter().copied().filter(|p| p.tick <= length).collect();
                if kept.len() != points.len() {
                    ops.insert(0, Op::SetClipEnvelope { clip, target, points: kept });
                }
            }
            self.edit("region length", ops);
        }
    }

    /// The pointer shape for what is under it: a resize arrow on clip edges.
    /// Also marks the clip edge under the pointer, drawn as a resize handle;
    /// true when that changed and the window needs drawing.
    fn update_cursor(&mut self) -> bool {
        use winit::window::CursorIcon;
        let edge = match &self.clip_drag {
            Some(ClipDrag::Trim { placement, right, .. }) => Some((*placement, *right)),
            Some(_) => None,
            None if self.view == MainView::Arrange
                && self.palette.is_none()
                && self.scene_drag.is_none()
                && self.loop_drag.is_none()
                && self.sel_drag.is_none()
                && self.view_drag.is_none()
                && self.dock_drag.is_none() =>
            {
                match self.layout.as_ref().map(|l| l.hit_with(Some(self.history.doc()), self.cursor)) {
                    Some(Hit::ClipEdge { placement, right, .. }) => Some((placement, right)),
                    _ => None,
                }
            }
            None => None,
        };
        let mut redraw = edge != self.arrange.hover_edge;
        self.arrange.hover_edge = edge;
        // the knob under the pointer shows its modulation (held while it is dragged)
        let holding = self.drag.is_some() || matches!(self.grid_drag, Some(PatchDrag::Depth { .. }));
        if matches!(self.view, MainView::Grid(_)) && !holding {
            let doc = self.history.doc();
            let knob = match self.grid_layout.as_ref().map(|l| l.hit(self.cursor)) {
                Some(PatchHit::Param(m, k)) => Some((m, k)),
                Some(PatchHit::ModDepth(r)) => self.grid_layout.as_ref().and_then(|l| {
                    let r = doc.mod_routes.get(&r)?;
                    let c = l.card(r.module)?;
                    c.params
                        .iter()
                        .find_map(|(k, _)| (*k == r.param).then_some(*k))
                        .or_else(|| c.face.iter().find(|k| k.key == r.param).map(|k| k.key))
                        .map(|k| (r.module, k))
                }),
                _ => None,
            };
            redraw |= knob != self.grid.knob;
            self.grid.knob = knob;
            // the scope over a cable comes, follows the pointer and goes
            if let Some(l) = &self.grid_layout {
                let on_pin = |pt: Point| matches!(l.hit(pt), PatchHit::Pin(_) | PatchHit::Look(_));
                redraw |= l.hover.is_some() || on_pin(self.cursor) || l.cable_at(doc, self.cursor).is_some();
            }
        }
        let handle = self.dock_drag.or_else(|| {
            let busy = self.drag.is_some() || self.clip_drag.is_some() || self.slot_drag.is_some();
            self.shell.filter(|_| !busy && self.palette.is_none()).and_then(|sl| sl.handle_at(self.cursor))
        });
        let icon = match &self.clip_drag {
            _ if handle == Some(Handle::Panel) => CursorIcon::RowResize,
            _ if handle.is_some() => CursorIcon::ColResize,
            Some(ClipDrag::Trim { .. }) => CursorIcon::EwResize,
            Some(ClipDrag::Move { .. }) => CursorIcon::Grabbing,
            None if matches!(self.grid_drag, Some(PatchDrag::Pan { .. })) => CursorIcon::Grabbing,
            None if self.space_pan.is_some() => CursorIcon::Grab,
            None if self.loop_drag.is_some_and(|d| matches!(d.part, LoopPart::Start | LoopPart::End)) => {
                CursorIcon::EwResize
            }
            None if matches!(self.quick_drag, Some(quick::QuickDrag::Width(..))) => CursorIcon::ColResize,
            None if self.on_card_edge() => CursorIcon::ColResize,
            None if self.view == MainView::Arrange && self.palette.is_none() => {
                match self.layout.as_ref().map(|l| l.hit_with(Some(self.history.doc()), self.cursor)) {
                    Some(
                        Hit::ClipEdge { .. }
                        | Hit::BlockEdge { .. }
                        | Hit::LoopStrip(LoopPart::Start | LoopPart::End, _),
                    ) => CursorIcon::EwResize,
                    _ if matches!(self.view_drag, Some(ViewDrag::RowEdge { .. })) => CursorIcon::RowResize,
                    _ if matches!(self.view_drag, Some(ViewDrag::Ruler { moved: true, .. })) => CursorIcon::ZoomIn,
                    Some(Hit::RowEdge(_)) => CursorIcon::RowResize,
                    Some(Hit::Volume(_) | Hit::Pan(_)) => CursorIcon::NsResize,
                    _ => CursorIcon::Default,
                }
            }
            None => CursorIcon::Default,
        };
        if icon != self.cursor_icon {
            self.cursor_icon = icon;
            if let Some(g) = &self.gfx {
                g.window.set_cursor(icon);
            }
        }
        redraw
    }

    fn press_panel(&mut self, sl: ShellLayout, pt: Point, double: bool) {
        if self.panel == PanelView::Clip && pt.y < sl.panel.y0 + panel::TABS_H && double {
            // double-click on the header maximizes, like a title bar
            return self.dock.toggle_zoom(Zoom::Panel);
        }
        if self.panel == PanelView::Clip {
            if self.on_settings_button(pt) {
                let r = piano_roll::settings_button(sl.panel);
                return self.open_clip_settings(Point::new(
                    r.x0,
                    if self.dock.zoom == Some(Zoom::Panel) { r.y1 + 2.0 } else { r.y0 - 2.0 },
                ));
            }
            if piano_roll::maximise_button(sl.panel).contains(pt) {
                return self.dock.toggle_zoom(Zoom::Panel);
            }
            if let Some(l) = self.auto_layout.clone() {
                self.press_auto_edit(l, pt, double);
                return;
            }
            if let (Some(l), Some(clip)) = (&self.audio_layout, self.arrange.selected_clip) {
                use sat_ui::audio_edit as ae;
                let doc = self.history.doc();
                if let Some(tool) = l.hit_tool(pt) {
                    let a = match tool {
                        ae::AudioTool::Warp => ae::toggled_warp(doc, clip),
                        ae::AudioTool::Mode | ae::AudioTool::Midi => {
                            let Some(r) = l.tools.iter().find(|t| t.0 == tool).map(|t| t.1) else { return };
                            return self.open_audio_menu(clip, tool, Point::new(r.x0, r.y0));
                        }
                        ae::AudioTool::Slice => return self.slice_clip(clip),
                    };
                    if let Some(a) = a {
                        self.edit("warp", vec![Op::SetClipAudio { clip, audio: Some(a) }]);
                    }
                    return;
                }
                if let Some(hit) = ae::wave_hit(doc, clip, &self.playback.pool, l, pt) {
                    let a = match (hit, double) {
                        (ae::WaveHit::Pin(i), true) => ae::without_pin(doc, clip, i),
                        (ae::WaveHit::Pin(index), false) => {
                            self.history.begin_gesture("move pin");
                            self.audio_drag = Some(AudioDrag::Pin { clip, index });
                            None
                        }
                        (ae::WaveHit::Ruler(at), _) => ae::with_pin(doc, clip, at),
                    };
                    if let Some(a) = a {
                        let index = a.warp.as_ref().and_then(|w| {
                            w.markers.iter().position(|m| matches!(hit, ae::WaveHit::Ruler(t) if m.tick == t))
                        });
                        self.history.begin_gesture("pin");
                        self.edit("pin", vec![Op::SetClipAudio { clip, audio: Some(a) }]);
                        // a new pin can be dragged straight away
                        match index {
                            Some(index) if !double => self.audio_drag = Some(AudioDrag::Pin { clip, index }),
                            _ => self.history.end_gesture(),
                        }
                    }
                    return;
                }
                let Some(field) = l.hit(pt) else { return };
                if double {
                    if let Some(a) = ae::reset(doc, clip, field) {
                        self.edit("reset", vec![Op::SetClipAudio { clip, audio: Some(a) }]);
                    }
                    return;
                }
                let start = ae::value(doc, clip, field).unwrap_or(0.0);
                self.history.begin_gesture("audio region");
                self.audio_drag = Some(AudioDrag::Field { clip, field, from: pt.y, start });
                return;
            }
            if self.chord_geom.is_some() {
                return self.press_chords(pt, double);
            }
            if self.step_geom.is_some() {
                return self.press_steps(pt, double);
            }
            return self.press_roll(pt, double);
        }
        if self.panel == PanelView::Quick {
            return self.press_quick(pt, double);
        }
        let Some(m) = &self.mixer else { return };
        match m.hit(pt) {
            MixHit::Fader(t) => {
                let travel = m.strip(t).map(|s| s.fader.height()).unwrap_or(100.0);
                self.begin_drag(ParamTarget::Gain(t), Axis::Vertical { travel }, double);
            }
            MixHit::Knob(t, k) => {
                let target = match k {
                    Knob::Pan => ParamTarget::Pan(t),
                    Knob::Send(r) => ParamTarget::SendLevel { track: t, target: r },
                };
                self.begin_drag(target, Axis::Vertical { travel: KNOB_TRAVEL }, double);
            }
            MixHit::Mute(t) => self.toggle_flag(t, TrackFlag::Mute),
            MixHit::Solo(t) => self.toggle_flag(t, TrackFlag::Solo),
            MixHit::Arm(t) => self.toggle_flag(t, TrackFlag::Arm),
            MixHit::Monitor(t) => {
                use sat_doc::Monitor;
                let next = match self.history.doc().tracks[&t].monitor {
                    Monitor::In => Monitor::Auto,
                    Monitor::Auto => Monitor::Off,
                    Monitor::Off => Monitor::In,
                };
                self.input_failed = false;
                self.edit("monitor", vec![Op::SetMonitor { id: t, monitor: next }]);
            }
            MixHit::Fold(t) => {
                if !self.arrange.collapsed.remove(&t) {
                    self.arrange.collapsed.insert(t);
                }
            }
            MixHit::Peak(t) => {
                if let Some(l) = self.levels.tracks.get_mut(&t) {
                    l.reset();
                }
            }
            MixHit::Loudness => self.playback.send(Command::ResetLoudness),
            MixHit::Strip(t) if double => self.open_track(t),
            MixHit::Strip(t) => self.select_track(t),
            MixHit::Nothing => {}
        }
    }

    /// Maps a knob of the patch to a free macro, or takes it off its own.
    fn knob_act(&mut self, act: Act, module: ModuleId, key: &str) {
        let doc = self.history.doc();
        if act != Act::Delete {
            let ops = sat_modules::macros::learn(doc, module, key).map(|(_, ops)| ops);
            return self.edit("map to macro", ops.unwrap_or_default());
        }
        let Some((index, _)) = sat_modules::macros::bound(doc, module, key) else { return };
        let grid = doc.modules[&module].zone;
        let mut slot = doc.zones[&grid].slots[&index].clone();
        slot.binds.retain(|b| b.module != module || b.param != key);
        let slot = (!slot.binds.is_empty()).then_some(slot);
        self.edit("take off macro", vec![Op::SetMacroSlot { grid, index, slot }]);
    }

    /// Plays `step`'s chord live on the edited clip's track until
    /// [`App::stop_chord`] (`key`: a key holds it rather than the mouse).
    fn play_chord(&mut self, step: sat_modules::chords::Step, key: bool) {
        self.stop_chord();
        let Some(g) = &self.chord_geom else { return };
        let doc = self.history.doc();
        let (Some(m), Some(clip)) = (doc.modules.get(&g.module), doc.clips.get(&g.clip)) else { return };
        let p = sat_modules::chords::Params::in_doc(doc, m);
        let pitches = sat_modules::chords::live_pitches(&p, step.resolve(p.key), 0);
        let track = clip.track;
        for pitch in &pitches {
            if let Some(cmd) = self.playback.compiled.live(track, *pitch, p.vel.max(0.3), true) {
                self.playback.send(cmd);
            }
        }
        self.live_chord = Some((track, pitches, key));
        self.chords.held = Some(step);
    }

    /// Releases the chord playing live, if one is.
    fn stop_chord(&mut self) {
        if let Some((track, pitches, _)) = self.live_chord.take() {
            for pitch in pitches {
                if let Some(cmd) = self.playback.compiled.live(track, pitch, 0.0, false) {
                    self.playback.send(cmd);
                }
            }
        }
        self.chords.held = None;
    }

    /// Keys 1–7 play the chord editor's triads (shift: sevenths, alt:
    /// borrowed, both: ninths) while held. Returns true when the key was taken.
    fn chord_key(&mut self, event: &winit::event::KeyEvent) -> bool {
        use winit::keyboard::{KeyCode, PhysicalKey};
        // elsewhere the numbers pick what the window shows
        if !self.panel_focus
            || self.chord_geom.is_none()
            || self.palette.is_some()
            || self.settings.is_some()
            || self.browser.typing
            || self.quick.typing.is_some()
            || self.arrange.renaming.is_some()
        {
            return false;
        }
        if self.mods.control_key() || self.mods.super_key() {
            return false;
        }
        let PhysicalKey::Code(code) = event.physical_key else { return false };
        let digit = match code {
            KeyCode::Digit1 => 1,
            KeyCode::Digit2 => 2,
            KeyCode::Digit3 => 3,
            KeyCode::Digit4 => 4,
            KeyCode::Digit5 => 5,
            KeyCode::Digit6 => 6,
            KeyCode::Digit7 => 7,
            _ => return false,
        };
        let row = match (self.mods.shift_key(), self.mods.alt_key()) {
            (false, false) => 0,
            (true, false) => 1,
            (true, true) => 2,
            (false, true) => 3,
        };
        if event.repeat {
            return true;
        }
        let step = self.chord_geom.as_ref().and_then(|g| g.pad_for_key(row, digit));
        if event.state == ElementState::Pressed {
            if let Some(s) = step {
                self.play_chord(s, true);
            }
        } else if self.live_chord.as_ref().is_some_and(|(_, _, key)| *key) {
            self.stop_chord();
        }
        if let Some(g) = &self.gfx {
            g.window.request_redraw();
        }
        true
    }

    /// Opens the list of what `key` of a module can be, at `at`.
    fn pick_choice(&mut self, id: ModuleId, key: &'static str, at: Point) {
        let doc = self.history.doc();
        let Some(m) = doc.modules.get(&id) else { return };
        // whose scale it is, and one that isn't its own, are set on their card
        if sat_modules::shared::uses_key(&m.kind) == Some(key) || sat_modules::shared::value(doc, m, key).is_some() {
            return self.open_pop(Pop::Setting(Place::Module(id)), at);
        }
        let Some(spec) = sat_modules::spec(&m.kind, key) else { return };
        let sat_modules::Unit::Choice(names) = spec.unit else { return };
        let now = sat_modules::macros::value(doc, id, key).unwrap_or(spec.default).round() as usize;
        // of the buses, those in use and a free one
        let n = if key == sat_modules::bus::BUS { sat_modules::bus::offered(doc) } else { names.len() };
        let rows = names.iter().take(n).enumerate().map(|(i, n)| {
            let label = if i == now { format!("{n}  ✓") } else { n.to_string() };
            ctx::item(label, "", ctx::Act::Pick(i as u16))
        });
        self.open_list(rows.collect(), at, Target::Choice(id, key));
    }

    /// Opens a list of rows at `at`.
    fn open_list(&mut self, rows: Vec<ctx::Row>, at: Point, target: Target) {
        let window = self.shell.map_or(Rect::ZERO, |sl| Rect::new(0.0, 0.0, sl.topbar.x1, sl.status.y1));
        self.context = Some((ContextMenu::new(rows, at, window), target));
    }

    fn press_chords(&mut self, pt: Point, double: bool) {
        use sat_modules::chords;
        use sat_ui::chords::ChordHit;
        let Some(g) = self.chord_geom.clone() else { return };
        let doc = self.history.doc();
        let (module, clip) = (g.module, g.clip);
        let Some(len) = doc.clips.get(&clip).map(|c| c.length) else { return };
        let prog = chords::progression(doc, module, clip);
        let sel = self.chords.selected.filter(|i| *i < prog.len());
        let write = |app: &mut App, label: &str, v: Vec<sat_doc::ChordSlot>| {
            app.edit(label, vec![chords::write(module, clip, v)]);
        };
        match g.hit(pt) {
            ChordHit::Knob(param) => {
                let target = ParamTarget::Module { module, param: param.into() };
                self.begin_drag(target, Axis::Vertical { travel: KNOB_TRAVEL }, double);
            }
            ChordHit::Pad(step) => {
                self.play_chord(step, false);
                if self.chords.write
                    && let Some((v, i)) = chords::put(&prog, sel, step, len)
                {
                    write(self, "chord", v);
                    // keep adding after the last when nothing was selected
                    self.chords.selected = sel.map(|_| i);
                }
            }
            ChordHit::Slot(i) => {
                self.chords.selected = if sel == Some(i) && !double { None } else { Some(i) };
                if let Some(s) = prog.get(i) {
                    self.play_chord(chords::Step::of(s), false);
                }
            }
            ChordHit::Lane => self.chords.selected = None,
            ChordHit::Drop(key) => {
                if let Some((_, r)) = g.drops.iter().find(|(k, _)| *k == key) {
                    self.pick_choice(module, key, Point::new(r.x0, r.y1 + 2.0));
                }
            }
            ChordHit::Presets => {
                let row = |(i, p): (usize, &(&str, &[chords::Step]))| ctx::item(p.0, "", ctx::Act::Pick(i as u16));
                let rows = chords::PROGRESSIONS.iter().enumerate().map(row).collect();
                let at = g
                    .buttons
                    .iter()
                    .find(|(h, _)| *h == ChordHit::Presets)
                    .map_or(pt, |(_, r)| Point::new(r.x0, r.y1 + 2.0));
                self.open_list(rows, at, Target::Progression(module, clip));
            }
            ChordHit::Write => self.chords.write = !self.chords.write,
            ChordHit::Clear => {
                self.chords.selected = None;
                if !prog.is_empty() {
                    write(self, "clear chords", Vec::new());
                }
            }
            ChordHit::Invert | ChordHit::Octave(_) | ChordHit::Length(_) | ChordHit::Delete => {
                let Some(i) = sel else { return };
                let mut v = prog.clone();
                let label = match g.hit(pt) {
                    ChordHit::Invert => {
                        let n = chords::QUALITIES[(chords::Step::of(&v[i])
                            .resolve(chords::Params::in_doc(doc, &doc.modules[&module]).key))
                        .quality as usize]
                            .intervals
                            .len() as u8;
                        v[i].inversion = (v[i].inversion + 1) % n.clamp(1, 6);
                        "invert"
                    }
                    ChordHit::Octave(d) => {
                        v[i].octave = (v[i].octave + d).clamp(-3, 3);
                        "chord octave"
                    }
                    ChordHit::Length(d) => {
                        v = chords::stretch(&v, i, d, len);
                        "chord length"
                    }
                    _ => {
                        v = chords::remove(&v, i);
                        self.chords.selected = None;
                        "remove chord"
                    }
                };
                write(self, label, v);
            }
            ChordHit::Nothing => {}
        }
    }

    fn press_steps(&mut self, pt: Point, double: bool) {
        let Some(g) = self.step_geom.clone() else { return };
        let doc = self.history.doc();
        let Some(m) = doc.modules.get(&g.module) else { return };
        let (module, clip) = (g.module, g.clip);
        let set = |param: String, value: f32| Op::SetValue { target: ParamTarget::Module { module, param }, value };
        match g.hit(pt) {
            StepHit::Cell { step, pitch } => {
                let start = g.tick_of(step);
                let Some(s) = sat_modules::gen_steps_at(doc, module, clip, self.steps.pass) else { return };
                let note = sat_modules::step_note(start, s.note_len, pitch, s.velocity);
                let ops = sat_modules::toggle_step_at(doc, module, clip, self.steps.pass, note);
                self.edit("step", ops);
            }
            StepHit::LaneCell { lane, step } => {
                self.steps.lane = lane;
                self.steps.step = Some(step);
                if !sat_modules::generating(m) {
                    let ops = sat_modules::euclid::toggle(doc, module, clip, lane, step);
                    return self.edit("step", ops);
                }
                let Some(st) = sat_modules::euclid::step_state(doc, module, clip, lane, step) else { return };
                let on = |e: sat_doc::Step| sat_doc::Step { force: if st.generated { 0 } else { 1 }, ..e };
                if self.mods.shift_key() {
                    let e = on(sat_doc::Step { flam: !st.edit.flam, ..st.edit });
                    return self.edit("flam", sat_modules::euclid::set_step(doc, module, clip, e));
                }
                if self.mods.alt_key() {
                    let r = if st.on { st.edit.ratchet % 4 + 1 } else { 2 };
                    let e = on(sat_doc::Step { ratchet: r, ..st.edit });
                    return self.edit("ratchet", sat_modules::euclid::set_step(doc, module, clip, e));
                }
                let start = if st.on { st.velocity as f64 } else { 0.0 };
                self.step_drag = Some(StepDrag {
                    module,
                    clip,
                    lane,
                    step,
                    field: StepField::Velocity,
                    press: pt,
                    start,
                    moved: false,
                    cell: true,
                });
            }
            StepHit::Inspect(field) => {
                let Some(step) = self.steps.step.filter(|_| sat_modules::generating(m)) else { return };
                let lane = g.lane;
                let Some(st) = sat_modules::euclid::step_state(doc, module, clip, lane, step) else { return };
                if double || field == StepField::Flam {
                    let plain = sat_doc::Step::at(lane as u16, step as u32);
                    let e = match field {
                        StepField::Flam => sat_doc::Step { flam: !st.edit.flam, ..st.edit },
                        StepField::Velocity => sat_doc::Step { velocity: None, ..st.edit },
                        StepField::Chance => sat_doc::Step { chance: plain.chance, ..st.edit },
                        StepField::Ratchet => sat_doc::Step { ratchet: 1, ..st.edit },
                        StepField::Nudge => sat_doc::Step { nudge: 0.0, ..st.edit },
                    };
                    return self.edit(field.label(), sat_modules::euclid::set_step(doc, module, clip, e));
                }
                self.step_drag = Some(StepDrag {
                    module,
                    clip,
                    lane,
                    step,
                    field,
                    press: pt,
                    start: field.pos(&st),
                    moved: false,
                    cell: false,
                });
            }
            StepHit::LaneField { lane, key } => {
                self.steps.lane = lane;
                let target = ParamTarget::Module { module, param: sat_modules::euclid::key(lane, key) };
                self.begin_drag(target, Axis::Vertical { travel: KNOB_TRAVEL }, double);
            }
            StepHit::LaneMute(lane) => {
                let muted = sat_modules::euclid::Params::lane(m, lane).mute;
                self.edit(
                    "mute lane",
                    vec![set(sat_modules::euclid::key(lane, "mute"), if muted { 0.0 } else { 1.0 })],
                );
            }
            StepHit::Dial(Some((lane, step))) => {
                let Some((dial, turns)) = &g.dial else { return };
                let picked = self.steps.lane == lane;
                if !picked {
                    self.steps.step = None;
                }
                self.steps.lane = lane;
                self.ring_drag = Some(RingDrag {
                    module,
                    clip,
                    lane,
                    step,
                    picked,
                    dial: dial.clone(),
                    steps: turns[lane].0,
                    last: dial.turns(pt),
                    turned: 0.0,
                    done: 0,
                    moved: false,
                });
            }
            StepHit::LaneName(lane) => {
                if self.steps.lane != lane {
                    self.steps.step = None;
                }
                self.steps.lane = lane;
            }
            StepHit::Dial(None) => {}
            StepHit::LaneRemove(lane) => {
                let ops = sat_modules::euclid::remove_lane(doc, module, lane);
                if !ops.is_empty() {
                    self.edit("remove lane", ops);
                    if self.steps.lane >= lane && self.steps.lane > 0 {
                        self.steps.lane -= 1;
                    }
                    self.steps.step = None;
                }
            }
            StepHit::AddLane => {
                let lanes = sat_modules::euclid::lanes(m);
                let used: Vec<u8> = lanes.iter().map(|l| l.note).collect();
                // the next drum rack pad no lane plays, else a step above the last lane
                let track = doc.clips.get(&clip).map(|c| c.track);
                let pad = track
                    .and_then(|t| sat_modules::rack::of_track(doc, t))
                    .and_then(|r| sat_modules::rack::pads(r).into_iter().map(|p| p.note).find(|n| !used.contains(n)));
                let note = pad.unwrap_or_else(|| lanes.last().map_or(48, |l| l.note.saturating_add(1).min(127)));
                if let Some(ops) = sat_modules::euclid::add_lane(doc, module, note, 4) {
                    self.edit("add lane", ops);
                    self.steps.lane = lanes.len();
                    self.steps.step = None;
                }
            }
            StepHit::Page(i) => self.steps.page = i,
            StepHit::Knob(param) => {
                let target = ParamTarget::Module { module, param: param.into() };
                self.begin_drag(target, Axis::Vertical { travel: KNOB_TRAVEL }, double);
            }
            StepHit::Drop(key) => {
                if let Some((_, r)) = g.drops.iter().find(|(k, _)| *k == key) {
                    self.pick_choice(module, key, Point::new(r.x0, r.y1 + 2.0));
                }
            }
            StepHit::Mode => {
                let want_fixed = g.mode.is_some_and(|r| pt.x >= r.center().x);
                let ops = match (want_fixed, sat_modules::generating(m)) {
                    (true, true) => sat_modules::bake_at(doc, module, clip, self.steps.pass),
                    (false, false) => sat_modules::unbake(module),
                    _ => Vec::new(),
                };
                if !ops.is_empty() {
                    self.edit(if want_fixed { "bake" } else { "generate" }, ops);
                }
            }
            StepHit::Clear => {
                let ops = if g.editor == Editor::Euclid {
                    sat_modules::euclid::clear(doc, module, clip)
                } else {
                    sat_modules::clear_edits(doc, module, clip)
                };
                if !ops.is_empty() {
                    self.edit("clear edits", ops);
                }
            }
            StepHit::Bake => {
                if sat_modules::generating(m) {
                    self.edit("bake", sat_modules::bake_at(doc, module, clip, self.steps.pass));
                }
            }
            StepHit::Nothing => {}
        }
    }

    /// A pressed euclid step or step setting follows the pointer up and down.
    fn step_drag_to(&mut self) {
        let Some(mut d) = self.step_drag else { return };
        let dy = d.press.y - self.cursor.y;
        if !d.moved {
            if dy.abs() < 3.0 {
                return;
            }
            d.moved = true;
            self.history.begin_gesture(d.field.label());
        }
        self.step_drag = Some(d);
        let doc = self.history.doc();
        let Some(st) = sat_modules::euclid::step_state(doc, d.module, d.clip, d.lane, d.step) else { return };
        let pos = d.start + dy / STEP_TRAVEL;
        let mut e = d.field.set(st.edit, pos);
        if d.cell {
            // dragging a step's velocity plays it
            e.force = if st.generated { 0 } else { 1 };
        }
        let ops = sat_modules::euclid::set_step(doc, d.module, d.clip, e);
        if !ops.is_empty() {
            self.edit(d.field.label(), ops);
        }
    }

    fn end_step_drag(&mut self, d: StepDrag) {
        if d.moved {
            self.history.end_gesture();
            return;
        }
        let doc = self.history.doc();
        if d.cell {
            let ops = sat_modules::euclid::toggle(doc, d.module, d.clip, d.lane, d.step);
            self.edit("step", ops);
        } else if d.field == StepField::Ratchet
            && let Some(st) = sat_modules::euclid::step_state(doc, d.module, d.clip, d.lane, d.step)
        {
            let e = sat_doc::Step { ratchet: st.edit.ratchet % sat_doc::Step::MAX_RATCHET + 1, ..st.edit };
            self.edit("ratchet", sat_modules::euclid::set_step(doc, d.module, d.clip, e));
        }
    }

    /// A pressed ring follows the pointer round the circle, a step at a time.
    fn ring_drag_to(&mut self) {
        let Some(mut d) = self.ring_drag.clone() else { return };
        let at = d.dial.turns(self.cursor);
        let by = at - d.last;
        // the short way round, over the top too
        d.turned += by - by.round();
        d.last = at;
        let want = (d.turned * d.steps as f64).round() as i64;
        let step = want - d.done;
        let first = !d.moved && step != 0;
        d.moved |= first;
        d.done = want;
        let (module, clip, lane) = (d.module, d.clip, d.lane);
        self.ring_drag = Some(d);
        if first {
            self.history.begin_gesture("turn ring");
        }
        if step == 0 || !sat_modules::generating(&self.history.doc().modules[&module]) {
            return;
        }
        self.steps.step = None;
        let ops = sat_modules::euclid::turn(self.history.doc(), module, clip, lane, step);
        self.edit("turn ring", ops);
    }

    fn end_ring_drag(&mut self, d: RingDrag) {
        if d.moved {
            self.history.end_gesture();
        } else if d.picked {
            self.steps.step = Some(d.step);
            let ops = sat_modules::euclid::toggle(self.history.doc(), d.module, d.clip, d.lane, d.step);
            self.edit("step", ops);
        }
    }

    /// Shows `track`'s grid of `kind`, if it has one.
    fn open_grid(&mut self, track: Option<TrackId>, kind: ZoneKind) {
        let Some(t) = track else { return };
        let Some((_, g)) = patch::grid_kinds(self.history.doc(), t).into_iter().find(|(k, _)| *k == kind) else {
            return;
        };
        self.show_grid(g);
        self.focus_track(t);
    }

    /// Shows the patch with zone `g` in focus: a patch that was not on
    /// screen opens with all of it in view, one that was scrolls to the zone.
    fn show_grid(&mut self, g: sat_doc::ZoneId) {
        let doc = self.history.doc();
        let Some(track) = doc.zones.get(&g).map(|z| z.track) else { return };
        let same_track = match self.view {
            MainView::Grid(z) => doc.zones.get(&z).is_some_and(|z| z.track == track),
            _ => false,
        };
        self.grid_left = None;
        if !same_track {
            self.grid = PatchView::default();
            self.grid_fit = true;
        }
        self.grid.scroll = patch::jump(&patch::spans(doc, track), g);
        self.go(MainView::Grid(g));
    }

    /// Leaves the patch for the song.
    fn leave_grid(&mut self) {
        if let MainView::Grid(g) = self.view {
            self.grid_left = Some(g);
        }
        self.go(MainView::Arrange);
    }

    /// The kind of grid on screen, if one is.
    fn grid_kind(&self) -> Option<ZoneKind> {
        let MainView::Grid(g) = self.view else { return None };
        self.history.doc().zones.get(&g).map(|g| g.kind)
    }

    /// Selects `t`; a grid on screen follows to `t`'s grid of the same kind.
    fn select_track(&mut self, t: TrackId) {
        self.focus_track(t);
        self.track_focus = true;
        if let Some(kind) = self.grid_kind() {
            self.open_grid(Some(t), kind);
        }
    }

    /// Steps the selected track up or down. In a grid, it steps to the
    /// nearest track that has a grid of the same kind and shows that.
    fn step_track(&mut self, down: bool) {
        let doc = self.history.doc();
        let kind = self.grid_kind();
        let order: Vec<TrackId> = doc
            .tracks_in_order()
            .into_iter()
            .filter(|t| match kind {
                Some(k) => patch::grid_kinds(doc, *t).iter().any(|(gk, _)| *gk == k),
                None => doc.tracks[t].kind != TrackKind::Master,
            })
            .collect();
        if order.is_empty() {
            return;
        }
        let here = self.arrange.selected_track.and_then(|t| order.iter().position(|x| *x == t));
        let n = order.len();
        let next = match here {
            Some(i) if down => (i + 1) % n,
            Some(i) => (i + n - 1) % n,
            None => 0,
        };
        self.select_track(order[next]);
    }

    /// The grid a double-click on a track opens: a track's instrument, a bus's fx.
    fn open_track(&mut self, t: TrackId) {
        let kind = match self.history.doc().tracks.get(&t).map(|t| t.kind) {
            Some(TrackKind::Track) => ZoneKind::Instrument,
            _ => ZoneKind::Fx,
        };
        self.open_grid(Some(t), kind);
    }

    /// Deletes track `t` (and what is in it, a group's tracks too) as one
    /// undoable step, then selects the track that took its place, like Live.
    fn delete_track(&mut self, t: TrackId) {
        let doc = self.history.doc();
        if doc.tracks.get(&t).is_none_or(|x| x.kind == TrackKind::Master) {
            return;
        }
        let order: Vec<TrackId> =
            doc.tracks_in_order().into_iter().filter(|x| doc.tracks[x].kind != TrackKind::Master).collect();
        let at = order.iter().position(|x| *x == t).unwrap_or(0);
        // a grid of the deleted track moves to the next track's grid of that kind
        let grid_kind = match self.view {
            MainView::Grid(g) => {
                doc.zones.get(&g).filter(|g| g.track == t || doc.is_within(g.track, t)).map(|g| g.kind)
            }
            _ => None,
        };
        let name = doc.tracks[&t].name.clone();
        self.edit(&format!("delete track {name}"), vec![Op::RemoveTrack { id: t }]);
        self.fix_selection();
        let doc = self.history.doc();
        let left: Vec<TrackId> = order.into_iter().filter(|x| doc.tracks.contains_key(x)).collect();
        let next = left.get(at).or(left.get(at.wrapping_sub(1))).or(left.last()).copied();
        self.arrange.selected_track = None;
        match next {
            Some(n) => {
                self.focus_track(n);
                self.track_focus = true;
            }
            None => self.set_clip(None),
        }
        if let (Some(k), Some(n)) = (grid_kind, next) {
            let has = patch::grid_kinds(self.history.doc(), n).iter().any(|(gk, _)| *gk == k);
            self.open_grid(Some(n), if has { k } else { ZoneKind::Fx });
        }
        // the next track may have no patch (a VCA)
        if let MainView::Grid(g) = self.view
            && !self.history.doc().zones.contains_key(&g)
        {
            self.go(MainView::Arrange);
        }
    }

    /// Plays `note` on `track`'s instrument, as a key would.
    fn audition(&mut self, track: TrackId, note: u8) {
        if let Some(cmd) = self.playback.compiled.live(track, note, 0.8, true) {
            self.playback.send(cmd);
        }
        if let Some(cmd) = self.playback.compiled.live(track, note, 0.0, false) {
            self.playback.send(cmd);
        }
    }

    /// A press on the modulation card.
    fn press_mod_section(&mut self, hit: sat_ui::mod_inspector::ModHit, pt: Point, double: bool) {
        use sat_ui::mod_inspector::{Focus, ModHit};
        let Some(sec) = self.pop_layout.as_ref().and_then(|l| l.mods.clone()) else { return };
        let doc = self.history.doc();
        let set = |r: &ModRoute| vec![Op::SetModRoute { id: r.id, route: Some(r.clone()) }];
        match hit {
            ModHit::Add => {
                let zone = |m: &ModuleId| doc.modules.get(m).map(|m| m.zone);
                match sec.focus {
                    Focus::Knob(m, k) => {
                        if let Some(z) = zone(&m) {
                            self.pick_mod_source_for(z, m, Some(k), pt);
                        }
                    }
                    Focus::Source(m) => {
                        let first = doc
                            .modules
                            .get(&m)
                            .and_then(|x| {
                                sat_modules::ports(&x.kind).iter().find(|p| !p.input && p.kind == PortKind::Mod)
                            })
                            .map(|p| PortRef::new(m, p.key));
                        if let (Some(z), Some(src)) = (zone(&m), first) {
                            self.pick_mod_knob(z, None, src);
                        }
                    }
                }
            }
            ModHit::Remove(id) => self.edit("remove modulation", vec![Op::SetModRoute { id, route: None }]),
            ModHit::Polarity(id, polarity) => {
                if let Some(r) = doc.mod_routes.get(&id).filter(|r| r.polarity != polarity) {
                    let ops = set(&ModRoute { polarity, ..r.clone() });
                    self.edit("modulation polarity", ops);
                }
            }
            ModHit::Depth(id) => {
                let Some(r) = doc.mod_routes.get(&id).cloned() else { return };
                if double {
                    self.edit("modulation depth", set(&ModRoute { depth: patch::DEFAULT_DEPTH, ..r }));
                    return;
                }
                let travel = sec.rows.iter().find(|w| w.route == id).map_or(80.0, |w| w.depth.width() / 2.0);
                self.history.begin_gesture("modulation depth");
                // the drag is measured on the canvas
                let (from, zoom) = self.grid_layout.as_ref().map_or((pt, 1.0), |l| (l.to_world(pt), l.zoom));
                let travel = travel / zoom;
                self.grid_drag =
                    Some(PatchDrag::Depth { route: id, from, start: r.depth, travel, up: false, fresh: false });
            }
            ModHit::Via(id) => {
                let Some(r) = doc.mod_routes.get(&id) else { return };
                let outs: Vec<PortRef> =
                    patch::mod_sources(doc, r.zone, Some(r.module)).into_iter().filter(|o| *o != r.from).collect();
                let mut rows = vec![ctx::Row::Heading("scale by".into())];
                rows.push(ctx::item(if r.via.is_none() { "nothing  \u{2713}" } else { "nothing" }, "", Act::Pick(0)));
                for (i, o) in outs.iter().enumerate() {
                    let name = patch::source_name(doc, o);
                    let name = if r.via.as_ref() == Some(o) { format!("{name}  \u{2713}") } else { name };
                    rows.push(ctx::item(name, "", Act::Pick(i as u16 + 1)));
                }
                let at = sec.rows.iter().find(|w| w.route == id).map_or(pt, |w| Point::new(w.via.x0, w.via.y1 + 2.0));
                self.open_menu(rows, Target::Via(id, outs), at);
            }
            ModHit::Name(id) => {
                // the other end, selected in the patch
                if let Some(r) = doc.mod_routes.get(&id) {
                    match sec.focus {
                        Focus::Knob(..) => self.grid.selected = Some(r.from.module),
                        Focus::Source(_) => {
                            self.grid.selected = Some(r.module);
                        }
                    }
                }
            }
        }
    }

    /// Opens the menu of outputs that can modulate `module`'s knobs (or any
    /// knob on `zone`).
    fn pick_mod_source(&mut self, zone: sat_doc::ZoneId, module: Option<ModuleId>, at: Point) {
        match module {
            Some(m) => self.pick_mod_source_for(zone, m, None, at),
            None => {
                let doc = self.history.doc();
                let sources = patch::mod_sources(doc, zone, None);
                let mut rows = vec![ctx::Row::Heading("modulate from".into())];
                for (i, s) in sources.iter().enumerate() {
                    rows.push(ctx::item(patch::source_name(doc, s), "", ctx::Act::Pick(i as u16)));
                }
                self.open_menu(rows, Target::ModSource { zone, module: None, knob: None, sources }, at);
            }
        }
    }

    /// The source menu for `module`'s knobs (or straight for its `knob`).
    fn pick_mod_source_for(&mut self, zone: sat_doc::ZoneId, m: ModuleId, knob: Option<&'static str>, at: Point) {
        let module = Some(m);
        let doc = self.history.doc();
        let sources = patch::mod_sources(doc, zone, module);
        let mut rows = vec![ctx::Row::Heading("modulate from".into())];
        if sources.is_empty() {
            rows.push(ctx::off("no lfo, envelope or other source here", ""));
        }
        for (i, s) in sources.iter().enumerate() {
            rows.push(ctx::item(patch::source_name(doc, s), "", ctx::Act::Pick(i as u16)));
        }
        self.open_menu(rows, Target::ModSource { zone, module, knob, sources }, at);
    }

    /// Opens the menu of knobs `source` could move: `module`'s, or every
    /// module's on `zone`.
    fn pick_mod_knob(&mut self, zone: sat_doc::ZoneId, module: Option<ModuleId>, source: PortRef) {
        let doc = self.history.doc();
        let mut knobs = Vec::new();
        let mut rows = vec![ctx::Row::Heading(format!("{} moves", patch::source_name(doc, &source)))];
        let zones: Vec<_> = doc
            .zones
            .get(&zone)
            .and_then(|z| doc.tracks.get(&z.track))
            .map(|t| [t.source_zone, t.instrument_zone, t.fx_zones.front().copied()].into_iter().flatten().collect())
            .unwrap_or_else(|| vec![zone]);
        for m in zones
            .iter()
            .flat_map(|z| doc.modules_on(*z))
            .filter(|m| module.is_none_or(|t| t == m.id))
            .filter(|m| sat_modules::route_zone(doc, &source, m.id).is_some())
        {
            if m.kind == sat_modules::instrument::VOICE_OUT {
                continue;
            }
            for key in patch::mod_knobs(m) {
                let label = sat_modules::param_label(m, key);
                let done = doc.routes_to(m.id, key).any(|r| r.from == source);
                let text = if module.is_some() { label.to_string() } else { format!("{} \u{b7} {label}", m.name) };
                let text = if done { format!("{text}  \u{2713}") } else { text };
                rows.push(ctx::item(text, "", ctx::Act::Pick(knobs.len() as u16)));
                knobs.push((m.id, key));
            }
        }
        let at = self.cursor;
        self.open_menu(rows, Target::ModKnob { zone, source, knobs }, at);
    }

    /// Zooms the patch canvas by `factor`, keeping what is under the pointer
    /// there (about the canvas's top left when the pointer is elsewhere).
    fn zoom_grid(&mut self, factor: f64) {
        let Some(l) = self.grid_layout.as_ref() else { return };
        let at = if l.canvas.contains(self.cursor) { self.cursor } else { l.canvas.origin() };
        let z = (self.grid.zoom() * factor).clamp(patch::ZOOM_MIN, patch::ZOOM_MAX);
        let before = l.to_world(at);
        let after = l.canvas.origin() + (at - l.canvas.origin()) / z;
        let s = self.grid.scroll + (before - after);
        self.grid.scroll = Vec2::new(s.x.max(0.0), s.y.max(0.0));
        self.grid.zoom = z;
        self.grid_back = None;
    }

    /// Fits the whole patch on the canvas (f).
    /// Again: back to the view before.
    fn fit_grid(&mut self) {
        let Some(l) = self.grid_layout.as_ref() else { return };
        if let Some((z, s)) = self.grid_back.take() {
            self.grid.zoom = z;
            self.grid.scroll = s;
            return;
        }
        let (z, s) = patch::fit(self.history.doc(), l.track, l.canvas.size());
        self.grid_back = Some((self.grid.zoom(), self.grid.scroll));
        self.grid.zoom = z;
        self.grid.scroll = s;
    }

    /// Zooms to 100% with canvas point `at` (on screen) staying put.
    fn zoom_in_at(&mut self, at: Point) {
        let z = self.grid.zoom();
        if z >= 1.0 {
            return;
        }
        let saved = self.cursor;
        self.cursor = at;
        self.zoom_grid(1.0 / z);
        self.cursor = saved;
    }

    /// Space over the patch canvas: held, a drag pans; released without
    /// one, it plays or stops as usual. True when it took the key.
    fn space_key(&mut self, ev: &winit::event::KeyEvent) -> bool {
        if ev.logical_key != Key::Named(NamedKey::Space) || self.quick.typing.is_some() {
            return false;
        }
        match ev.state {
            ElementState::Pressed if self.space_pan.is_some() => true,
            ElementState::Pressed => {
                let over = self.grid_layout.as_ref().is_some_and(|l| l.canvas.contains(self.cursor));
                let free = matches!(self.view, MainView::Grid(_))
                    && over
                    && self.palette.is_none()
                    && self.context.is_none()
                    && !self.mods.control_key()
                    && !self.mods.super_key();
                if free {
                    self.space_pan = Some(false);
                }
                free
            }
            ElementState::Released => match self.space_pan.take() {
                Some(false) => {
                    self.key(&ev.logical_key);
                    true
                }
                Some(true) => {
                    if matches!(self.grid_drag, Some(PatchDrag::Pan { .. })) {
                        self.grid_drag = None;
                    }
                    true
                }
                None => false,
            },
        }
    }

    fn press_grid(&mut self, pt: Point, double: bool) {
        let Some(l) = self.grid_layout.clone() else { return };
        if self.space_pan.is_some() && l.canvas.contains(pt) {
            // space + drag pans, wherever it starts
            self.space_pan = Some(true);
            self.grid_drag = Some(PatchDrag::Pan { from: l.to_world(pt), start: self.grid.scroll });
            return;
        }
        let hit = l.hit(pt);
        if hit == PatchHit::Minimap {
            if let Some(m) = &l.minimap {
                self.grid.scroll = m.scroll_at(pt);
                self.grid_back = None;
            }
            self.grid_drag = Some(PatchDrag::Minimap);
            return;
        }
        // zoomed out, a double-click zooms back in where it lands
        if double
            && l.zoom < patch::COMPACT_BELOW
            && matches!(hit, PatchHit::Canvas | PatchHit::Module(_) | PatchHit::Header(_))
        {
            return self.zoom_in_at(pt);
        }
        // a click in another zone's region puts that zone in focus, where it is
        if l.canvas.contains(pt)
            && !matches!(hit, PatchHit::Pin(_) | PatchHit::Scope(_) | PatchHit::Look(_))
            && let Some((_, z)) = l.zone_at(self.history.doc(), pt).filter(|(k, _)| *k != l.kind)
        {
            self.view = MainView::Grid(z);
        }
        // a double-click on empty canvas searches the browser for a module
        if double && hit == PatchHit::Canvas {
            return self.search_browser();
        }
        // cards, cables and the dock are in canvas space; menus open on screen
        let (spt, pt) = (pt, l.to_world(pt));
        match hit {
            PatchHit::Place => self.open_places(l.track, Point::new(l.place.x0, l.place.y0)),
            PatchHit::Tidy => self.tidy_patch(l.track),
            PatchHit::Zoom => self.toggle_zoom(),
            PatchHit::Header(id) if self.mods.shift_key() => {
                // shift-click picks modules together
                if let Some(i) = self.grid.picked.iter().position(|m| *m == id) {
                    self.grid.picked.remove(i);
                } else {
                    if let Some(s) = self.grid.selected.filter(|s| *s != id && !self.grid.picked.contains(s)) {
                        self.grid.picked.push(s);
                    }
                    self.grid.picked.push(id);
                }
                self.grid.selected = Some(id);
            }
            PatchHit::Header(id) => {
                if !self.grid.picked.contains(&id) {
                    self.grid.picked.clear();
                }
                self.grid.selected = Some(id);
                self.edit_module(id, double);
                // the modules picked together move together
                let doc = self.history.doc();
                let ids = if self.grid.picked.is_empty() { vec![id] } else { self.grid.picked.clone() };
                let start: Vec<_> = ids.iter().filter_map(|m| doc.modules.get(m).map(|md| (*m, md.pos))).collect();
                self.history.begin_gesture("move module");
                self.grid_drag = Some(PatchDrag::Cards { from: pt + self.grid.scroll, start });
            }
            PatchHit::Out(id, key) => {
                let start = l.card(id).and_then(|c| c.outs.iter().find(|(k, _)| *k == key)).map_or(pt, |(_, p)| *p);
                let kind = patch::port_kind(self.history.doc(), id, key);
                self.grid.wire = Some((start, pt, kind));
                self.grid_drag = Some(PatchDrag::Wire {
                    from: PortRef::new(id, key),
                    kind,
                    start: start + self.grid.scroll,
                    detach: None,
                });
            }
            PatchHit::In(id, key) => {
                // pick the cable up off the input; dropping it elsewhere repatches or unplugs it
                let doc = self.history.doc();
                let to = PortRef::new(id, key);
                if let Some(k) = doc.cables.values().find(|k| k.to == to).cloned() {
                    let start = l.wires.iter().find(|w| w.cable == k.id).map_or(pt, |w| w.from);
                    let kind = patch::port_kind(doc, k.from.module, &k.from.port);
                    self.grid.wire = Some((start, pt, kind));
                    self.grid_drag = Some(PatchDrag::Wire {
                        from: k.from,
                        kind,
                        start: start + self.grid.scroll,
                        detach: Some(k.id),
                    });
                } else {
                    self.grid.selected = Some(id);
                }
            }
            PatchHit::Param(id, key) | PatchHit::Choice(id, key) | PatchHit::Dropdown(id, key)
                if self
                    .grid
                    .mapping
                    .as_ref()
                    .is_some_and(|s| sat_modules::route_zone(self.history.doc(), s, id).is_some())
                    && (l.is_knob(id, key) || l.moves_at(self.history.doc(), spt) == Some((id, key))) =>
            {
                // mapping mode: the drag sets how far the source moves this knob
                let Some(src) = self.grid.mapping.clone() else { return };
                let Some(zone) = sat_modules::route_zone(self.history.doc(), &src, id) else { return };
                self.grid.knob = Some((id, key));
                let had = self.history.doc().routes_to(id, key).find(|r| r.from == src).map(|r| (r.id, r.depth));
                self.history.begin_gesture("modulation depth");
                let (route, start, fresh) = match had {
                    Some((rid, d)) => (rid, d, false),
                    None => {
                        let rid = ModRouteId::new();
                        let r = ModRoute::new(rid, zone, src, id, key, 0.0);
                        self.edit("modulate", vec![Op::SetModRoute { id: rid, route: Some(r) }]);
                        (rid, 0.0, true)
                    }
                };
                self.grid_drag = Some(PatchDrag::Depth { route, from: pt, start, travel: 160.0, up: true, fresh });
            }
            PatchHit::Param(id, key) => {
                self.grid.selected = Some(id);
                let target = ParamTarget::Module { module: id, param: key.into() };
                let knob = l.is_knob(id, key);
                let axis = if knob {
                    Axis::Vertical { travel: 160.0 }
                } else {
                    Axis::Horizontal {
                        travel: l.card(id).and_then(|c| c.params.first()).map_or(150.0, |(_, r)| r.width()),
                    }
                };
                self.begin_drag(target, axis, double);
            }
            PatchHit::Choice(id, key) => {
                self.grid.selected = Some(id);
                let doc = self.history.doc();
                let n = match sat_modules::spec(&doc.modules[&id].kind, key).map(|s| s.unit) {
                    Some(sat_modules::Unit::Choice(names)) => names.len(),
                    _ => return,
                };
                let Some(k) = l.card(id).and_then(|c| c.face.iter().find(|k| k.key == key)) else { return };
                if k.ctl == sat_ui::face::Ctl::Uses {
                    let at = l.to_view(Point::new(k.rect.x0, k.rect.y1 + 2.0));
                    return self.open_pop(Pop::Setting(Place::Module(id)), at);
                }
                let target = ParamTarget::Module { module: id, param: key.into() };
                let value = k.choice_at(pt, n) as f32;
                if sat_modules::shared::base_value(doc, &target) != Some(value) {
                    self.edit("choose", vec![Op::SetValue { target, value }]);
                }
            }
            PatchHit::Dropdown(id, key) => {
                self.grid.selected = Some(id);
                if key == sat_ui::face::PRESET {
                    return self.press_preset(id, spt);
                }
                let at = l
                    .card(id)
                    .and_then(|c| c.face.iter().find(|k| k.key == key))
                    .map_or(spt, |k| l.to_view(Point::new(k.rect.x0, k.rect.y1 + 2.0)));
                self.pick_choice(id, key, at);
            }
            PatchHit::Graph(id) => {
                self.grid.selected = Some(id);
                let under = l.to_world(spt);
                let shown =
                    |k: &&sat_ui::face::Control| matches!(k.ctl, sat_ui::face::Ctl::Graph(_)) && k.rect.contains(under);
                let Some(g) = l.card(id).and_then(|c| c.face.iter().find(shown)).copied() else { return };
                if !self.press_shared_graph(id, g.ctl, g.rect, pt, spt, double) {
                    self.press_display(id, g, pt, double);
                }
            }
            PatchHit::Module(id) => {
                self.grid.selected = Some(id);
                self.edit_module(id, double);
            }
            PatchHit::ModDepth(route) => {
                let Some(r) = self.history.doc().mod_routes.get(&route).cloned() else { return };
                let travel = l.card(r.module).and_then(|c| c.params.first()).map_or(150.0, |(_, r)| r.width());
                if double {
                    // back to the default depth
                    let r = ModRoute { depth: patch::DEFAULT_DEPTH, ..r.clone() };
                    self.edit("modulation depth", vec![Op::SetModRoute { id: route, route: Some(r) }]);
                    return;
                }
                self.history.begin_gesture("modulation depth");
                self.grid_drag =
                    Some(PatchDrag::Depth { route, from: pt, start: r.depth, travel, up: false, fresh: false });
            }
            PatchHit::ModChip(id) => {
                self.grid.selected = Some(id);
                if let Some(i) = self.grid.open_mods.iter().position(|m| *m == id) {
                    self.grid.open_mods.remove(i);
                } else if self.history.doc().routes_to_module(id).next().is_some() {
                    self.grid.open_mods.push(id);
                } else {
                    // nothing to list yet: straight to adding one
                    self.grid.open_mods.push(id);
                    self.pick_mod_source(l.grid, Some(id), spt);
                }
            }
            PatchHit::ModAdd(id) => self.pick_mod_source(l.grid, Some(id), spt),
            PatchHit::ModRemove(route) => {
                self.edit("remove modulation", vec![Op::SetModRoute { id: route, route: None }]);
            }
            PatchHit::Map(id) => {
                let doc = self.history.doc();
                let first = doc
                    .modules
                    .get(&id)
                    .and_then(|m| sat_modules::ports(&m.kind).iter().find(|p| !p.input && p.kind == PortKind::Mod))
                    .map(|p| PortRef::new(id, p.key));
                self.grid.selected = Some(id);
                self.grid.mapping =
                    if self.grid.mapping.as_ref().is_some_and(|s| s.module == id) { None } else { first };
            }
            PatchHit::AddPad(id) => {
                self.grid.selected = Some(id);
                if let Some((_, ops)) = sat_modules::rack::add_pad(self.history.doc(), id) {
                    self.edit("add pad", ops);
                }
            }
            PatchHit::PadRemove(id, note) => {
                self.grid.selected = Some(id);
                let ops = sat_modules::rack::remove_pad(self.history.doc(), id, note);
                self.edit("remove pad", ops);
            }
            PatchHit::PadSound(id, note) => {
                // click for the next sound, shift-click for the previous
                self.grid.selected = Some(id);
                let ops = sat_modules::rack::step_sound(self.history.doc(), id, note, !self.mods.shift_key());
                self.edit("pad sound", ops);
                self.audition(l.track, note);
            }
            PatchHit::PadNote(id, note) => {
                self.grid.selected = Some(id);
                if double {
                    self.audition(l.track, note);
                } else {
                    self.history.begin_gesture("move pad");
                    self.grid_drag = Some(PatchDrag::PadNote { module: id, note, from: pt, start: note });
                }
            }
            PatchHit::PadKnob(id, note, part) => {
                self.grid.selected = Some(id);
                let travel = l.card(id).and_then(|c| c.pads.first()).map_or(44.0, |r| r.knobs[0].1.width() * 3.0);
                let target = ParamTarget::Module { module: id, param: sat_modules::rack::key(note, part) };
                self.begin_drag(target, Axis::Horizontal { travel }, double);
            }
            PatchHit::Sound(id) => {
                self.grid.selected = Some(id);
                let dialog = places::Dialog::new().set_title("Load a sound").add_filter("WAV audio", &["wav", "WAV"]);
                if let Some(path) = dialog.pick_file() {
                    self.load_sound(Some(id), l.grid, &path);
                }
            }
            PatchHit::Plugin(id) => {
                self.grid.selected = Some(id);
                self.press_plugin(id);
            }
            PatchHit::Bypass(id) => self.toggle_bypass(id),
            PatchHit::Rows(m) => {
                let ops = sat_ui::blockrow::toggle(self.history.doc(), m);
                self.arrange.hidden_lanes.remove(&l.track);
                self.edit("rows", ops);
            }
            PatchHit::Group(g) if double => self.toggle_group(g),
            PatchHit::GroupClose(g) => self.toggle_group(g),
            PatchHit::Group(g) => {
                let doc = self.history.doc();
                if let Some(grp) = doc.groups.get(&g) {
                    let start: Vec<(ModuleId, (f32, f32))> =
                        grp.members.iter().filter_map(|m| doc.modules.get(m).map(|md| (*m, md.pos))).collect();
                    self.grid.picked = grp.members.iter().copied().collect();
                    self.grid.selected = grp.members.front().copied();
                    self.history.begin_gesture("move group");
                    self.grid_drag = Some(PatchDrag::Cards { from: pt + self.grid.scroll, start });
                }
            }
            PatchHit::Pin(i) => {
                if let Some(t) = l.tiles.get(i) {
                    self.toggle_pin(&t.port);
                }
            }
            PatchHit::Look(Some(part)) => {
                let at = l.look.iter().flat_map(|b| &b.parts).find(|(p, _)| *p == part).map(|(_, r)| *r);
                self.press_look(None, part, at.unwrap_or_default());
            }
            PatchHit::Minimap | PatchHit::Scope(_) | PatchHit::Look(None) => {}
            PatchHit::Canvas => {
                self.grid.selected = None;
                self.grid.picked.clear();
                self.grid_drag = Some(PatchDrag::Pan { from: pt, start: self.grid.scroll });
            }
            PatchHit::Nothing => {}
        }
    }

    fn audio_drag_to(&mut self) {
        let Some(d) = self.audio_drag.clone() else { return };
        if let AudioDrag::AutoPoint { .. } | AudioDrag::AutoBend { .. } = d {
            return self.auto_edit_drag_to(d);
        }
        let Some(l) = self.layout.as_ref() else { return };
        let doc = self.history.doc();
        match d {
            AudioDrag::Comp { clip, take, origin, from, start } => {
                let Some(c) = doc.clips.get(&clip) else { return };
                let at = l.tick_at(self.cursor.x) - origin;
                let to = snap16(at);
                // under a sixteenth of travel it is still a click on one segment
                let after = if to == from {
                    comp_segment(&start, at, take, c.length)
                } else {
                    start.comped(from, to, take, c.length)
                };
                if c.audio.as_ref() != Some(&after) {
                    self.edit("comp", vec![Op::SetClipAudio { clip, audio: Some(after) }]);
                }
            }
            AudioDrag::Field { clip, field, from, start } => {
                let fine = if self.mods.shift_key() { 0.1 } else { 1.0 };
                let v = start + (from - self.cursor.y) * field.per_px() * fine;
                let v = field.stepped(v, self.mods.shift_key());
                if let Some(a) = sat_ui::audio_edit::with_value(doc, clip, field, v)
                    && doc.clips.get(&clip).and_then(|c| c.audio.as_ref()) != Some(&a)
                {
                    self.edit("audio region", vec![Op::SetClipAudio { clip, audio: Some(a) }]);
                }
            }
            AudioDrag::Pin { clip, index } => {
                let Some(c) = doc.clips.get(&clip) else { return };
                let Some(mut a) = c.audio.clone() else { return };
                let Some(w) = &a.warp else { return };
                let Some(at) = self.audio_layout.as_ref().map(|l| l.tick_at(self.cursor.x)) else { return };
                // on sixteenths unless shift is held
                let at = if self.mods.shift_key() { at.round() as i64 } else { (at / 240.0).round() as i64 * 240 };
                a.warp = Some(w.moved(index, Ticks(at)));
                if c.audio.as_ref() != Some(&a) && a.warp.as_ref().is_some_and(|w| w.valid()) {
                    self.edit("move pin", vec![Op::SetClipAudio { clip, audio: Some(a) }]);
                }
            }
            AudioDrag::Fade { clip, origin, out } => {
                let Some(c) = doc.clips.get(&clip) else { return };
                let Some(mut a) = c.audio.clone() else { return };
                let at = (l.tick_at(self.cursor.x) - origin).0;
                let len = c.length.0;
                if out {
                    a.fade_out = Ticks((len - at).clamp(0, len - a.fade_in.0));
                } else {
                    a.fade_in = Ticks(at.clamp(0, len - a.fade_out.0));
                }
                if c.audio.as_ref() != Some(&a) {
                    self.edit("fade", vec![Op::SetClipAudio { clip, audio: Some(a) }]);
                }
            }
            AudioDrag::AutoPoint { .. } | AudioDrag::AutoBend { .. } => {}
        }
    }

    /// Follows a drag in the automation clip editor.
    fn auto_edit_drag_to(&mut self, d: AudioDrag) {
        let Some(l) = self.auto_layout.clone() else { return };
        let doc = self.history.doc();
        let (clip, target, after) = match d {
            AudioDrag::AutoPoint { clip, target, index, points } => {
                let tick = l.tick_at(self.cursor.x);
                let tick = if self.mods.shift_key() { tick } else { arrange_edit::snap_round(tick, self.auto_snap()) };
                let value = automation::value_at(doc, &target, sat_ui::automation::pos_at(l.area, self.cursor.y));
                (clip, target, automation::move_point(&points, index, tick.min(l.len), value))
            }
            AudioDrag::AutoBend { clip, target, index, start, y, points } => {
                let rising = points.get(index + 1).zip(points.get(index)).is_some_and(|(b, a)| {
                    automation::pos_of(doc, &target, b.value) > automation::pos_of(doc, &target, a.value)
                });
                let bend = automation::bend_for(start, y - self.cursor.y, rising);
                let curve = if bend == 0.0 { sat_doc::Curve::Linear } else { sat_doc::Curve::Bend(bend) };
                (clip, target, automation::set_curve(&points, &[index], curve))
            }
            _ => return,
        };
        let now = doc.clips.get(&clip).and_then(|c| c.envelopes.get(&target));
        if now.is_none_or(|p| p.iter().ne(after.iter())) {
            self.edit("automation", vec![Op::SetClipEnvelope { clip, target, points: after.into() }]);
        }
    }

    /// The grid points snap to in the automation clip editor: the
    /// arrangement's, else sixteenths.
    fn auto_snap(&self) -> Option<Ticks> {
        Some(self.arrange.snap.unwrap_or(Ticks::sixteenths(1)))
    }

    /// A press in the automation clip editor.
    fn press_auto_edit(&mut self, l: sat_ui::auto_edit::AutoEditLayout, pt: Point, double: bool) -> bool {
        use sat_ui::auto_edit::AutoEditHit;
        let Some(hit) = l.hit(pt) else { return false };
        let (clip, target) = (l.clip, l.target.clone());
        let doc = self.history.doc();
        let points: Vec<Breakpoint> =
            doc.clips.get(&clip).and_then(|c| c.auto_points()).map_or_else(Vec::new, |p| p.iter().copied().collect());
        match hit {
            AutoEditHit::Point(i) if double => {
                let after = automation::remove(&points, i);
                self.edit("delete point", vec![Op::SetClipEnvelope { clip, target, points: after.into() }]);
            }
            AutoEditHit::Point(index) => {
                self.history.begin_gesture("move point");
                self.audio_drag = Some(AudioDrag::AutoPoint { clip, target, index, points });
            }
            AutoEditHit::Area { tick, .. } if self.mods.alt_key() => {
                let Some(index) = automation::segment_at(&points, tick) else { return true };
                let start = match points[index].curve {
                    sat_doc::Curve::Bend(b) => b,
                    _ => 0.0,
                };
                self.history.begin_gesture("bend");
                self.audio_drag = Some(AudioDrag::AutoBend { clip, target, index, start, y: pt.y, points });
            }
            AutoEditHit::Area { tick, pos } => {
                let tick = if self.mods.shift_key() { tick } else { arrange_edit::snap_round(tick, self.auto_snap()) };
                let value = automation::value_at(doc, &target, pos);
                let (after, index) = automation::insert(&points, tick.min(l.len), value);
                self.history.begin_gesture("add point");
                self.edit(
                    "add point",
                    vec![Op::SetClipEnvelope { clip, target: target.clone(), points: after.clone().into() }],
                );
                self.audio_drag = Some(AudioDrag::AutoPoint { clip, target, index, points: after });
            }
        }
        true
    }

    /// A new automation clip for `target`, four bars long and flat at the
    /// parameter's value, in its lane's slot in `scene`; selected, so the
    /// bottom panel shows it to draw in.
    fn new_auto_clip(&mut self, target: ParamTarget, scene: sat_doc::SceneId, points: Vec<Breakpoint>, len: Ticks) {
        let doc = self.history.doc();
        let Some((id, ops)) = arrange_edit::auto_clip_ops(doc, &target, len, points, Some(scene)) else { return };
        self.edit("automation clip", ops);
        self.select_clip(id);
        self.open_editor();
    }

    /// Pans the patch while a card or cable is held at its edge. When to
    /// look again, while it does.
    fn edge_pan(&mut self) -> Option<Instant> {
        const EDGE: f64 = 24.0;
        // screen px a second, right at the edge
        const SPEED: f64 = 700.0;
        if !matches!(self.grid_drag, Some(PatchDrag::Cards { .. } | PatchDrag::Wire { .. })) {
            self.edge_at = None;
            return None;
        }
        let r = self.grid_layout.as_ref()?.canvas;
        let push = |at: f64, lo: f64, hi: f64| ((at - (hi - EDGE)).max(0.0) - (lo + EDGE - at).max(0.0)) / EDGE;
        let v = Vec2::new(push(self.cursor.x, r.x0, r.x1), push(self.cursor.y, r.y0, r.y1));
        let v = Vec2::new(v.x.clamp(-1.0, 1.0), v.y.clamp(-1.0, 1.0));
        let now = Instant::now();
        let dt = self.edge_at.replace(now).map_or(0.0, |t| (now - t).as_secs_f64().min(0.05));
        let was = self.grid.scroll;
        let to = was + v * (SPEED * dt / self.grid.zoom());
        let to = Vec2::new(to.x.max(0.0), to.y.max(0.0));
        // nothing to do: off the edge, or at the end of the canvas
        if v == Vec2::ZERO || (to == was && dt > 0.0) {
            self.edge_at = None;
            return None;
        }
        self.grid.scroll = to;
        self.grid_drag_to();
        if let Some(g) = &self.gfx {
            g.window.request_redraw();
        }
        Some(now + Duration::from_millis(8))
    }

    fn grid_drag_to(&mut self) {
        let Some(d) = self.grid_drag.clone() else { return };
        let pt = self.grid_layout.as_ref().map_or(self.cursor, |l| l.to_world(self.cursor));
        match d {
            PatchDrag::Cards { from, start } => {
                let Some(track) = self.grid_layout.as_ref().map(|l| l.track) else { return };
                // `from` is on the canvas itself, so scrolling on the way counts
                let ops = patch::drag_ops(self.history.doc(), track, &start, pt + self.grid.scroll - from);
                if !ops.is_empty() {
                    self.edit("move module", ops);
                }
            }
            PatchDrag::Wire { start, kind, .. } => self.grid.wire = Some((start - self.grid.scroll, pt, kind)),
            PatchDrag::Minimap => {
                if let Some(m) = self.grid_layout.as_ref().and_then(|l| l.minimap.as_ref()) {
                    self.grid.scroll = m.scroll_at(self.cursor);
                }
            }
            PatchDrag::Pan { from, start } => {
                let s = start - (pt - from);
                self.grid.scroll = Vec2::new(s.x.max(0.0), s.y.max(0.0));
            }
            PatchDrag::Depth { route, from, start, travel, up, .. } => {
                let fine = if self.mods.shift_key() { 0.1 } else { 1.0 };
                let moved = if up { from.y - pt.y } else { pt.x - from.x };
                let depth = (start as f64 + moved / travel * fine).clamp(-1.0, 1.0) as f32;
                let depth = (depth * 1000.0).round() / 1000.0;
                if let Some(r) = self.history.doc().mod_routes.get(&route)
                    && r.depth != depth
                {
                    let r = ModRoute { depth, ..r.clone() };
                    self.edit("modulation depth", vec![Op::SetModRoute { id: route, route: Some(r) }]);
                }
            }
            PatchDrag::Handle { from, x, y } => self.drag_display(from, x, y, pt),
            PatchDrag::Groove { module, step, rect } => self.drag_groove(module, step, rect, pt),
            PatchDrag::PadNote { module, note, from, start } => {
                // eight pixels a semitone
                let to = (start as f64 + ((from.y - pt.y) / 8.0).round()).clamp(0.0, 127.0) as u8;
                if to != note {
                    let ops = sat_modules::rack::move_pad(self.history.doc(), module, note, to);
                    if !ops.is_empty() {
                        self.edit("move pad", ops);
                        self.grid_drag = Some(PatchDrag::PadNote { module, note: to, from, start });
                    }
                }
            }
        }
    }

    fn end_grid_drag(&mut self, d: PatchDrag) {
        self.grid.wire = None;
        // a new cable dropped on a knob of the patch modulates it
        if let PatchDrag::Wire { from, detach: None, .. } = &d
            && let Some(l) = self.grid_layout.as_ref()
            && let Some((module, key)) = l.moves_at(self.history.doc(), self.cursor)
            && let Some(zone) = sat_modules::route_zone(self.history.doc(), from, module)
        {
            let doc = self.history.doc();
            if doc.routes_to(module, key).any(|r| r.from == *from) {
                self.grid.knob = Some((module, key));
                return;
            }
            let id = ModRouteId::new();
            let route = ModRoute::new(id, zone, from.clone(), module, key, patch::DEFAULT_DEPTH);
            self.edit("modulate", vec![Op::SetModRoute { id, route: Some(route) }]);
            self.grid.knob = Some((module, key));
            return;
        }
        match d {
            PatchDrag::Depth { route, fresh: true, .. }
                if self.history.doc().mod_routes.get(&route).is_some_and(|r| r.depth == 0.0) =>
            {
                // a click in mapping mode that didn't move: no route after all
                self.edit("modulate", vec![Op::SetModRoute { id: route, route: None }]);
                self.history.end_gesture();
            }
            PatchDrag::Cards { .. }
            | PatchDrag::PadNote { .. }
            | PatchDrag::Groove { .. }
            | PatchDrag::Handle { .. }
            | PatchDrag::Depth { .. } => self.history.end_gesture(),
            // patching between ports (on a source grid: into a note processor's input)
            PatchDrag::Wire { from, detach, .. }
                if self.grid_layout.as_ref().is_some_and(|l| {
                    let doc = self.history.doc();
                    let zone = doc.modules.get(&from.module).and_then(|m| doc.zones.get(&m.zone));
                    zone.is_some_and(|z| z.kind != ZoneKind::Source) || l.input_near(self.cursor).is_some()
                }) =>
            {
                let doc = self.history.doc();
                let target = self.grid_layout.as_ref().and_then(|l| l.input_near(self.cursor));
                let ops = match target {
                    Some((m, key)) => {
                        match sat_modules::patch(doc, &from, &PortRef::new(m, key), detach) {
                            Some(ops) => ops,
                            // no fit: everything stays as it was
                            None => {
                                let plugin = doc
                                    .modules
                                    .get(&from.module)
                                    .is_some_and(|f| f.kind == sat_modules::instrument::PLUGIN_SYNTH);
                                return self.say(if plugin {
                                    "a plugin's sound can only go to the effects".into()
                                } else {
                                    "that cable can't go there: nothing would hear it, or it runs in a circle".into()
                                });
                            }
                        }
                    }
                    None => detach.map(|id| Op::Disconnect { id }).into_iter().collect(),
                };
                if !ops.is_empty() {
                    self.edit(if target.is_some() { "patch" } else { "unplug" }, ops);
                }
            }
            // dropped on nothing: a picked-up cable comes out
            PatchDrag::Wire { detach, .. } => {
                if let Some(id) = detach {
                    self.edit("unplug", vec![Op::Disconnect { id }]);
                }
            }
            PatchDrag::Pan { .. } | PatchDrag::Minimap => {}
        }
    }

    /// Source grid keys: delete removes the selected module, escape deselects.
    fn grid_key(&mut self, key: &Key) -> bool {
        if !matches!(self.view, MainView::Grid(_)) {
            return false;
        }
        match key {
            Key::Named(NamedKey::Delete | NamedKey::Backspace) => {
                let Some(id) = self.grid.selected.take() else { return false };
                // a closed group's card goes whole
                match self.history.doc().group_of(id).filter(|g| !g.open) {
                    Some(g) => {
                        let ops = g.members.iter().map(|m| Op::RemoveModule { id: *m }).collect();
                        self.grid.picked.clear();
                        self.edit("remove group", ops);
                    }
                    None => self.edit("remove module", vec![Op::RemoveModule { id }]),
                }
                true
            }
            Key::Named(NamedKey::Escape) if self.grid.mapping.is_some() => {
                self.grid.mapping = None;
                true
            }
            Key::Named(NamedKey::Escape) if self.grid.selected.is_some() => {
                self.grid.selected = None;
                true
            }
            Key::Named(NamedKey::Escape) => {
                self.leave_grid();
                true
            }
            // ctrl g groups the picked modules
            Key::Character(c) if (self.mods.control_key() || self.mods.super_key()) && c.eq_ignore_ascii_case("g") => {
                self.group_picked();
                true
            }
            Key::Character(c)
                if !(self.mods.control_key() || self.mods.super_key() || self.mods.alt_key())
                    && c.eq_ignore_ascii_case("f") =>
            {
                self.fit_grid();
                true
            }
            _ => false,
        }
    }

    /// Keys while the palette is open: type to filter, arrows to move,
    /// enter to run, escape to close.
    fn palette_key(&mut self, key: &Key) {
        let Some(v) = &mut self.palette else { return };
        let n = palette::matches(self.history.doc(), &v.query).len();
        match key {
            Key::Named(NamedKey::Escape) => self.palette = None,
            Key::Named(NamedKey::Enter) => {
                let i = v.index.min(n.saturating_sub(1));
                let a = palette::matches(self.history.doc(), &v.query).get(i).map(|e| e.action);
                self.palette = None;
                if let Some(a) = a {
                    self.run(a);
                }
            }
            Key::Named(NamedKey::ArrowDown) => {
                v.index = (v.index.min(n.saturating_sub(1)) + 1).min(n.saturating_sub(1))
            }
            Key::Named(NamedKey::ArrowUp) => v.index = v.index.min(n.saturating_sub(1)).saturating_sub(1),
            Key::Named(NamedKey::Backspace) => {
                v.query.pop();
                v.index = 0;
            }
            Key::Named(NamedKey::Space) => {
                v.query.push(' ');
                v.index = 0;
            }
            Key::Character(c) if !(self.mods.control_key() || self.mods.super_key()) => {
                v.query.push_str(c);
                v.index = 0;
            }
            Key::Character(c) if c.eq_ignore_ascii_case("k") => self.palette = None,
            _ => {}
        }
    }

    /// Runs a palette entry.
    fn run(&mut self, a: Action) {
        match a {
            Action::Arrange => self.go(MainView::Arrange),
            Action::Grid(t, kind) => self.open_grid(Some(t), kind),
            Action::Select(t) => self.select_track(t),
            Action::Panel(PanelView::Clip) => self.open_editor(),
            Action::Panel(p) => {
                self.panel = p;
                self.dock.open_panel();
            }
            Action::Dock(b) => self.toggle_dock(b),
            Action::Maximize => self.dock.toggle_zoom(Zoom::Panel),
            Action::Focus => self.dock.toggle_zoom(Zoom::Main),
            Action::PlayStop => {
                if !self.playback.playing {
                    self.new_take();
                }
                self.playback.toggle();
            }
            Action::Loop => self.toggle_loop(),
            Action::Tempo(v) => {
                let op = sat_ui::song::set_tempo(self.history.doc(), self.playback.playhead(), v as f32 / 100.0);
                self.edit("tempo", vec![op]);
            }
            Action::Key(key) => self.edit("song scale", vec![Op::SetKey { key }]),
            Action::Metronome => self.toggle_metronome(),
            Action::MidiMap => self.toggle_midi_map(),
            Action::Settings(s) => self.settings = Some(s),
            Action::Undo | Action::Redo => self.undo(a == Action::Redo),
            Action::Save => self.save(false),
            Action::Freeze(t) => self.toggle_freeze(t),
            Action::AddReady(i) => self.add_ready(i),
            Action::DeleteTrack(t) => self.delete_track(t),
            Action::NewProject => self.new_project(),
            Action::Open => self.open(),
            Action::SaveAs => self.save(true),
        }
        self.update_title();
    }

    /// Shows `v` in the bottom panel, or closes the panel when it shows there.
    /// Notes are edited in the patch, so the clip editor opens it.
    fn toggle_show(&mut self, v: PanelView) {
        if v == PanelView::Clip && !self.in_patch() && self.panel != v {
            return self.open_editor();
        }
        if self.panel == v && self.shell.is_some_and(|sl| sl.panel_open()) {
            return self.dock.toggle_panel();
        }
        self.panel = v;
        self.dock.open_panel();
    }

    /// Pins a scope of `port` to the panel, and shows it there, or takes it
    /// off.
    fn toggle_pin(&mut self, port: &PortRef) {
        let doc = self.history.doc();
        let on = sat_modules::signals::pinned(doc, port).is_none();
        let ops = sat_modules::signals::toggle_pin(doc, port, self.grid.look);
        self.edit(if on { "pin scope" } else { "unpin scope" }, ops);
        if on {
            self.panel = PanelView::Quick;
            self.dock.open_panel();
            self.quick.large = None;
            // it stands last: scroll it into view
            self.quick.scroll = f64::MAX;
        }
    }

    /// A click on `part` of the settings of the patch's scopes, or of the
    /// pinned one `of`, which stands at `r`.
    fn press_look(&mut self, of: Option<ModuleId>, part: signals::Part, r: Rect) {
        let doc = self.history.doc();
        if part == signals::Part::Freeze {
            let ports: Vec<PortRef> = match of {
                Some(m) => doc.modules.get(&m).and_then(|m| m.watch.clone()).into_iter().collect(),
                None => self.grid_layout.iter().flat_map(|l| l.tiles.iter().map(|t| t.port.clone())).collect(),
            };
            let keys: Vec<u64> = ports.iter().map(sat_modules::signals::port_key).collect();
            if keys.iter().any(|k| self.frozen.contains(k)) {
                self.frozen.retain(|k| !keys.contains(k));
            } else {
                self.frozen.extend(keys);
            }
            return;
        }
        match part.choices(self.look_of(of)) {
            Some((names, now)) => {
                let rows = names.iter().enumerate().map(|(i, n)| {
                    let label = if i == now { format!("{n}  ✓") } else { n.to_string() };
                    ctx::item(label, "", Act::Pick(i as u16))
                });
                self.open_list(rows.collect(), Point::new(r.x0, r.y1), Target::Look(of, part));
            }
            None => self.set_look(of, part, 0),
        }
    }

    fn look_of(&self, of: Option<ModuleId>) -> Look {
        match of {
            Some(m) => self.history.doc().modules.get(&m).map(Look::of).unwrap_or_default(),
            None => self.grid.look,
        }
    }

    /// Sets `part` of how scopes show their signals to its choice `i`.
    fn set_look(&mut self, of: Option<ModuleId>, part: signals::Part, i: u8) {
        let look = part.set(self.look_of(of), i);
        let Some(module) = of else {
            self.grid.look = look;
            return;
        };
        let target = |param: &str| sat_doc::ParamTarget::Module { module, param: param.into() };
        let ops = look.params().into_iter().map(|(k, value)| Op::SetValue { target: target(k), value }).collect();
        self.edit("scope settings", ops);
    }

    /// Opens the selected track's patch, or goes back to the song.
    fn toggle_patch(&mut self) {
        if matches!(self.view, MainView::Grid(_)) {
            return self.leave_grid();
        }
        // back to the patch just left, as it was
        let doc = self.history.doc();
        if let Some(g) = self
            .grid_left
            .filter(|g| doc.zones.get(g).is_some_and(|z| self.arrange.selected_track.is_none_or(|t| t == z.track)))
        {
            return self.go(MainView::Grid(g));
        }
        self.open_patch();
    }

    /// Opens the selected track's patch.
    fn open_patch(&mut self) {
        let doc = self.history.doc();
        let Some(t) = self.arrange.selected_track.or_else(|| doc.tracks_in_order().first().copied()) else { return };
        // a bus has no instrument: its fx
        let kinds = patch::grid_kinds(doc, t);
        let kind = [ZoneKind::Instrument, ZoneKind::Fx].into_iter().find(|k| kinds.iter().any(|(x, _)| x == k));
        if let Some(k) = kind {
            self.open_grid(Some(t), k);
        }
    }

    /// The tempo at the playhead.
    fn bpm(&self) -> f64 {
        self.history.doc().tempo_map().map_or(120.0, |m| m.bpm_at(self.playback.playhead()))
    }

    /// Dragging the tempo: a bpm every 3 px, hundredths with shift.
    fn tempo_drag_to(&mut self) {
        let Some((from, start)) = self.tempo_drag else { return };
        let d = (from.y - self.cursor.y) / 3.0;
        let bpm = if self.mods.shift_key() { start + d * 0.01 } else { (start + d).round() };
        // a press alone keeps the fraction
        if d.abs() < 1.0 || (bpm - self.bpm()).abs() < 0.005 {
            return;
        }
        let op = sat_ui::song::set_tempo(self.history.doc(), self.playback.playhead(), bpm as f32);
        self.edit("tempo", vec![op]);
    }

    /// The settings window's view of the app, on `section`.
    fn settings_view(&self, section: Section) -> SettingsView {
        let out = self.playback.output.as_ref();
        SettingsView {
            section,
            look: self.look,
            ui_scale: self.ui_scale,
            note_len: self.note_len,
            stop_returns: self.stop_returns,
            device: out.map_or(String::new(), |o| o.name.clone()),
            sample_rate: out.map_or(0.0, |o| o.sample_rate),
            latency_ms: out.map_or(0.0, |o| o.latency() * 1000.0),
            compensation: (self.playback.compiled.schedule.latency(), self.playback.compensation() * 1000.0),
            buffer: self.buffer,
            frames: out.map_or(0, |o| o.buffer),
            xruns: out.map_or(0, |o| o.health.xruns()),
            load: out.map_or(0.0, |o| o.health.load()),
            realtime: out.is_some_and(|o| o.health.realtime()),
            threads: self.playback.threads,
            running_threads: out.map_or(0, |o| o.threads),
            midi: self
                .playback
                .midi
                .ports
                .iter()
                .map(|p| sat_ui::settings::MidiPortView {
                    label: p.label.clone(),
                    on: p.on,
                    open: p.is_open(),
                    lit: p.lit(),
                    error: p.error.clone().unwrap_or_default(),
                })
                .collect(),
            midi_error: self.playback.midi.error.clone().unwrap_or_default(),
            mappings: self
                .history
                .doc()
                .midi_map
                .iter()
                .map(|(k, t)| {
                    (
                        format!("cc {} · ch {}", k.cc, k.channel + 1),
                        sat_ui::automation::full_name(self.history.doc(), t),
                    )
                })
                .collect(),
            metronome: self.playback.click.0,
            click_db: self.playback.click.1,
            count_in: self.count_in,
            rec_quantize: self.rec_quantize,
            overdub: self.overdub,
            midi_targets: {
                let doc = self.history.doc();
                live_tracks(doc, self.arrange.selected_track)
                    .into_iter()
                    .filter(|t| self.playback.compiled.player(*t).is_some())
                    .map(|t| doc.tracks[&t].name.clone())
                    .collect()
            },
        }
    }

    /// The settings worth keeping between runs.
    fn prefs(&self) -> prefs::Prefs {
        let mut dock = self.dock;
        dock.zoom = None;
        prefs::Prefs {
            look: self.look,
            ui_scale: self.ui_scale,
            snap: self.arrange.snap,
            launcher: self.arrange.launcher,
            timeline: self.arrange.timeline,
            note_len: self.note_len,
            stop_returns: self.stop_returns,
            buffer: self.buffer,
            threads: self.playback.threads,
            midi_inputs: self.playback.midi.choices().clone(),
            metronome: self.playback.click.0,
            click_db: self.playback.click.1,
            count_in: self.count_in,
            rec_quantize: self.rec_quantize,
            overdub: self.overdub,
            scopes: self.grid.look,
            folders: self.browse.folders.clone(),
            saved: self.browser.saved.clone(),
            dock,
        }
    }

    /// A press in the settings window.
    fn press_settings(&mut self, h: SettingsHit) {
        match h {
            SettingsHit::Outside | SettingsHit::Close => self.settings = None,
            SettingsHit::Section(s) => self.settings = Some(s),
            SettingsHit::Look(l) => {
                self.look = l;
                self.theme = sat_theme::Theme::of(l);
            }
            SettingsHit::Scale(k) => self.ui_scale = k,
            SettingsHit::ScaleDown => self.ui_scale = (self.ui_scale - 0.05).max(0.7),
            SettingsHit::ScaleUp => self.ui_scale = (self.ui_scale + 0.05).min(1.4),
            SettingsHit::ResetLayout => self.dock = Dock::default(),
            SettingsHit::NoteLen(n) => self.note_len = n,
            SettingsHit::StopReturns(b) => self.stop_returns = b,
            SettingsHit::Buffer(b) => {
                // not mid-take: the input is reopened with the output
                if b == self.buffer || self.rec.is_some() {
                    return;
                }
                self.buffer = b;
                self.input = None;
                self.input_failed = false;
                self.playback.reopen(self.history.doc(), b);
                // the fresh engine plays the arrangement
                self.session.clear();
            }
            SettingsHit::Threads(t) => {
                if t == self.playback.threads || self.rec.is_some() {
                    return;
                }
                self.playback.threads = t;
                self.input = None;
                self.input_failed = false;
                self.playback.reopen(self.history.doc(), self.buffer);
                self.session.clear();
            }
            SettingsHit::MidiInput(i, on) => self.playback.midi.set_on(i, on),
            SettingsHit::Unmap(i) => {
                if let Some(cc) = self.history.doc().midi_map.keys().nth(i).copied() {
                    self.edit("unmap knob", vec![Op::MapMidi { cc, target: None }]);
                }
            }
            SettingsHit::Metronome(on) => self.playback.set_click(on, self.playback.click.1),
            SettingsHit::ClickDb(db) => self.playback.set_click(self.playback.click.0, db),
            SettingsHit::CountIn(n) => self.count_in = n,
            SettingsHit::RecQuantize(q) => self.rec_quantize = q,
            SettingsHit::Overdub(b) => self.overdub = b,
            SettingsHit::Inside => return,
        }
        self.prefs().save();
    }

    /// Adds saved preset `n` to track `t`, each module in its own zone, and
    /// shows the patch with the new modules picked.
    fn add_preset(&mut self, n: usize, t: TrackId) {
        let Some(p) = self.presets.get(n).cloned() else { return };
        presets::ready(&p);
        let doc = self.history.doc();
        let (made, ops) = sat_modules::preset::place(doc, t, &p, |zone| patch::free_pos(doc, zone));
        let Some(first) = made.first().copied() else { return };
        let zone = doc.modules.get(&first).map(|m| m.zone);
        self.edit("add preset", ops);
        if let Some(z) = zone {
            self.show_grid(z);
        }
        self.grid.selected = Some(first);
        self.grid.picked = made;
        self.update_title();
    }

    /// Adds a track (with the default voice patch), group or return after
    /// the last of its kind at the top level, and selects it.
    fn add_track(&mut self, kind: sat_doc::TrackKind) {
        self.add_track_after(kind, None)
    }

    /// Adds a track or group right after `after` (in its group), or where
    /// [`App::add_track`] puts it; returns and VCAs go after their own.
    fn add_track_after(&mut self, kind: sat_doc::TrackKind, after: Option<TrackId>) {
        self.add_track_with(kind, after, |_, _| Vec::new());
    }

    /// [`App::add_track_after`], with `more` ops for the new track in the
    /// same undoable step.
    fn add_track_with(
        &mut self,
        kind: sat_doc::TrackKind,
        after: Option<TrackId>,
        more: impl FnOnce(&Document, TrackId) -> Vec<Op>,
    ) {
        use sat_doc::TrackKind;
        let doc = self.history.doc();
        let roots: Vec<TrackId> = doc.root.iter().copied().collect();
        let near = after
            .filter(|t| {
                !kind.top_level()
                    && doc.tracks.get(t).is_some_and(|x| matches!(x.kind, TrackKind::Track | TrackKind::Group))
            })
            .and_then(|t| sat_ui::tracks::position(doc, t));
        // tracks and groups before the returns, returns before the VCAs
        let index = roots
            .iter()
            .take_while(|t| match kind {
                TrackKind::Vca => true,
                TrackKind::Return => doc.tracks[t].kind != TrackKind::Vca,
                _ => !doc.tracks[t].kind.top_level(),
            })
            .count();
        let n = doc.tracks.values().filter(|t| t.kind == kind).count() + 1;
        let name = match kind {
            TrackKind::Group => format!("group {n}"),
            TrackKind::Return => format!("return {n}"),
            TrackKind::Vca => format!("vca {n}"),
            _ => format!("track {n}"),
        };
        let color = sat_doc::Color((doc.tracks.len() % 8) as u8);
        let (parent, index) = near.map_or((None, index), |(p, i)| (p, i + 1));
        let (id, op) = match kind {
            TrackKind::Track => Op::add_track(name, parent, index),
            _ => Op::add_bus(kind, name, parent, index),
        };
        let mut ops = Vec::new();
        let (ins, fx) = match &op {
            Op::AddTrack { grids, .. } => (grids.instrument, grids.fx),
            _ => unreachable!(),
        };
        ops.push(op);
        ops.push(Op::SetTrackColor { id, color });
        if let Some(ins) = ins {
            ops.extend(sat_modules::instrument::default_patch_ops(ins, &[]).0);
        }
        if kind.has_audio() {
            ops.extend(sat_modules::fx::chain(fx, &[]));
        }
        let mut staged = arrange_edit::Batch::new(doc);
        staged.push(ops.clone());
        ops.extend(more(staged.doc(), id));
        self.edit("add track", ops);
        self.focus_track(id);
        self.track_focus = true;
        self.update_title();
    }

    /// Adds a scene after the last one.
    /// Arrangement zoom keys (the main view focused): z zooms to the time
    /// selection or the selected clips (or the whole song), shift z fits
    /// the song, x goes back to the view before, = and - zoom in and out
    /// around the playhead, alt = and alt - make every row taller or
    /// shorter, alt 0 back to the default heights.
    fn zoom_key(&mut self, key: &Key) -> bool {
        let ctrl = self.mods.control_key() || self.mods.super_key();
        if ctrl || self.panel_focus || self.view != MainView::Arrange {
            return false;
        }
        let Key::Character(c) = key else { return false };
        let Some(l) = self.layout.clone() else { return false };
        let doc = self.history.doc();
        let c = c.to_lowercase();
        let alt = self.mods.alt_key();
        match c.as_str() {
            "=" | "+" | "≠" if alt => self.arrange.scale_heights(1.25),
            "-" | "_" | "–" if alt => self.arrange.scale_heights(0.8),
            "0" | "º" if alt => self.arrange.reset_heights(),
            "=" | "+" => {
                let x = l.x_of(self.playback.playhead()).clamp(l.timeline.x0, l.timeline.x1);
                self.arrange.zoom_at(1.5, x, l.timeline.x0);
            }
            "-" => {
                let x = l.x_of(self.playback.playhead()).clamp(l.timeline.x0, l.timeline.x1);
                self.arrange.zoom_at(1.0 / 1.5, x, l.timeline.x0);
            }
            "z" if !alt => {
                let range = self.arrange.time_sel.as_ref().filter(|t| t.is_range()).map(|t| (t.start, t.end));
                let clips = self
                    .arrange
                    .selection
                    .iter()
                    .filter_map(|p| doc.placements.get(p))
                    .map(|p| (p.start, p.start + p.length))
                    .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)));
                let (start, end) = match range.or(clips) {
                    Some(r) if !self.mods.shift_key() => r,
                    _ => sat_ui::arrange::song_span(doc),
                };
                self.arrange.zoom_to(start, end, l.timeline.width());
            }
            "x" if !alt => {
                self.arrange.zoom_out_back();
            }
            _ => return false,
        }
        true
    }

    fn add_scene(&mut self) {
        let n = self.history.doc().scenes.len();
        let id = sat_doc::SceneId::new();
        self.edit("add scene", vec![Op::AddScene { id, name: format!("scene {}", n + 1), index: n }]);
        self.update_title();
    }

    /// Shows or hides a docked area.
    fn toggle_dock(&mut self, b: DockButton) {
        match b {
            DockButton::Left => self.dock.toggle_side(Side::Left),
            DockButton::Panel => self.dock.toggle_panel(),
        }
    }

    /// The window's size in logical pixels.
    fn window_size(&self) -> (f64, f64) {
        let Some(g) = &self.gfx else { return (1440.0, 900.0) };
        let s = g.window.inner_size();
        let k = g.window.scale_factor() * self.ui_scale;
        (s.width as f64 / k, s.height as f64 / k)
    }

    fn dock_drag_to(&mut self) {
        let Some(h) = self.dock_drag else { return };
        let (w, hh) = self.window_size();
        self.dock.drag(h, self.cursor, w, hh);
        if h == Handle::Panel {
            // the editor shown keeps the height it was dragged to
            self.dock.remember(shell::panel_kind(
                self.history.doc(),
                self.panel,
                self.arrange.selected_clip,
                self.arrange.panel_source,
            ));
        }
    }

    fn toggle_loop(&mut self) {
        let mut r = self.history.doc().loop_range;
        r.enabled = !r.enabled;
        self.edit("loop", vec![Op::SetLoop { range: r }]);
    }

    fn undo(&mut self, redo: bool) {
        self.end_drag();
        let did = if redo { self.history.redo() } else { self.history.undo() };
        if did.is_some() {
            self.roll.selected.clear();
            self.playback.recompile(self.history.doc());
            self.fix_selection();
        }
    }

    fn key(&mut self, key: &Key) {
        if self.palette.is_some() {
            return self.palette_key(key);
        }
        // an open menu goes first: esc closes only it
        // (on a card, a name being typed is given up first)
        let naming = matches!(self.arrange.renaming, Some((Rename::Setting(..), _)));
        if matches!(key, Key::Named(NamedKey::Escape))
            && (self.context.take().is_some() || (!naming && self.pop.take().is_some()))
        {
            return;
        }
        let ctrl = self.mods.control_key() || self.mods.super_key();
        if self.settings.is_some() {
            if matches!(key, Key::Named(NamedKey::Escape)) || matches!(key, Key::Character(c) if ctrl && c == ",") {
                self.settings = None;
            }
            return;
        }
        if ctrl && matches!(key, Key::Character(c) if c == ",") {
            self.settings = Some(Section::Interface);
            return;
        }
        if self.typing_key(key) {
            return self.update_title();
        }
        if self.browser_key(key, ctrl) {
            return;
        }
        if (self.mods.control_key() || self.mods.super_key())
            && matches!(key, Key::Character(c) if c.eq_ignore_ascii_case("k"))
        {
            self.palette = Some(PaletteView::default());
            return;
        }
        if self.learn && matches!(key, Key::Named(NamedKey::Escape)) {
            self.learn = false;
            return self.update_title();
        }
        if self.midi_map.is_some() && matches!(key, Key::Named(NamedKey::Escape)) {
            self.midi_map = None;
            return self.update_title();
        }
        if (self.mods.control_key() || self.mods.super_key())
            && matches!(key, Key::Character(c) if c.eq_ignore_ascii_case("m"))
        {
            return self.toggle_midi_map();
        }
        // a name being typed takes every key
        if self.rename_key(key) || self.preset_key(key) || self.grid_key(key) {
            return self.update_title();
        }
        let ctrl = self.mods.control_key() || self.mods.super_key();
        match key {
            Key::Character(c) if ctrl && c.eq_ignore_ascii_case("b") => {
                return self.dock.toggle_side(Side::Left);
            }
            // interface scale, like a browser's zoom
            Key::Character(c) if ctrl && matches!(c.as_str(), "=" | "+" | "-" | "0") => {
                self.ui_scale = match c.as_str() {
                    "0" => UI_SCALE,
                    "-" => (self.ui_scale - 0.05).max(0.7),
                    _ => (self.ui_scale + 0.05).min(1.4),
                };
                return self.prefs().save();
            }
            Key::Named(NamedKey::Space) if ctrl => {
                // maximize the area under the pointer; again restores
                let over_panel = self.shell.is_some_and(|sl| sl.panel.contains(self.cursor));
                return self.dock.toggle_zoom(if over_panel { Zoom::Panel } else { Zoom::Main });
            }
            _ => {}
        }
        self.context = None;
        if self.slot_key(key) {
            return self.update_title();
        }
        // Delete on a selected track (its header or mixer strip
        // row was the last thing clicked) deletes the track; ctrl z brings it back
        if self.track_focus
            && !ctrl
            && matches!(key, Key::Named(NamedKey::Delete | NamedKey::Backspace))
            && self.arrange.selection.is_empty()
            && self.arrange.time_sel.is_none()
            && let Some(t) = self.arrange.selected_track
        {
            self.delete_track(t);
            return self.update_title();
        }
        if self.paste_notes(key)
            || self.section_key(key)
            || self.time_key(key)
            || self.zoom_key(key)
            || self.block_key(key)
            || self.arrange_key(key)
        {
            return self.update_title();
        }
        if self.roll_key(key) {
            return self.update_title();
        }
        let ctrl = self.mods.control_key() || self.mods.super_key();
        let shift = self.mods.shift_key();
        match key {
            Key::Named(NamedKey::Space) => self.toggle_play(shift),
            Key::Named(NamedKey::Home) => self.playback.locate(Ticks::ZERO),
            // (alt+tab and the like are the system's)
            Key::Named(NamedKey::Tab) if ctrl || self.mods.alt_key() => {}
            Key::Named(NamedKey::Tab) if !shift => self.toggle_patch(),
            Key::Named(NamedKey::Tab) => {
                // clip (in the patch), panel, mixer and round; a closed panel opens
                if self.shell.is_some_and(|sl| sl.panel_open()) {
                    self.panel = match self.panel {
                        PanelView::Clip => PanelView::Quick,
                        PanelView::Quick => PanelView::Mixer,
                        PanelView::Mixer if self.in_patch() => PanelView::Clip,
                        PanelView::Mixer => PanelView::Quick,
                    };
                }
                self.dock.open_panel();
            }
            Key::Character(c) if !ctrl && c == "1" => self.toggle_show(PanelView::Clip),
            Key::Character(c) if !ctrl && c == "2" => self.toggle_show(PanelView::Quick),
            Key::Character(c) if !ctrl && c == "3" => self.toggle_show(PanelView::Mixer),
            Key::Character(c) if !ctrl && c == "4" => self.toggle_patch(),
            Key::Character(c) if !ctrl && (c == "[" || c == "]") => self.step_track(c == "]"),
            Key::Named(NamedKey::ArrowUp | NamedKey::ArrowDown) if self.mods.alt_key() => {
                self.step_track(matches!(key, Key::Named(NamedKey::ArrowDown)));
            }
            Key::Character(c) if ctrl && c.eq_ignore_ascii_case("z") => self.undo(shift),
            Key::Character(c) if ctrl && !shift && c.eq_ignore_ascii_case("y") => self.undo(true),
            Key::Character(c) if ctrl && c.eq_ignore_ascii_case("s") => self.save(shift),
            Key::Character(c) if ctrl && c.eq_ignore_ascii_case("o") => self.open(),
            Key::Character(c) if ctrl && c.eq_ignore_ascii_case("n") => self.new_project(),
            Key::Character(c) if ctrl && !shift && c.eq_ignore_ascii_case("r") => self.rename_selected(),
            Key::Character(c) if !ctrl && c.eq_ignore_ascii_case("b") && self.roll_geom.is_some() => {
                self.roll.tool = if self.roll.tool == Tool::Draw { Tool::Select } else { Tool::Draw };
            }
            Key::Character(c) if ctrl && c.eq_ignore_ascii_case("q") => self.quit = true,
            Key::Character(c) if ctrl && c.eq_ignore_ascii_case("t") => {
                self.add_track_after(sat_doc::TrackKind::Track, self.arrange.selected_track)
            }
            Key::Character(c) if ctrl && !shift && c.eq_ignore_ascii_case("f") => self.search_browser(),
            Key::Character(c) if ctrl && c.eq_ignore_ascii_case("f") => {
                if let Some(t) = self.arrange.selected_track {
                    self.toggle_freeze(t);
                }
            }
            Key::Character(c) if !ctrl && c == "l" => self.toggle_loop(),
            Key::Character(c) if !ctrl && c == "c" => self.toggle_metronome(),
            Key::Character(c) if !ctrl && c == "r" => {
                if self.rec.is_some() {
                    self.stop_recording()
                } else {
                    self.start_recording()
                }
            }
            Key::Character(c) if !ctrl && (c == "m" || c == "s") => {
                if let Some(t) = self.arrange.selected_track {
                    let kind = self.history.doc().tracks[&t].kind;
                    let flag = if c == "m" { TrackFlag::Mute } else { TrackFlag::Solo };
                    if kind != TrackKind::Master || flag == TrackFlag::Mute {
                        self.toggle_flag(t, flag);
                    }
                }
            }
            _ => {}
        }
        self.update_title();
    }

    /// Zooms what is under the pointer by `k`, about the pointer: the patch,
    /// or the time of the song or of the region being edited.
    fn zoom_here(&mut self, k: f64) {
        if self.context.is_some() || self.pop_layout.as_ref().is_some_and(|l| l.rect.contains(self.cursor)) {
            return;
        }
        match self.shell.and_then(|sl| sl.slot_at(self.cursor)) {
            Some(Slot::Main) if self.in_patch() => self.zoom_grid(k),
            Some(Slot::Main) => {
                if let Some(l) = &self.layout {
                    self.arrange.zoom_at(k, self.cursor.x.max(l.timeline.x0), l.timeline.x0);
                }
            }
            Some(Slot::Panel) if self.panel == PanelView::Clip => {
                if let Some(g) = self.roll_geom.clone() {
                    self.zoom_roll(&g, k, self.cursor.x);
                } else if let Some((r, len)) = self.stretched() {
                    let pos = ((self.cursor.x - r.x0) / r.width().max(1.0)).clamp(0.0, 1.0);
                    self.roll.stretch = self.roll.stretch.zoomed(k, pos, len);
                }
            }
            _ => {}
        }
    }

    /// Where the audio or automation editor on screen draws its region, and
    /// the region's length.
    fn stretched(&self) -> Option<(vello::kurbo::Rect, f64)> {
        let audio = self.audio_layout.as_ref().map(|l| (l.wave, l.len));
        let (r, len) = audio.or_else(|| self.auto_layout.as_ref().map(|l| (l.area, l.len.0)))?;
        Some((r, len.max(1) as f64))
    }

    /// The wheel, the same everywhere: it scrolls, with shift sideways, with
    /// ctrl it zooms about the pointer, with alt it sizes rows.
    fn scroll(&mut self, dx: f64, dy: f64) {
        if let Some((m, _)) = &mut self.context {
            return m.scroll_by(-dy);
        }
        if self.pop_layout.as_ref().is_some_and(|l| l.rect.contains(self.cursor)) {
            return;
        }
        // some systems turn the wheel sideways themselves while shift is held
        let turned = if dy == 0.0 { dx } else { dy };
        let factor = (turned / 400.0).exp().clamp(0.5, 2.0);
        if self.mods.control_key() || self.mods.super_key() {
            return self.zoom_here(factor);
        }
        let alt = self.mods.alt_key();
        let (dx, dy) =
            if self.mods.shift_key() && !alt { (if dx.abs() > dy.abs() { dx } else { dy }, 0.0) } else { (dx, dy) };
        if matches!(self.view, MainView::Grid(_)) && self.shell.is_some_and(|sl| sl.arrange.contains(self.cursor)) {
            let z = self.grid.zoom();
            self.grid.scroll =
                Vec2::new((self.grid.scroll.x - dx / z).max(0.0), (self.grid.scroll.y - dy / z).max(0.0));
            // what is held stays under the pointer
            if matches!(self.grid_drag, Some(PatchDrag::Cards { .. } | PatchDrag::Wire { .. })) {
                self.grid_drag_to();
            }
            return;
        }
        if self.shell.and_then(|sl| sl.slot_at(self.cursor)) == Some(Slot::Left) {
            let max = self.browser_layout.as_ref().map_or(0.0, |b| b.max_scroll);
            self.browser.scroll = (self.browser.scroll - dy).clamp(0.0, max);
            return;
        }
        if let Some(sl) = self.shell
            && sl.panel.contains(self.cursor)
        {
            if self.panel == PanelView::Quick {
                let d = if dx.abs() > dy.abs() { dx } else { dy };
                let max = self.quick_layout.as_ref().map_or(0.0, |l| l.max_scroll);
                self.quick.scroll = (self.quick.scroll - d).clamp(0.0, max);
            } else if self.panel == PanelView::Mixer {
                let d = if dx.abs() > dy.abs() { dx } else { dy };
                let max = self.mixer.as_ref().map(|m| m.max_scroll).unwrap_or(0.0);
                self.mixer_scroll = (self.mixer_scroll - d).clamp(0.0, max);
            } else if let Some(g) = self.step_geom.clone().filter(|g| g.editor == Editor::Euclid) {
                if matches!(g.hit(self.cursor), StepHit::Dial(_)) && !alt {
                    // the wheel over the dial turns the selected lane's pulses (shift: rotation)
                    let k = if self.mods.shift_key() { "rot" } else { "hits" };
                    let param = sat_modules::euclid::key(g.lane, k);
                    let doc = self.history.doc();
                    let spec = sat_modules::spec(sat_modules::EUCLID, &param).unwrap();
                    let v = sat_modules::macros::value(doc, g.module, &param).unwrap_or(spec.default);
                    let d = if turned > 0.0 {
                        1.0
                    } else if turned < 0.0 {
                        -1.0
                    } else {
                        0.0
                    };
                    let mut nv = spec.clamp(v + d);
                    if k == "rot" {
                        let steps = sat_modules::euclid::Params::lane(&doc.modules[&g.module], g.lane).steps as f32;
                        nv = (v + d).rem_euclid(steps.max(1.0));
                    }
                    if nv != v {
                        let target = ParamTarget::Module { module: g.module, param };
                        self.edit(k, vec![Op::SetValue { target, value: nv }]);
                    }
                }
            } else if let Some(g) = self.roll_geom.clone() {
                let l = &g.layout;
                if alt {
                    // alt + wheel: taller or shorter rows
                    self.roll.row_h =
                        (self.roll.row_h * factor).clamp(piano_roll::ROW_H_RANGE.0, piano_roll::ROW_H_RANGE.1);
                } else if dx.abs() > dy.abs() {
                    if !l.fits() {
                        self.roll.zoom = Some(l.px_per_beat());
                        self.roll.x0 = Ticks((l.origin.0 as f64 - dx / l.px_per_tick).max(0.0) as i64);
                    }
                } else {
                    // wheel up shows higher notes, a row per 20 px (a trackpad
                    // gets there in small steps)
                    self.roll.wheel += dy / 20.0;
                    let rows = self.roll.wheel.round();
                    self.roll.wheel -= rows;
                    self.roll.lo = Some(l.scrolled(rows as i32));
                }
            } else if let Some((r, len)) = self.stretched()
                && dx.abs() > dy.abs()
            {
                self.roll.stretch = self.roll.stretch.scrolled(-dx / r.width().max(1.0), len);
            }
            return;
        }
        if alt {
            let k = factor;
            let row = self.layout.as_ref().and_then(|l| l.row_at(self.cursor.y).copied());
            if self.mods.shift_key() {
                // alt + shift + wheel: just the row under the pointer
                if let Some(r) = row {
                    let (lo, hi) = sat_ui::arrange::size_range(r.kind);
                    self.arrange.sizes.insert(r.size(), (r.clip_h * k).clamp(lo, hi));
                }
            } else if let Some(l) = &self.layout {
                // alt + wheel: every row taller or shorter, the pointer's row held still
                let old = self.arrange.track_h;
                self.arrange.scale_heights(k);
                let above = (self.cursor.y - l.timeline.y0 + self.arrange.scroll_y).max(0.0);
                let r = self.arrange.track_h / old;
                self.arrange.scroll_y = (self.arrange.scroll_y + above * (r - 1.0)).max(0.0);
            }
        } else if dx.abs() > dy.abs()
            && let Some(l) = self.layout.as_ref()
            && let Some(lr) = l.launcher.filter(|r| r.x0 <= self.cursor.x && self.cursor.x < r.x1)
        {
            // over the launcher: its scenes
            let all = self.history.doc().scenes.len() as f64 * l.slot_w + sat_ui::arrange::ADD_W;
            self.arrange.launch_x = (self.arrange.launch_x - dx).clamp(0.0, (all - lr.width()).max(0.0));
        } else if dx.abs() > dy.abs() {
            let ticks_per_px = 3840.0 / self.arrange.px_per_bar;
            self.arrange.origin = Ticks((self.arrange.origin.0 as f64 - dx * ticks_per_px).max(0.0) as i64);
        } else {
            self.arrange.scroll_y = (self.arrange.scroll_y - dy).max(0.0);
        }
    }

    /// The pointer has moved to `self.cursor`: drags what is held. Returns
    /// whether that shows.
    fn moved(&mut self) -> bool {
        let mut dirty = self.drag.is_some()
            || self.roll_drag.is_some()
            || self.grid_drag.is_some()
            || self.audio_drag.is_some()
            || self.chance_drag.is_some()
            || self.clip_drag.is_some()
            || self.block_drag.is_some()
            || self.sel_drag.is_some()
            || self.loop_drag.is_some()
            || self.view_drag.is_some()
            || self.section_drag.is_some()
            || self.scene_drag.is_some()
            || self.auto_drag.is_some()
            || self.step_drag.is_some()
            || self.ring_drag.is_some()
            || self.slot_drag.is_some()
            || self.browse.drag.is_some()
            || self.tempo_drag.is_some()
            || self.groove_drag.is_some()
            || self.quick_drag.is_some()
            || self.dock_drag.is_some();
        self.dock_drag_to();
        self.tempo_drag_to();
        self.drag_setting_step();
        self.drag_to();
        self.step_drag_to();
        self.ring_drag_to();
        self.clip_drag_to();
        self.block_drag_to();
        self.sel_drag_to();
        self.loop_drag_to();
        self.view_drag_to();
        self.section_drag_to();
        self.scene_drag_to();
        self.auto_drag_to();
        dirty |= self.update_cursor();
        self.audio_drag_to();
        self.chance_drag_to();
        self.roll_drag_to();
        self.grid_drag_to();
        self.quick_drag_to();
        dirty
    }

    /// The left button was let go.
    fn released(&mut self) {
        if self.live_chord.as_ref().is_some_and(|(_, _, key)| !key) {
            self.stop_chord();
        }
        self.release_held();
        self.dock_drag = None;
        if let Some((clip, from)) = self.slot_drag.take()
            && (self.cursor - from).hypot() > 4.0
        {
            self.drop_clip(clip);
        }
        self.drop_browser();
        self.end_drag();
        self.update_title();
    }

    fn quit(&mut self, el: &ActiveEventLoop) {
        if self.jobs.exporting() && !std::mem::replace(&mut self.quit_warned, true) {
            self.quit = false;
            return self.say("still exporting: quit again to stop it".into());
        }
        self.jobs.finish();
        self.end_drag();
        self.prefs().save();
        self.keep_unsaved();
        self.project.finish();
        el.exit();
    }

    fn toggle_metronome(&mut self) {
        let (on, db) = self.playback.click;
        self.playback.set_click(!on, db);
        self.prefs().save();
    }

    /// Tells the engine which instruments MIDI controllers play, when that
    /// changed (arming, monitoring, selection or a recompile).
    fn sync_live(&mut self) {
        let doc = self.history.doc();
        let nodes =
            live_tracks(doc, self.arrange.selected_track).into_iter().filter_map(|t| self.playback.compiled.player(t));
        let targets = sat_engine::LiveTargets::new(nodes);
        if self.playback.live_sent != Some(targets) && self.playback.handle.is_some() {
            self.playback.send(Command::LiveTargets(targets));
            self.playback.live_sent = Some(targets);
        }
    }

    /// Keeps sound going: reopens an output that went away, and starts
    /// tracks that ran away again.
    fn watch_audio(&mut self) {
        // (tests run the engine themselves)
        if !cfg!(test)
            && let Some(s) = self.playback.watch_output(self.history.doc(), self.buffer)
        {
            if self.rec.is_some() && self.playback.output.is_none() {
                // what was recorded so far is kept
                self.stop_recording();
            }
            // a fresh engine plays the arrangement, and hears a fresh input
            self.session.clear();
            self.input = None;
            self.input_failed = false;
            self.playback.trouble = Some(s);
        }
        if self.input.as_ref().is_some_and(|i| i.lost()) {
            if self.rec.is_some() {
                self.stop_recording();
            }
            self.input = None;
            self.input_failed = true;
            self.playback.trouble = Some("the audio input went away".into());
        }
        if let Some(s) = self.playback.restart_shut(self.history.doc()) {
            self.playback.trouble = Some(s);
        }
    }

    fn metering(&self) -> bool {
        // a monitored input moves its meters even while stopped
        self.levels.live() || (self.input.is_some() && monitored(self.history.doc()))
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.gfx.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title(format!("Signals · {}", self.project.name))
            .with_inner_size(LogicalSize::new(1440.0, 900.0))
            .with_min_inner_size(LogicalSize::new(900.0, 560.0));
        let window = Arc::new(el.create_window(attrs).expect("window"));
        let size = window.inner_size();
        let surface = pollster::block_on(self.ctx.create_surface(
            window.clone(),
            size.width.max(1),
            size.height.max(1),
            wgpu::PresentMode::AutoVsync,
        ))
        .expect("surface");
        let dev = &self.ctx.devices[surface.dev_id];
        let renderer = Renderer::new(
            &dev.device,
            RendererOptions { antialiasing_support: vello::AaSupport::area_only(), ..Default::default() },
        )
        .expect("renderer");
        eprintln!(
            "signals: {} · audio: {}",
            self.ctx.devices[surface.dev_id].adapter().get_info().name,
            self.playback.status
        );
        window.request_redraw();
        self.gfx = Some(Gfx { window, surface, renderer });
        self.offer_unsaved();
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, ev: WindowEvent) {
        self.guard(el, |app| app.on_event(el, ev));
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        self.guard(el, |app| app.on_wait(el));
    }
}

impl App {
    /// Runs `f`; if it panics, that one action is dropped and the app
    /// carries on.
    fn guard(&mut self, el: &ActiveEventLoop, f: impl FnOnce(&mut App)) {
        if !self.survive(f) {
            // it cannot go on: what was made is kept, and offered next time
            if catch_unwind(AssertUnwindSafe(|| self.keep_unsaved())).is_err() {
                // (what was being recorded is on disk by itself)
                self.rec = None;
                self.keep_unsaved();
            }
            self.project.finish();
            el.exit();
        }
    }

    /// Runs `f`, picking up after a panic in it. False if that failed too.
    fn survive(&mut self, f: impl FnOnce(&mut App)) -> bool {
        catch_unwind(AssertUnwindSafe(|| f(self))).is_ok()
            || catch_unwind(AssertUnwindSafe(|| self.after_panic())).unwrap_or(false)
    }

    /// Picks up after a panic: lets go of whatever was held and keeps the
    /// work on disk. When it goes on happening, first the views and then the
    /// last edits are taken back. False when nothing helps.
    fn after_panic(&mut self) -> bool {
        let now = Instant::now();
        self.panics.retain(|t| now.duration_since(*t) < Duration::from_secs(10));
        self.panics.push(now);
        let n = self.panics.len();
        self.let_go();
        self.keep_unsaved();
        match n {
            1 | 2 => {}
            3 => self.reset_views(),
            4..=8 if self.history.undo_label().is_some() => {
                self.history.undo();
                self.playback.recompile(self.history.doc());
                self.reset_views();
            }
            4..=8 => {}
            _ => return false,
        }
        self.say("something went wrong and the last action was dropped; your work is kept".into());
        if let Some(g) = &self.gfx {
            g.window.request_redraw();
        }
        true
    }

    /// Ends every drag, menu and card, wherever they were.
    fn let_go(&mut self) {
        self.dock_drag = None;
        self.tempo_drag = None;
        self.groove_drag = None;
        self.drag = None;
        self.roll_drag = None;
        self.step_drag = None;
        self.ring_drag = None;
        self.slot_drag = None;
        self.browse.drag = None;
        self.quick_drag = None;
        self.chance_drag = None;
        self.grid_drag = None;
        self.audio_drag = None;
        self.clip_drag = None;
        self.block_drag = None;
        self.sel_drag = None;
        self.loop_drag = None;
        self.view_drag = None;
        self.section_drag = None;
        self.scene_drag = None;
        self.auto_drag = None;
        self.space_pan = None;
        self.held = None;
        self.capture_target = None;
        self.context = None;
        self.pop = None;
        self.palette = None;
        self.settings = None;
        self.quick.typing = None;
        self.arrange.renaming = None;
        self.history.end_gesture();
    }

    /// The song view as the app starts with it.
    fn reset_views(&mut self) {
        self.arrange = ArrangeState::default();
        self.roll = RollView::default();
        self.steps = StepView::default();
        self.grid = PatchView::default();
        self.go(MainView::Arrange);
        self.panel = PanelView::Quick;
    }

    fn on_event(&mut self, el: &ActiveEventLoop, ev: WindowEvent) {
        let mut dirty = true;
        match ev {
            WindowEvent::CloseRequested => self.quit(el),
            WindowEvent::RedrawRequested => {
                self.redraw();
                dirty = false;
            }
            WindowEvent::Resized(_) => {}
            WindowEvent::ModifiersChanged(m) => self.mods = m.state(),
            WindowEvent::CursorMoved { position, .. } => {
                let scale = self.gfx.as_ref().map(|g| g.window.scale_factor()).unwrap_or(1.0) * self.ui_scale;
                self.cursor = Point::new(position.x / scale, position.y / scale);
                dirty = self.moved();
            }
            WindowEvent::MouseInput { state: ElementState::Pressed, button: MouseButton::Right, .. } => {
                self.right_press();
                self.update_title();
            }
            WindowEvent::MouseInput { state, button: MouseButton::Middle, .. } => {
                // the middle button pans the patch
                if let (MainView::Grid(_), Some(l)) = (self.view, self.grid_layout.as_ref()) {
                    if state == ElementState::Pressed && l.canvas.contains(self.cursor) {
                        self.grid_drag =
                            Some(PatchDrag::Pan { from: l.to_world(self.cursor), start: self.grid.scroll });
                    } else if state == ElementState::Released && matches!(self.grid_drag, Some(PatchDrag::Pan { .. })) {
                        self.grid_drag = None;
                    }
                }
            }
            WindowEvent::MouseInput { state, button: MouseButton::Left, .. } => match state {
                ElementState::Pressed => self.press(),
                ElementState::Released => self.released(),
            },
            // a release over another window never comes
            WindowEvent::Focused(on) => {
                if !on {
                    self.release_held();
                }
                let grabbed = !on && self.playback.hosts.grabbed();
                if let Some(g) = self.gfx.as_ref().filter(|_| grabbed) {
                    g.window.focus_window();
                    return;
                }
                // plugin windows stay over this one, not over other programs
                self.playback.hosts.front(on);
            }
            WindowEvent::CursorLeft { .. } => dirty = false,
            WindowEvent::MouseWheel { delta, .. } => {
                let (dx, dy) = match delta {
                    MouseScrollDelta::LineDelta(x, y) => (x as f64 * 40.0, y as f64 * 40.0),
                    MouseScrollDelta::PixelDelta(p) => (p.x, p.y),
                };
                self.scroll(dx, dy);
            }
            WindowEvent::PinchGesture { delta, .. } => {
                // (a pinch can end in no number)
                if delta.is_finite() {
                    self.zoom_here((1.0 + delta).clamp(0.5, 2.0));
                }
            }
            WindowEvent::DroppedFile(path) => self.bring_in(&path),
            WindowEvent::KeyboardInput { event, .. } if self.chord_key(&event) => {}
            WindowEvent::KeyboardInput { event, .. } if self.space_key(&event) => {}
            WindowEvent::KeyboardInput { event, .. }
                if event.state == ElementState::Pressed
                    && (!event.repeat || self.quick.typing.is_some() || self.browser_repeats(&event.logical_key)) =>
            {
                self.key(&event.logical_key);
            }
            _ => dirty = false,
        }
        if dirty && let Some(g) = &self.gfx {
            g.window.request_redraw();
        }
    }

    /// Between events: what plays, records or is due.
    fn on_wait(&mut self, el: &ActiveEventLoop) {
        if self.quit {
            return self.quit(el);
        }
        let ccs = self.playback.midi.take_ccs();
        let moved = !ccs.is_empty();
        self.on_ccs(ccs);
        if self.cc_gesture.is_some_and(|t| t.elapsed() >= CC_IDLE) {
            self.end_cc_gesture();
        }
        let midi_changed = self.playback.midi.poll() || moved;
        let lit = self.playback.midi.lit();
        let lights = midi_changed || lit != std::mem::replace(&mut self.playback.midi_lit_drawn, lit);
        if (self.playback.check_health() || lights)
            && let Some(g) = &self.gfx
        {
            g.window.request_redraw();
        }
        self.sync_live();
        self.watch_audio();
        if let Some(t) = self.playback.trouble.take() {
            self.say(t);
            if let Some(g) = &self.gfx {
                g.window.request_redraw();
            }
        }
        if self.notice.as_ref().is_some_and(|n| n.1.elapsed() >= NOTICE) {
            self.notice = None;
            if let Some(g) = &self.gfx {
                g.window.request_redraw();
            }
        }
        if self.playback.take_stretched(self.history.doc())
            && let Some(g) = &self.gfx
        {
            g.window.request_redraw();
        }
        if self.take_jobs()
            && let Some(g) = &self.gfx
        {
            g.window.request_redraw();
        }
        if !self.jobs.exporting() {
            self.quit_warned = false;
        }
        let drawn = self.jobs.now().map(|n| (n.1 * 100.0) as u32);
        if drawn != std::mem::replace(&mut self.job_drawn, drawn)
            && let Some(g) = &self.gfx
        {
            g.window.request_redraw();
        }
        let (plugs, plugs_at) = self.run_plugins();
        if plugs && let Some(g) = &self.gfx {
            g.window.request_redraw();
        }
        self.run_session();
        let browsing = [self.browse_tick(), self.edge_pan(), plugs_at].into_iter().flatten().min();
        let v = self.history.version();
        if self.drag.is_none() && self.project.autosave(self.history.doc(), self.playback.pool.sounds(), v, false) {
            self.update_title();
        }
        // while playing or meters are falling, redraw at display rate; otherwise
        // sleep until input or the next autosave
        if self.playback.playing || self.metering() {
            if let Some(g) = &self.gfx {
                g.window.request_redraw();
            }
            let next = self.last_frame + Duration::from_millis(8);
            el.set_control_flow(ControlFlow::WaitUntil(browsing.map_or(next, |b| b.min(next))));
        } else {
            // wake for the next autosave, the MIDI port scan and the
            // activity light going out
            let midi = &self.playback.midi;
            let light = midi.last_activity.map(|t| t + midi::LIGHT).filter(|t| *t > Instant::now());
            let idle = self.cc_gesture.map(|t| t + CC_IDLE);
            // and look for stretched audio still being rendered
            let audio = (self.playback.stretches.waiting() > 0).then(|| Instant::now() + Duration::from_millis(30));
            let notice = self.notice.as_ref().map(|n| n.1 + NOTICE);
            let job = self.jobs.busy().then(|| Instant::now() + Duration::from_millis(50));
            let wakes =
                [self.project.next_autosave(v), Some(midi.next_wake()), light, idle, audio, notice, browsing, job];
            let at = wakes.into_iter().flatten().min();
            el.set_control_flow(at.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
        }
    }
}

/// The menu for a track (its header or mixer strip row).
fn header_menu(doc: &Document, t: TrackId) -> Vec<ctx::Row> {
    let kind = doc.tracks[&t].kind;
    let master = kind == TrackKind::Master;
    let can = |b: bool, label, hint, act| if b { ctx::item(label, hint, act) } else { ctx::off(label, hint) };
    vec![
        can(!master, "rename", "ctrl r", Act::RenameTrack),
        can(!master, "colour", "", Act::ColorTrack),
        can(!master, "duplicate track", "", Act::DuplicateTrack),
        can(!master, "delete track", "del", Act::DeleteTrack),
        ctx::Row::Line,
        ctx::item("add track below", "ctrl t", Act::AddTrack),
        ctx::item("add group", "", Act::AddGroup),
        ctx::item("add return", "", Act::AddReturn),
        ctx::item("add vca", "", Act::AddVca),
        ctx::Row::Line,
        can(sat_ui::tracks::move_by(doc, t, false).is_some(), "move up", "", Act::MoveUp),
        can(sat_ui::tracks::move_by(doc, t, true).is_some(), "move down", "", Act::MoveDown),
        ctx::Row::Line,
        can(matches!(kind, TrackKind::Track | TrackKind::Group), "show automation", "", Act::Automation),
        can(matches!(kind, TrackKind::Track | TrackKind::Group), "automate a parameter…", "", Act::AddLane),
        can(kind == TrackKind::Track, "freeze / unfreeze", "ctrl shift f", Act::Freeze),
        can(kind.takes_vca(), "vca…", "", Act::AssignVca),
        can(kind.has_audio(), "open its patch", "double-click", Act::OpenTrack),
    ]
}

/// The menu that puts track `t` on a VCA, and the VCAs it lists.
fn vca_menu(doc: &Document, t: TrackId) -> (Vec<ctx::Row>, Vec<TrackId>) {
    let vcas = sat_ui::tracks::vcas(doc);
    let on = doc.tracks[&t].vca;
    let row = |label: &str, on: bool, n: usize| {
        if on { ctx::off(label, "now") } else { ctx::item(label, "", Act::Pick(n as u16)) }
    };
    let mut rows = vec![ctx::Row::Heading(format!("{} · vca", doc.tracks[&t].name)), row("none", on.is_none(), 0)];
    rows.extend(vcas.iter().enumerate().map(|(i, v)| row(&doc.tracks[v].name, on == Some(*v), i + 1)));
    rows.push(ctx::Row::Line);
    rows.push(row("new vca", false, vcas.len() + 1));
    (rows, vcas)
}

/// The menu for track `t`'s send to `ret`.
fn send_menu(doc: &Document, t: TrackId, ret: TrackId) -> Vec<ctx::Row> {
    let send = doc.tracks[&t].sends.iter().find(|s| s.target == ret);
    let has_lane = automation::lane_of(doc, &ParamTarget::SendLevel { track: t, target: ret }).is_some();
    let can = |b: bool, label, act| if b { ctx::item(label, "", act) } else { ctx::off(label, "") };
    let pre = if send.is_some_and(|s| s.pre_fader) { "take it after the fader" } else { "take it before the fader" };
    vec![
        ctx::Row::Heading(automation::send_name(doc, ret)),
        if has_lane { ctx::off("automate", "added") } else { ctx::item("automate", "", Act::AddLane) },
        can(send.is_some(), pre, Act::SendPre),
        ctx::Row::Line,
        can(send.is_some(), "remove send", Act::RemoveSend),
    ]
}

/// The sounds of a project bundle; ones that cannot be read are reported
/// and their samplers stay silent.
/// The sounds of `doc`, and the names of those that could not be read.
fn load_sounds(bundle: &Path, doc: &Document) -> (sat_disk::Pool, Vec<String>) {
    let mut pool = sat_disk::Pool::new();
    let missing = pool.load(bundle, doc).into_iter().map(|(name, e)| {
        eprintln!("sound {name} is missing: {e}");
        name
    });
    let missing = missing.collect();
    (pool, missing)
}

/// Says which sounds are missing, if any.
fn missing_sounds(names: &[String]) -> Option<String> {
    let (n, first) = (names.len(), names.first()?);
    Some(match n {
        1 => format!("the sound {first} is missing: what plays it is silent"),
        _ => format!("{n} sounds are missing ({first} and others): what plays them is silent"),
    })
}

/// Command line: an optional project bundle, and export flags.
#[derive(Default)]
struct Args {
    project: Option<PathBuf>,
    export: Option<PathBuf>,
    /// A folder for stems.
    stems: Option<PathBuf>,
    /// Every track as a stem, not groups as one.
    tracks: bool,
    span: Option<export::Span>,
    rate: Option<f64>,
}

fn parse_args() -> Result<Args, String> {
    let mut a = Args::default();
    let mut it = std::env::args_os().skip(1);
    while let Some(arg) = it.next() {
        match arg.to_str() {
            Some("--export") => a.export = Some(it.next().ok_or("--export needs a file")?.into()),
            Some("--stems") => a.stems = Some(it.next().ok_or("--stems needs a folder")?.into()),
            Some("--tracks") => a.tracks = true,
            Some("--loop") => a.span = Some(export::Span::Loop),
            Some("--rate") => {
                let v = it.next().ok_or("--rate needs a number")?;
                let r: f64 = v.to_str().and_then(|v| v.parse().ok()).ok_or("--rate needs a number")?;
                if !(8_000.0..=384_000.0).contains(&r) {
                    return Err(format!("--rate {r} is out of range"));
                }
                a.rate = Some(r);
            }
            Some(f) if f.starts_with("--") => return Err(format!("unknown option {f}")),
            _ if a.project.is_none() => a.project = Some(arg.into()),
            _ => return Err("more than one project given".into()),
        }
    }
    if a.export.is_none() && a.stems.is_none() && (a.span.is_some() || a.rate.is_some()) {
        return Err("--loop and --rate go with --export or --stems".into());
    }
    if a.stems.is_none() && a.tracks {
        return Err("--tracks goes with --stems".into());
    }
    Ok(a)
}

fn main() {
    // a plugin host process: the app re-runs itself to host each plugin
    if std::env::args().nth(1).as_deref() == Some("--plughost") {
        std::process::exit(sat_plug::host::main(std::env::args().skip(2).collect()));
    }
    recover::log_panics();
    let args = parse_args().unwrap_or_else(|e| {
        eprintln!(
            "signals: {e}\nusage: signals [--export out.wav] [--stems folder [--tracks]] [--loop] [--rate hz] [project.signals]"
        );
        std::process::exit(2);
    });
    let arg = args.project.clone();
    let mut missing = Vec::new();
    let (doc, project, selected, pool) = match &arg {
        Some(p) => {
            let mut project = Project::new(None, project::name_of(p), 0);
            let doc = project.open(p, 0).unwrap_or_else(|e| {
                eprintln!("cannot open {}: {e}", p.display());
                std::process::exit(1);
            });
            let first = doc.clips.keys().next().copied();
            let (pool, names) = load_sounds(p, &doc);
            missing = names;
            (doc, project, first, pool)
        }
        None => {
            let d = sat_ui::demo::demo();
            (d.doc, Project::new(None, "demo set".into(), 0), Some(d.selected), d.sounds)
        }
    };
    if args.export.is_some() || args.stems.is_some() {
        let span = args.span.unwrap_or(export::Span::Song);
        let rate = args.rate.unwrap_or(FALLBACK_RATE);
        let plugins = plugins::Hosts::for_render(&doc, rate);
        let (stretches, progress) = (sat_compile::Stretches::new(), sat_compile::Progress::new());
        let done = |r: Result<String, String>| match r {
            Ok(what) => eprintln!("exported {what} at {rate} Hz)"),
            Err(e) => {
                eprintln!("signals: export failed: {e}");
                std::process::exit(1);
            }
        };
        if let Some(out) = &args.export {
            let r = export::export(&doc, pool.sounds(), &plugins, &stretches, rate, span, out, &progress);
            done(r.map(|secs| format!("{} ({secs:.1} s", out.display())));
        }
        if let Some(dir) = &args.stems {
            let stems = if args.tracks { sat_compile::Stems::Tracks } else { sat_compile::Stems::Groups };
            // plugins start afresh, as they do for the mix
            let plugins = plugins::Hosts::for_render(&doc, rate);
            let r = export::export_stems(&doc, pool.sounds(), &plugins, &stretches, rate, span, stems, dir, &progress);
            done(r.map(|(n, secs)| format!("{n} stems to {} ({secs:.1} s", dir.display())));
        }
        return;
    }
    let mut app = App::new(doc, project, selected, pool);
    app.scan_folders();
    app.find_plugins();
    states::sweep();
    if let Some(s) = missing_sounds(&missing) {
        app.say(s);
    }
    let el = EventLoop::new().expect("event loop");
    let proxy = el.create_proxy();
    app.playback.midi.set_waker(move || {
        let _ = proxy.send_event(());
    });
    el.run_app(&mut app).expect("run");
    drop(app);
    states::clear();
}

#[cfg(test)]
mod tests {
    use super::*;
    use sat_doc::{Op, TrackFlag, apply};

    #[test]
    fn controllers_play_the_armed_tracks_or_else_the_selected_one() {
        let mut doc = Document::new(1);
        let (a, op) = Op::add_track("a", None, 0);
        apply(&mut doc, op).unwrap();
        let (b, op) = Op::add_track("b", None, 1);
        apply(&mut doc, op).unwrap();
        let (c, op) = Op::add_track("c", None, 2);
        apply(&mut doc, op).unwrap();
        assert_eq!(live_tracks(&doc, None), vec![]);
        assert_eq!(live_tracks(&doc, Some(b)), vec![b], "nothing armed: the selected track");
        apply(&mut doc, Op::SetTrackFlag { id: a, flag: TrackFlag::Arm, on: true }).unwrap();
        assert_eq!(live_tracks(&doc, Some(b)), vec![a], "armed tracks win over the selection");
        apply(&mut doc, Op::SetMonitor { id: c, monitor: sat_doc::Monitor::In }).unwrap();
        let mut got = live_tracks(&doc, Some(b));
        got.sort();
        let mut want = vec![a, c];
        want.sort();
        assert_eq!(got, want, "a track that always hears its input plays too");
        apply(&mut doc, Op::SetMonitor { id: a, monitor: sat_doc::Monitor::Off }).unwrap();
        assert_eq!(live_tracks(&doc, Some(b)), vec![c], "monitoring off: silent even when armed");
        apply(&mut doc, Op::SetTrackFlag { id: a, flag: TrackFlag::Arm, on: false }).unwrap();
        apply(&mut doc, Op::SetMonitor { id: c, monitor: sat_doc::Monitor::Auto }).unwrap();
        assert_eq!(live_tracks(&doc, Some(c)), vec![c]);
    }

    #[test]
    fn a_mapped_knob_sweeps_its_control_from_end_to_end() {
        let mut doc = Document::new(1);
        let (a, op) = Op::add_track("a", None, 0);
        apply(&mut doc, op).unwrap();
        let knob = sat_doc::MidiCc { channel: 0, cc: 21 };
        assert_eq!(knob_value(&doc, knob, 100), None, "not mapped");
        apply(&mut doc, Op::MapMidi { cc: knob, target: Some(ParamTarget::Pan(a)) }).unwrap();
        let (t, left) = knob_value(&doc, knob, 0).unwrap();
        assert_eq!(t, ParamTarget::Pan(a));
        assert_eq!(left, -1.0);
        assert_eq!(knob_value(&doc, knob, 127).unwrap().1, 1.0);
        assert_eq!(knob_value(&doc, knob, 64), None, "the middle snaps to centre, where it is");
        apply(&mut doc, Op::MapMidi { cc: knob, target: Some(ParamTarget::Gain(a)) }).unwrap();
        let top = knob_value(&doc, knob, 127).unwrap().1;
        apply(&mut doc, Op::SetValue { target: ParamTarget::Gain(a), value: top }).unwrap();
        assert_eq!(knob_value(&doc, knob, 127), None, "already there");
        assert!(knob_value(&doc, knob, 0).unwrap().1 < -60.0, "the bottom is near silence");
        // a send that is not there cannot be turned
        let (r, op) = Op::add_track("r", None, 1);
        apply(&mut doc, op).unwrap();
        assert!(!mappable(&doc, &ParamTarget::SendLevel { track: a, target: r }));
    }
}
