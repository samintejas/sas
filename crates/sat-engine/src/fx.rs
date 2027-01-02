//! The fx node: a track's fx grid compiled to modules in dependency order
//! over stereo registers, processing the track's audio in place before the
//! mixer strip. Everything is allocated in [`Fx::new`].

use sat_dsp::amp::Amp;
use sat_dsp::color::{self, PitchShift};
use sat_dsp::convolve::{Convolver, Impulse};
use sat_dsp::fx::{
    Chorus, Comp, Crush, Delay, Drive, Eq, Filter, FilterDelay, Flanger, Gate, Hall, Limiter, Phaser, Reverb, RingMod,
    Tremolo, Utility,
};
use sat_dsp::peq::{PARTS, Peq};
use sat_dsp::sync::SongAt;
use sat_dsp::tape::Tape;
use sat_dsp::{Noise, db_gain};

use std::sync::Arc;

use crate::control;
use crate::instrument::{MOD_TICK, ModState, ModTap, NONE, Reg, Returns, Route, Taps, VKind, lfo, random, restart};
use crate::latency::Line;
use crate::rows::{On, Turn, control_step, fx_step};
use crate::schedule::Buf;
use crate::transport::{PlugEvent, Transport};
use crate::watch::Watch;

/// Parameter slots per fx module; the last is the bypass switch.
pub const FX_PARAMS: usize = crate::instrument::MAX_PARAMS;
/// Most inputs an fx module has (a [`FxKind::Merge`] has them all).
pub const FX_INS: usize = 8;
/// Added to a register's number in [`Route::src`] and [`Route::via`] to read
/// it rather than a signal of the patch (see [`Fx::with_routes`]).
pub const OWN_SIGNAL: Reg = 1 << 15;
/// Parameters an [`External`] processor is given.
const EXTERNAL_PARAMS: usize = 7;

/// What an fx module does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FxKind {
    /// The track's audio, and what its input carries.
    In,
    /// Back to the track (summed when there are several).
    Out,
    /// Three-band eq.
    Eq,
    /// Parametric eq, its bands' parameters set with [`Fx::set_bands`].
    Peq,
    /// Compressor (second input: side chain).
    Comp,
    /// Delay.
    Delay,
    /// Reverb.
    Reverb,
    /// Lush hall reverb.
    Hall,
    /// Convolution reverb, answering as its impulse says (see
    /// [`Fx::set_impulse`]).
    Convolution,
    /// Ping-pong delay with filtered echoes.
    FilterDelay,
    /// Saturation.
    Drive,
    /// A guitar amplifier and its cabinet.
    Amp,
    /// Tape machine.
    Tape,
    /// Peak limiter.
    Limiter,
    /// Filter.
    Filter,
    /// One input to two outputs.
    Split,
    /// One input to two outputs: below and above a frequency.
    Bands,
    /// Pitch shifter.
    Pitch,
    /// Up to [`FX_INS`] inputs to one output, each with its level (dB).
    Merge,
    /// Chorus.
    Chorus,
    /// Flanger.
    Flanger,
    /// Phaser.
    Phaser,
    /// Tremolo and auto-pan.
    Tremolo,
    /// Bit crusher.
    Crush,
    /// Noise gate (second input: key).
    Gate,
    /// Gain, pan, width, polarity.
    Utility,
    /// Ring modulator (second input: carrier).
    RingMod,
    /// An external processor (a hosted plugin), set with [`Fx::set_external`];
    /// passes audio through until one is set.
    External,
    /// Passes audio through and sends it to a bus (see
    /// [`Fx::with_buses`]). Params: bus (0-based), level (dB).
    BusSend,
    /// A bus, heard [`crate::BUS_DELAY`] samples late. No input. Params:
    /// bus (0-based), level (dB).
    BusRecv,
    /// Passes its first input through and shows all of them (see
    /// [`Fx::watch`]).
    Watch,
    /// A modulator: a [`VKind::Lfo`], [`VKind::Random`] or
    /// [`VKind::Follower`], with its inputs, outputs and parameters (its
    /// sync is > 0.5 for the song). Its outputs move knobs (see
    /// [`Fx::with_routes`]) and go wherever audio does.
    Mod(VKind),
}

/// Audio processing that lives outside the engine, such as a plugin in a
/// host process. It runs on the audio thread, so it must not allocate or
/// block for longer than its own budget; when it cannot produce audio (its
/// host died or hung) it writes silence.
pub trait External: Send {
    /// Processes `l` and `r` in place; `params` are the module's parameter
    /// values in order, `events` the notes it plays (an instrument's; its
    /// input is silent) and `song` where the song is at the first sample.
    fn process(&mut self, l: &mut [f32], r: &mut [f32], params: &[f32], events: &[PlugEvent], song: &Transport);
    /// How late its output is, in samples, so the engine can hold the
    /// other tracks back with it. Read when it is given to a node.
    fn latency(&self) -> usize {
        0
    }
    /// Another handle to the same processor (schedules are cloned).
    fn boxed_clone(&self) -> Box<dyn External>;
}

/// One module of an fx grid: registers it reads and writes, and parameters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FxModule {
    /// What it does.
    pub kind: FxKind,
    /// A stable key (from the module's id) so state survives recompiles.
    pub key: u64,
    /// Input registers, [`NONE`] when unconnected.
    pub ins: [Reg; FX_INS],
    /// Output registers, [`NONE`] when unconnected.
    pub outs: [Reg; 2],
    /// Parameter values in spec order; the last (> 0.5) bypasses.
    pub params: [f32; FX_PARAMS],
}

impl FxModule {
    /// An unconnected module with every parameter at 0.
    pub fn new(kind: FxKind, key: u64) -> FxModule {
        FxModule { kind, key, ins: [NONE; FX_INS], outs: [NONE; 2], params: [0.0; FX_PARAMS] }
    }
}

#[derive(Debug, Clone)]
enum State {
    None,
    Eq(Box<Eq>),
    /// And the sound after it, for its picture.
    Peq(Peq, Arc<Watch>),
    Comp(Comp),
    Delay(Box<Delay>),
    Reverb(Box<Reverb>),
    Hall(Box<Hall>),
    Convolution(Box<Convolver>),
    FilterDelay(Box<FilterDelay>),
    Drive(Box<Drive>),
    Amp(Box<Amp>),
    Tape(Box<Tape>),
    Limiter(Box<Limiter>),
    Filter(Box<Filter>),
    Chorus(Box<Chorus>),
    Flanger(Box<Flanger>),
    Phaser(Box<Phaser>),
    Tremolo(Tremolo),
    Crush(Crush),
    Gate(Gate),
    Utility(Utility),
    RingMod(RingMod),
    External(Ext),
    /// One for each input with a cable, and always the first.
    Watch([Option<Arc<Watch>>; FX_INS]),
    Mod(Box<ModState>),
    Bands(Box<[[f32; color::SPLIT]; 2]>),
    Pitch(Box<PitchShift>),
}

/// A boxed [`External`] that the derives can handle.
pub(crate) struct Ext(pub(crate) Box<dyn External>);

impl Clone for Ext {
    fn clone(&self) -> Ext {
        Ext(self.0.boxed_clone())
    }
}

impl core::fmt::Debug for Ext {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("External")
    }
}

impl State {
    fn new(m: &FxModule, sr: f32) -> State {
        match m.kind {
            FxKind::Eq => State::Eq(Box::default()),
            FxKind::Peq => State::Peq(Peq::new(0), Arc::default()),
            FxKind::Comp => State::Comp(Comp::default()),
            FxKind::Delay => State::Delay(Box::new(Delay::new(sr))),
            FxKind::Reverb => State::Reverb(Box::new(Reverb::new(sr))),
            FxKind::Hall => State::Hall(Box::new(Hall::new(sr))),
            FxKind::Convolution => State::Convolution(Box::new(Convolver::new(sr))),
            FxKind::FilterDelay => State::FilterDelay(Box::new(FilterDelay::new(sr))),
            FxKind::Drive => State::Drive(Box::default()),
            FxKind::Amp => State::Amp(Box::default()),
            FxKind::Tape => State::Tape(Box::new(Tape::new(sr))),
            FxKind::Limiter => State::Limiter(Box::new(Limiter::new(sr))),
            FxKind::Filter => State::Filter(Box::default()),
            FxKind::Chorus => State::Chorus(Box::new(Chorus::new(sr))),
            FxKind::Flanger => State::Flanger(Box::new(Flanger::new(sr))),
            FxKind::Phaser => State::Phaser(Box::default()),
            FxKind::Tremolo => State::Tremolo(Tremolo::default()),
            FxKind::Crush => State::Crush(Crush::default()),
            FxKind::Gate => State::Gate(Gate::default()),
            FxKind::Utility => State::Utility(Utility),
            FxKind::RingMod => State::RingMod(RingMod::default()),
            FxKind::Watch => State::Watch(std::array::from_fn(|j| (j == 0 || m.ins[j] != NONE).then(Arc::default))),
            FxKind::Mod(_) => State::Mod(Box::default()),
            FxKind::Bands => State::Bands(Box::default()),
            FxKind::Pitch => State::Pitch(Box::new(PitchShift::new(sr))),
            _ => State::None,
        }
    }
}

fn empty() -> Buf {
    Buf { l: Vec::new(), r: Vec::new() }
}

/// A compiled fx grid.
#[derive(Debug, Clone)]
pub struct Fx {
    mods: Vec<FxModule>,
    states: Vec<State>,
    regs: Vec<Buf>,
    input: Buf,
    zero: Buf,
    sr: f32,
    /// The track's patch signals, and which register each one fills:
    /// (signal, register).
    taps: Option<Arc<Taps>>,
    imports: Vec<(u16, Reg)>,
    /// The same for signals in stereo: (left signal, register), the right
    /// one being the next.
    pairs: Vec<(u16, Reg)>,
    /// Knobs the patch signals move: `src` and `via` are signal indices.
    routes: Vec<Route>,
    /// The modules' own parameter values while routes move them.
    base: Vec<[f32; FX_PARAMS]>,
    /// The parameters past those, of the bands of an eq, and their own
    /// values while routes move them.
    bands: Vec<Vec<f32>>,
    base_bands: Vec<Vec<f32>>,
    /// What each register held at the last sample run, for its own routes.
    last: Vec<f32>,
    /// Live knob positions of the moved knobs, one row per (module, param).
    knobs: Option<Arc<ModTap>>,
    /// Where it sends signals back to the track's patch, and the register
    /// of each (sent as the mean of its two channels).
    returns: Option<Arc<Returns>>,
    sends: Vec<Reg>,
    /// The project's buses, and the lane each send module writes:
    /// (slot, lane).
    buses: Option<Arc<crate::Buses>>,
    lanes: Vec<(u16, u16)>,
    /// The track's instrument layers with outs of their own, and which
    /// register each out fills: (out, register).
    outs: Option<Arc<Taps>>,
    out_imports: Vec<(u16, Reg)>,
    /// The ports it can show, and the pictures it shows them in.
    ports: Vec<crate::ProbePort>,
    probes: Option<Arc<crate::Probes>>,
    /// How late the node's output is, in samples.
    latency: usize,
    /// Per module, what holds each input back until the others (or, for an
    /// out, the other outs) catch up; and the inputs held back. An in's
    /// second line holds the track's audio back.
    waits: Vec<[Line; FX_INS]>,
    held: [Buf; FX_INS],
    /// Per module, whether it works here (see [`crate::TrackRows`]), and how
    /// late what it hears is within the node.
    on: Vec<On>,
    late: Vec<usize>,
    /// Per plugin, what goes round it while it is off, held back as long as
    /// it takes; and room for the sound going round a module.
    round: Vec<Line>,
    spare: Buf,
    /// Per module, a plugin's input held back as long as the plugin takes,
    /// for when it is bypassed.
    dry: Vec<Line>,
    /// Where the song is, running on while it is stopped, and over this
    /// block's buffers.
    song: Transport,
    now: SongAt,
}

impl Fx {
    /// Builds the node for `mods` (in run order) at `sample_rate`, for
    /// blocks of at most `max_block` frames.
    pub fn new(mods: Vec<FxModule>, sample_rate: f64, max_block: usize) -> Fx {
        let sr = sample_rate as f32;
        let nregs = mods
            .iter()
            .flat_map(|m| m.ins.iter().chain(&m.outs))
            .filter(|r| **r != NONE)
            .map(|r| *r as usize + 1)
            .max()
            .unwrap_or(0);
        let buf = || Buf { l: vec![0.0; max_block], r: vec![0.0; max_block] };
        let mut fx = Fx {
            latency: 0,
            waits: mods.iter().map(|_| Default::default()).collect(),
            held: std::array::from_fn(|_| buf()),
            dry: mods.iter().map(|_| Line::default()).collect(),
            on: vec![On::default(); mods.len()],
            late: vec![0; mods.len()],
            round: mods.iter().map(|_| Line::default()).collect(),
            spare: buf(),
            states: mods
                .iter()
                .map(|m| {
                    let mut s = State::new(m, sr);
                    if let State::Mod(st) = &mut s {
                        // two randoms draw their own numbers
                        st.noise = Noise::new((m.key as u32) ^ (m.key >> 32) as u32);
                    }
                    s
                })
                .collect(),
            regs: (0..nregs).map(|_| buf()).collect(),
            base: vec![[0.0; FX_PARAMS]; mods.len()],
            bands: vec![Vec::new(); mods.len()],
            base_bands: vec![Vec::new(); mods.len()],
            mods,
            input: buf(),
            zero: buf(),
            sr,
            taps: None,
            imports: Vec::new(),
            pairs: Vec::new(),
            routes: Vec::new(),
            last: vec![0.0; nregs],
            knobs: None,
            returns: None,
            sends: Vec::new(),
            buses: None,
            lanes: Vec::new(),
            outs: None,
            out_imports: Vec::new(),
            ports: Vec::new(),
            probes: None,
            song: Transport::default(),
            now: SongAt::default(),
        };
        fx.align();
        fx
    }

    /// Works out how late each register is and makes the lines that hold
    /// the earlier inputs back.
    fn align(&mut self) {
        let mut late = vec![0usize; self.regs.len()];
        let at = |late: &[usize], reg: Reg| if reg == NONE { None } else { Some(late[reg as usize]) };
        // the track's audio reaches every out at once
        let mut end = 0;
        for i in 0..self.mods.len() {
            let m = self.mods[i];
            let ins = m.ins.map(|r| at(&late, r));
            let from = ins.iter().flatten().copied().max().unwrap_or(0);
            let own = match &self.states[i] {
                State::Limiter(x) => x.latency(),
                State::External(e) => e.0.latency(),
                _ => 0,
            };
            self.waits[i] = ins.map(|x| Line::new(x.map_or(0, |x| from - x)));
            if m.kind == FxKind::In {
                self.waits[i][1] = Line::new(from);
            }
            self.late[i] = from;
            let plugin = matches!(self.states[i], State::External(_));
            self.dry[i] = Line::new(if plugin || m.kind == FxKind::Limiter { own } else { 0 });
            self.round[i] = Line::new(if plugin { own } else { 0 });
            for r in m.outs {
                if r != NONE {
                    late[r as usize] = from + own;
                }
            }
            if m.kind == FxKind::Out {
                end = end.max(from);
            }
        }
        for (m, w) in self.mods.iter().zip(&mut self.waits) {
            if m.kind == FxKind::Out
                && let Some(x) = at(&late, m.ins[0])
            {
                w[0] = Line::new(end - x);
            }
        }
        self.latency = end;
    }

    /// How late its output is, in samples: what the modules on the longest
    /// way through look ahead.
    pub fn latency(&self) -> usize {
        self.latency
    }

    /// How late what module `slot` hears is within the node, in samples.
    pub(crate) fn late(&self, slot: usize) -> usize {
        self.late.get(slot).copied().unwrap_or(0)
    }

    /// Turns module `slot` on or off from the next sample on.
    pub(crate) fn turn(&mut self, slot: usize, turn: Turn, song: &Transport) {
        let (Some(on), Some(m)) = (self.on.get_mut(slot), self.mods.get(slot)) else { return };
        if let (true, Turn::On(age), FxKind::Mod(kind), State::Mod(st)) =
            (on.turn(turn), turn, m.kind, &mut self.states[slot])
        {
            restart(st, kind, &m.params, age, song, self.sr);
        }
    }

    /// The same node sending registers `sends` back to the track's patch
    /// through `returns` (signal `i` from register `sends[i]`).
    pub fn with_returns(mut self, returns: Arc<Returns>, mut sends: Vec<Reg>) -> Fx {
        sends.truncate(returns.len());
        self.sends = sends;
        self.returns = Some(returns);
        self
    }

    /// The same node hearing `buses` in its receives, and sending to them
    /// from its sends: `lanes` gives each send's lane (slot, lane).
    pub fn with_buses(mut self, buses: Arc<crate::Buses>, mut lanes: Vec<(u16, u16)>) -> Fx {
        let n = self.mods.len();
        lanes.retain(|(m, l)| (*m as usize) < n && (*l as usize) < buses.sends());
        self.lanes = lanes;
        self.buses = Some(buses);
        self
    }

    /// Adds the registers `imports` fill that no module has.
    fn grow(&mut self, imports: &[(u16, Reg)]) {
        let max_block = self.input.l.len();
        let need = imports.iter().map(|(_, r)| *r as usize + 1).max().unwrap_or(0).max(self.regs.len());
        self.regs.resize_with(need, || Buf::new(max_block));
        self.last.resize(need, 0.0);
    }

    /// The same node reading the track's layer outs from `taps` (out `i`
    /// is channels `2i` and `2i + 1`): `imports` fill registers (out,
    /// register; a register past the modules' own is added).
    pub fn with_outs(mut self, taps: Arc<Taps>, imports: Vec<(u16, Reg)>) -> Fx {
        self.grow(&imports);
        self.out_imports = imports.into_iter().filter(|(_, r)| (*r as usize) < self.regs.len()).collect();
        self.outs = Some(taps);
        self
    }

    /// The same node with the ports it can show.
    pub fn with_ports(mut self, mut ports: Vec<crate::ProbePort>) -> Fx {
        ports.retain(|(_, r)| (*r as usize) < self.regs.len());
        self.ports = ports;
        self
    }

    /// Shows its ports in `probes`.
    pub(crate) fn set_probes(&mut self, probes: &Arc<crate::Probes>) {
        self.probes = Some(probes.clone());
    }

    /// Where it reads the layer outs.
    pub(crate) fn outs(&self) -> Option<&Arc<Taps>> {
        self.outs.as_ref()
    }

    /// Reads the layer outs from `taps` instead (for a copied schedule).
    pub(crate) fn set_outs(&mut self, taps: Arc<Taps>) {
        self.outs = Some(taps);
    }

    /// The buses it uses.
    pub(crate) fn buses(&self) -> Option<&Arc<crate::Buses>> {
        self.buses.as_ref()
    }

    /// Uses `buses` instead (for a copied schedule).
    pub(crate) fn set_buses(&mut self, buses: Arc<crate::Buses>) {
        self.buses = Some(buses);
    }

    /// Where it sends signals back.
    pub(crate) fn returns(&self) -> Option<&Arc<Returns>> {
        self.returns.as_ref()
    }

    /// Sends back through `returns` instead (for a copied schedule).
    pub(crate) fn set_returns(&mut self, returns: Arc<Returns>) {
        self.returns = Some(returns);
    }

    /// The same node reading the track patch's signals from `taps`:
    /// `imports` fill registers (signal, register; a register past the
    /// modules' own is added), `routes` move knobs (their `src` and `via`
    /// are signal indices, `module` a slot).
    pub fn with_taps(mut self, taps: Arc<Taps>, imports: Vec<(u16, Reg)>, routes: Vec<Route>) -> Fx {
        self.grow(&imports);
        self.imports = imports.into_iter().filter(|(_, r)| (*r as usize) < self.regs.len()).collect();
        self.taps = Some(taps);
        self.with_routes(routes)
    }

    /// The same node reading some of those signals in stereo: each (signal,
    /// register) has its left side in `signal` and its right in the next.
    pub fn with_pairs(mut self, pairs: Vec<(u16, Reg)>) -> Fx {
        self.grow(&pairs);
        self.pairs = pairs;
        self
    }

    /// The same node with `routes` moving its knobs: from the patch's
    /// signals (see [`Fx::with_taps`]), and from its own registers, with
    /// [`OWN_SIGNAL`] added to the register in `src` and `via`. Those are
    /// read as the last samples run left them.
    pub fn with_routes(mut self, mut routes: Vec<Route>) -> Fx {
        routes.retain(|r| {
            let p = r.param as usize;
            self.bands.get(r.module as usize).is_some_and(|b| p != FX_PARAMS - 1 && p < FX_PARAMS + b.len())
        });
        routes.sort_by_key(|r| (r.module, r.param));
        self.knobs = (!routes.is_empty()).then(|| Arc::new(ModTap::new(routes.len(), 1)));
        self.routes = routes;
        self
    }

    /// Live positions of the knobs the routes move: row `i` is the `i`th
    /// distinct (module, param) in route order, on voice 0.
    pub fn knobs(&self) -> Option<&Arc<ModTap>> {
        self.knobs.as_ref()
    }

    /// The (module, param) each route moves, in route order.
    pub fn route_keys(&self) -> impl Iterator<Item = (u16, u8)> + '_ {
        self.routes.iter().map(|r| (r.module, r.param))
    }

    /// Where it reads the patch's signals.
    pub(crate) fn taps(&self) -> Option<&Arc<Taps>> {
        self.taps.as_ref()
    }

    /// Reads the patch's signals from `taps` instead (for a copied schedule).
    pub(crate) fn set_taps(&mut self, taps: Arc<Taps>) {
        self.taps = Some(taps);
    }

    /// Gives an [`FxKind::External`] module in `slot` its processor.
    pub fn set_external(&mut self, slot: usize, ext: Box<dyn External>) {
        if self.mods.get(slot).is_some_and(|m| m.kind == FxKind::External) {
            self.states[slot] = State::External(Ext(ext));
            self.align();
        }
    }

    /// Gives an [`FxKind::Convolution`] module in `slot` the space it
    /// answers as.
    pub fn set_impulse(&mut self, slot: usize, impulse: Arc<Impulse>) {
        if let Some(State::Convolution(c)) = self.states.get_mut(slot) {
            c.set(impulse);
        }
    }

    /// Gives an [`FxKind::Peq`] module in `slot` its bands: [`PARTS`]
    /// parameters each (see [`sat_dsp::peq`]), which are its parameters from
    /// [`FX_PARAMS`] on. Comes before [`Fx::with_routes`].
    pub fn set_bands(&mut self, slot: usize, params: Vec<f32>) {
        if let Some(State::Peq(eq, _)) = self.states.get_mut(slot) {
            *eq = Peq::new(params.len() / PARTS);
            self.base_bands[slot] = params.clone();
            self.bands[slot] = params;
        }
    }

    /// What a [`FxKind::Watch`] module in `slot` shows of its input `j`, or
    /// an eq beside its curve.
    pub fn watch(&self, slot: usize, j: usize) -> Option<&Arc<Watch>> {
        match self.states.get(slot)? {
            State::Watch(w) => w.get(j)?.as_ref(),
            State::Peq(_, w) => (j == 0).then_some(w),
            _ => None,
        }
    }

    /// Sets parameter `index` of module `slot`.
    pub fn set_param(&mut self, slot: u16, index: u8, v: f32) -> bool {
        match self.mods.get_mut(slot as usize) {
            Some(m) if (index as usize) < FX_PARAMS => {
                m.params[index as usize] = v;
                true
            }
            Some(_) => match self.bands[slot as usize].get_mut(index as usize - FX_PARAMS) {
                Some(p) => {
                    *p = v;
                    true
                }
                None => false,
            },
            _ => false,
        }
    }

    /// The same chain rolling the dice numbered `dice` for its randoms.
    pub fn with_dice(mut self, dice: u32) -> Fx {
        for (m, s) in self.mods.iter().zip(&mut self.states) {
            if let State::Mod(st) = s {
                st.noise = Noise::new(crate::dice(m.key ^ (dice as u64) << 32, 0));
            }
        }
        self
    }

    /// Takes over tails and envelopes from `old`, module by module (same key
    /// and kind). Swaps buffers rather than copying them; allocation-free.
    pub fn adopt(&mut self, old: &mut Fx) {
        self.song = old.song;
        if self.mods.iter().map(|m| (m.key, m.outs)).eq(old.mods.iter().map(|m| (m.key, m.outs))) {
            for (x, y) in self.last.iter_mut().zip(&old.last) {
                *x = *y;
            }
        }
        for i in 0..self.mods.len() {
            let (key, kind) = (self.mods[i].key, self.mods[i].kind);
            if let Some(j) = old.mods.iter().position(|m| m.key == key && m.kind == kind)
                && self.sr == old.sr
            {
                for (w, o) in self.waits[i].iter_mut().zip(&mut old.waits[j]) {
                    w.adopt(o);
                }
                self.dry[i].adopt(&mut old.dry[j]);
                self.round[i].adopt(&mut old.round[j]);
                self.on[i].adopt(&old.on[j]);
                // an external processor's state lives in its host, not here
                if let (State::Watch(new), State::Watch(old)) = (&self.states[i], &old.states[j]) {
                    // the screen already reads the new ones
                    for (new, old) in new.iter().zip(old).filter_map(|(n, o)| n.as_ref().zip(o.as_ref())) {
                        if !Arc::ptr_eq(new, old) {
                            new.adopt(old);
                        }
                    }
                } else if let (State::Convolution(new), State::Convolution(old)) =
                    (&mut self.states[i], &mut old.states[j])
                {
                    // its space may be another one now
                    new.adopt(old);
                } else if let (State::Peq(new, now), State::Peq(old, was)) = (&mut self.states[i], &mut old.states[j]) {
                    core::mem::swap(new, old);
                    if !Arc::ptr_eq(now, was) {
                        now.adopt(was);
                    }
                } else if kind != FxKind::External {
                    core::mem::swap(&mut self.states[i], &mut old.states[j]);
                }
            }
        }
    }

    /// Gain reduction (dB) of a compressor or limiter in the last block.
    pub fn reduction(&self, slot: usize) -> Option<f32> {
        match self.states.get(slot)? {
            State::Comp(c) => Some(c.meter),
            State::Limiter(l) => Some(l.meter),
            State::Gate(g) => Some(g.meter),
            _ => None,
        }
    }

    /// Processes `out[off..off + len]` in place.
    pub(crate) fn process(&mut self, out: &mut Buf, off: usize, len: usize, song: &Transport) {
        self.now = self.song.follow(song, len, self.sr as f64).at(-(off as i64));
        self.process_in(out, off, len, song);
        if let Some(probes) = &self.probes
            && let Some(wanted) = probes.wanted(&self.ports)
        {
            let end = self.now.at((off + len) as i64);
            for (i, reg) in wanted.iter() {
                let b = &self.regs[reg as usize];
                let (l, r) = (&b.l[off..off + len], &b.r[off..off + len]);
                // stopped, what sounded last stays
                if song.playing == 0 && l.iter().chain(r).all(|x| x.abs() < 1e-5) {
                    continue;
                }
                for (k, (l, r)) in l.iter().zip(r).enumerate() {
                    probes.put(i, k, (l + r) * 0.5);
                }
                probes.advance(i, len, &end);
            }
        }
        if let Some(buses) = &self.buses {
            let at = buses.at();
            for &(slot, lane) in &self.lanes {
                let m = &self.mods[slot as usize];
                if m.params[FX_PARAMS - 1] > 0.5 {
                    continue;
                }
                let Some(b) = self.regs.get(m.ins[0] as usize) else { continue };
                let (g, on) = (db_gain(m.params[1]), self.on[slot as usize]);
                for k in 0..len {
                    let g = g * on.level(k as i64, fx_step(self.sr));
                    buses.set(lane as usize, at + k as u64, b.l[off + k] * g, b.r[off + k] * g);
                }
            }
        }
        if let Some(ret) = &self.returns {
            let at = ret.at();
            for (i, &reg) in self.sends.iter().enumerate() {
                let Some(b) = self.regs.get(reg as usize) else { continue };
                for k in 0..len {
                    ret.set(i, at + k as u64, (b.l[off + k] + b.r[off + k]) * 0.5);
                }
            }
            ret.advance(len);
        }
        for (on, m) in self.on.iter_mut().zip(&self.mods).filter(|(on, _)| !on.plain()) {
            match m.kind {
                FxKind::Mod(_) => on.advance(len, control_step(self.sr), true),
                _ => on.advance(len, fx_step(self.sr), false),
            }
        }
    }

    fn process_in(&mut self, out: &mut Buf, off: usize, len: usize, song: &Transport) {
        let r = off..off + len;
        self.input.l[r.clone()].copy_from_slice(&out.l[r.clone()]);
        self.input.r[r.clone()].copy_from_slice(&out.r[r.clone()]);
        out.l[r.clone()].fill(0.0);
        out.r[r.clone()].fill(0.0);
        if let Some(taps) = &self.taps {
            for &(i, reg) in &self.imports {
                let b = &mut self.regs[reg as usize];
                for k in r.clone() {
                    let v = taps.get(i as usize, k);
                    b.l[k] = v;
                    b.r[k] = v;
                }
            }
            for &(i, reg) in &self.pairs {
                let b = &mut self.regs[reg as usize];
                for k in r.clone() {
                    b.l[k] = taps.get(i as usize, k);
                    b.r[k] = taps.get(i as usize + 1, k);
                }
            }
        }
        if let Some(taps) = &self.outs {
            for &(i, reg) in &self.out_imports {
                let b = &mut self.regs[reg as usize];
                for k in r.clone() {
                    b.l[k] = taps.get(2 * i as usize, k);
                    b.r[k] = taps.get(2 * i as usize + 1, k);
                }
            }
        }
        // what the receives hear
        if let Some(buses) = &self.buses {
            let at = buses.at();
            for (m, on) in self.mods.iter().zip(&self.on).filter(|(m, _)| m.kind == FxKind::BusRecv) {
                let Some(b) = self.regs.get_mut(m.outs[0] as usize) else { continue };
                let bus = m.params[0].round().max(0.0) as usize;
                let g = if m.params[FX_PARAMS - 1] > 0.5 { 0.0 } else { db_gain(m.params[1]) };
                for k in 0..len {
                    let t = at + k as u64;
                    let g = g * on.level(k as i64, fx_step(self.sr));
                    b.l[off + k] = buses.get(bus, 0, t) * g;
                    b.r[off + k] = buses.get(bus, 1, t) * g;
                }
            }
        }
        if self.routes.is_empty() {
            return self.run(out, off, len, song);
        }
        // routed knobs move every MOD_TICK samples
        for (b, m) in self.base.iter_mut().zip(&self.mods) {
            *b = m.params;
        }
        for (b, p) in self.base_bands.iter_mut().zip(&self.bands) {
            b.copy_from_slice(p);
        }
        let mut a = off;
        while a < off + len {
            let n = (MOD_TICK as usize).min(off + len - a);
            self.modulate(a);
            self.run(out, a, n, &song.moved((a - off) as f64, self.sr as f64));
            a += n;
            for (x, b) in self.last.iter_mut().zip(&self.regs) {
                *x = (b.l[a - 1] + b.r[a - 1]) * 0.5;
            }
        }
        for (m, b) in self.mods.iter_mut().zip(&self.base) {
            m.params = *b;
        }
        for (b, p) in self.base_bands.iter().zip(&mut self.bands) {
            p.copy_from_slice(b);
        }
    }

    /// Sets the routed knobs from their bases and the signals at sample `k`.
    fn modulate(&mut self, k: usize) {
        let taps = self.taps.as_deref();
        let last = &self.last;
        let signal = |src: Reg| match src.checked_sub(OWN_SIGNAL) {
            Some(reg) => last.get(reg as usize).copied().unwrap_or(0.0),
            None => taps.map_or(0.0, |t| t.get(src as usize, k)),
        };
        let mut j = 0;
        let mut row = 0;
        while j < self.routes.len() {
            let first = self.routes[j];
            let (m, p) = (first.module as usize, first.param as usize);
            let mut pos =
                first.curve.pos(if p < FX_PARAMS { self.base[m][p] } else { self.base_bands[m][p - FX_PARAMS] });
            while j < self.routes.len() && self.routes[j].module as usize == m && self.routes[j].param as usize == p {
                let q = &self.routes[j];
                let x = signal(q.src) * q.scale + q.offset;
                let via = if q.via == NONE { 1.0 } else { signal(q.via) };
                pos += q.depth * x * via;
                j += 1;
            }
            let pos = pos.clamp(0.0, 1.0);
            let to = if p < FX_PARAMS { &mut self.mods[m].params[p] } else { &mut self.bands[m][p - FX_PARAMS] };
            *to = first.curve.raw(pos);
            if let Some(t) = &self.knobs {
                t.set(row, 0, pos);
            }
            row += 1;
        }
    }

    /// Module `i`'s parameters over `len` samples from `off`: one that
    /// follows the song gets its time or rate from its length, and its lfo is
    /// brought to where the song is.
    fn synced(&mut self, i: usize, mut p: [f32; FX_PARAMS], off: usize, len: usize) -> [f32; FX_PARAMS] {
        // where its sync switch is (its length comes next)
        let at = match self.mods[i].kind {
            FxKind::Delay | FxKind::Tremolo => 4,
            FxKind::Chorus | FxKind::Flanger => 5,
            FxKind::Phaser => 6,
            FxKind::FilterDelay => 7,
            // the voices' modules can restart with a note too: there is none
            FxKind::Mod(k) => {
                let at = if k == VKind::Lfo { 3 } else { 2 };
                p[at] = if k != VKind::Follower && p[at] > 0.5 { 2.0 } else { p[at] };
                return p;
            }
            _ => return p,
        };
        if p[at] < 0.5 || len == 0 {
            return p;
        }
        let length = p[at + 1];
        let phase = match &mut self.states[i] {
            State::Chorus(x) => x.phase(),
            State::Flanger(x) => x.phase(),
            State::Phaser(x) => x.phase(),
            State::Tremolo(x) => x.phase(),
            _ => {
                let mut secs = self.now.beats(length) / self.now.inc / self.sr as f64;
                // too long a delay echoes at half its length, and so on
                while secs > Delay::MAX_SECS as f64 {
                    secs *= 0.5;
                }
                p[0] = secs as f32;
                return p;
            }
        };
        let rate = self.now.rate(length);
        // it steps before it is read
        let want = self.now.cycle(length, off).1 - rate;
        let ahead = (want - *phase + 0.5).rem_euclid(1.0) - 0.5;
        let mut hurry = 0.0;
        if ahead.abs() < 1e-3 {
            *phase = want.rem_euclid(1.0);
        } else {
            // the song jumped: it runs on to there rather than click
            hurry = (ahead.rem_euclid(1.0) / len as f32).min(40.0 / self.sr);
        }
        p[0] = (rate + hurry) * self.sr;
        p
    }

    /// Runs the modules over `out[off..off + len]` (the input already taken).
    fn run(&mut self, out: &mut Buf, off: usize, len: usize, song: &Transport) {
        let r = off..off + len;
        let sr = self.sr;
        for i in 0..self.mods.len() {
            let m = self.mods[i];
            // take this module's outputs out of the register file so its
            // inputs can be read while they are written
            let mut o = [empty(), empty()];
            for (k, reg) in m.outs.iter().enumerate() {
                if *reg != NONE {
                    o[k] = core::mem::replace(&mut self.regs[*reg as usize], empty());
                }
            }
            let p = self.synced(i, m.params, off, len);
            // an input that is early waits for the other
            for (k, w) in self.waits[i].iter_mut().enumerate().filter(|(_, w)| w.len() > 0) {
                let from = if m.kind == FxKind::In { &self.input } else { &self.regs[m.ins[k] as usize] };
                w.run(from, &mut self.held[k], off, len);
            }
            let input = |k: usize| -> &Buf {
                match m.ins[k] {
                    NONE => &self.zero,
                    _ if self.waits[i][k].len() > 0 => &self.held[k],
                    reg => &self.regs[reg as usize],
                }
            };
            let p = &p;
            let bypass = p[FX_PARAMS - 1] > 0.5;
            // its level at sample `k`, unless it is fully on
            let on = self.on[i];
            let first = self.now.from;
            let part = on.holds() != Some(1.0);
            let level = |k: usize| on.level(first + k as i64, fx_step(sr));
            match m.kind {
                FxKind::In => {
                    if !o[0].l.is_empty() {
                        let (g, w) = (db_gain(p[0]), p[1]);
                        let own = if self.waits[i][1].len() > 0 { &self.held[1] } else { &self.input };
                        let more = input(0);
                        for k in r.clone() {
                            let (a, b) = (own.l[k] + more.l[k], own.r[k] + more.r[k]);
                            let (mid, side) = ((a + b) * 0.5, (a - b) * 0.5 * w);
                            o[0].l[k] = (mid + side) * g;
                            o[0].r[k] = (mid - side) * g;
                        }
                    }
                }
                FxKind::Out => {
                    let (src, g) = (input(0), db_gain(p[0]));
                    for k in r.clone() {
                        out.l[k] += src.l[k] * g;
                        out.r[k] += src.r[k] * g;
                    }
                }
                // filled before the modules run
                FxKind::BusRecv => {}
                FxKind::Split => {
                    let src = input(0);
                    let bal = p[0].clamp(0.0, 1.0);
                    let gains = [(2.0 * (1.0 - bal)).min(1.0), (2.0 * bal).min(1.0)];
                    for (dst, g) in o.iter_mut().zip(gains) {
                        if !dst.l.is_empty() {
                            for k in r.clone() {
                                dst.l[k] = src.l[k] * g;
                                dst.r[k] = src.r[k] * g;
                            }
                        }
                    }
                }
                FxKind::Bands => {
                    let State::Bands(z) = &mut self.states[i] else { continue };
                    let src = input(0);
                    for k in r.clone() {
                        let l = color::split(&mut z[0], src.l[k], p[0], sr);
                        let rr = color::split(&mut z[1], src.r[k], p[0], sr);
                        // bypassed, everything goes out low
                        let (l, rr) = if bypass { ((src.l[k], 0.0), (src.r[k], 0.0)) } else { (l, rr) };
                        let (l, rr) = if part {
                            let g = level(k);
                            ((l.0 + l.1 * (1.0 - g), l.1 * g), (rr.0 + rr.1 * (1.0 - g), rr.1 * g))
                        } else {
                            (l, rr)
                        };
                        for (o, (l, rr)) in o.iter_mut().zip([(l.0, rr.0), (l.1, rr.1)]) {
                            if !o.l.is_empty() {
                                (o.l[k], o.r[k]) = (l, rr);
                            }
                        }
                    }
                }
                FxKind::Mod(kind) => {
                    let State::Mod(st) = &mut self.states[i] else { continue };
                    let (a, b) = (input(0), input(1));
                    let off = on.holds() == Some(0.0);
                    let (now, salt) = (on.song(&self.now), on.salt(&self.now));
                    for k in r.clone() {
                        let ins = |j: usize| {
                            let b = if j == 0 { a } else { b };
                            (b.l[k] + b.r[k]) * 0.5
                        };
                        let y = match kind {
                            _ if bypass || off => (0.0, 0.0, 0.0),
                            VKind::Lfo => lfo(st, p, ins(0), ins(1), None, &now, k, 0, sr),
                            VKind::Random => random(st, p, salt, &now, k, 0, sr),
                            _ => {
                                // the louder side
                                let x = if a.l[k].abs() > a.r[k].abs() { a.l[k] } else { a.r[k] };
                                let y = control::step(kind, st, &mut [], p, |_, _| x, |_| true, &now, k, sr);
                                (y[0], y[1], y[2])
                            }
                        };
                        let g = if part { on.control(first + k as i64, control_step(sr)) } else { 1.0 };
                        for (o, y) in o.iter_mut().zip([y.0 * g, y.1 * g]) {
                            if !o.l.is_empty() {
                                (o.l[k], o.r[k]) = (y, y);
                            }
                        }
                    }
                }
                // (heard whether or not its output goes anywhere)
                FxKind::Watch => {
                    if !o[0].l.is_empty() {
                        let src = input(0);
                        o[0].l[r.clone()].copy_from_slice(&src.l[r.clone()]);
                        o[0].r[r.clone()].copy_from_slice(&src.r[r.clone()]);
                    }
                    if let State::Watch(w) = &self.states[i]
                        && !bypass
                        && on.holds() != Some(0.0)
                    {
                        for (j, w) in w.iter().enumerate().filter_map(|(j, w)| Some((j, w.as_ref()?))) {
                            let src = input(j);
                            w.write(&src.l[r.clone()], &src.r[r.clone()]);
                        }
                    }
                }
                FxKind::Merge => {
                    if !o[0].l.is_empty() {
                        o[0].l[r.clone()].fill(0.0);
                        o[0].r[r.clone()].fill(0.0);
                        for j in (0..FX_INS).filter(|j| m.ins[*j] != NONE) {
                            let (a, g) = (input(j), db_gain(p[j]));
                            for k in r.clone() {
                                o[0].l[k] += a.l[k] * g;
                                o[0].r[k] += a.r[k] * g;
                            }
                        }
                    }
                }
                _ => {
                    // effects: copy the input across, then process in place
                    if !o[0].l.is_empty() {
                        let src = input(0);
                        o[0].l[r.clone()].copy_from_slice(&src.l[r.clone()]);
                        o[0].r[r.clone()].copy_from_slice(&src.r[r.clone()]);
                    }
                    let side = (m.ins[1] != NONE).then(|| input(1));
                    let state = &mut self.states[i];
                    if bypass && !o[0].l.is_empty() {
                        // bypassed, a module that looks ahead stays as late,
                        // so switching it moves nothing
                        let (l, rr) = (&mut o[0].l[r.clone()], &mut o[0].r[r.clone()]);
                        if let State::Peq(_, w) = state {
                            w.write(l, rr);
                        } else if let State::Limiter(x) = state {
                            for (l, r) in l.iter().zip(rr.iter()) {
                                self.dry[i].step(*l, *r);
                            }
                            x.pass(l, rr);
                        } else if self.dry[i].len() > 0 {
                            for (l, r) in l.iter_mut().zip(rr) {
                                (*l, *r) = self.dry[i].step(*l, *r);
                            }
                        }
                    } else if !o[0].l.is_empty() {
                        // while it is off or fading: what rings out hears less
                        // and the rest goes round it, others fade against the
                        // sound they hear
                        let rings = matches!(
                            state,
                            State::Delay(_)
                                | State::Reverb(_)
                                | State::Hall(_)
                                | State::Convolution(_)
                                | State::FilterDelay(_)
                                | State::External(_)
                        );
                        let (dry, round, spare) = (&mut self.dry[i], &mut self.round[i], &mut self.spare);
                        if dry.len() > 0 || part {
                            for k in r.clone() {
                                let (x, y) = (o[0].l[k], o[0].r[k]);
                                (spare.l[k], spare.r[k]) = dry.step(x, y);
                                if rings && (part || round.len() > 0) {
                                    let g = if part { level(k) } else { 1.0 };
                                    (spare.l[k], spare.r[k]) = round.step(x * (1.0 - g), y * (1.0 - g));
                                    (o[0].l[k], o[0].r[k]) = (x * g, y * g);
                                }
                            }
                        }
                        let round = rings && (part || round.len() > 0);
                        let (l, rr) = (&mut o[0].l[r.clone()], &mut o[0].r[r.clone()]);
                        match state {
                            // off: nothing to work out
                            State::Limiter(x) if on.holds() == Some(0.0) => x.pass(l, rr),
                            _ if !rings && on.holds() == Some(0.0) => {}
                            State::Eq(e) => e.process(l, rr, p, sr),
                            State::Peq(e, w) => {
                                e.process(l, rr, p[0], &self.bands[i], sr);
                                w.write(l, rr);
                            }
                            State::Comp(c) => {
                                let side = side.map(|s| (&s.l[r.clone()], &s.r[r.clone()]));
                                c.process(l, rr, side, p, sr)
                            }
                            State::Delay(d) => d.process(l, rr, p, sr),
                            State::Reverb(v) => v.process(l, rr, p, sr),
                            State::Hall(v) => v.process(l, rr, p, sr),
                            State::Convolution(v) => v.process(l, rr, p, sr),
                            State::FilterDelay(d) => d.process(l, rr, p, sr),
                            State::Drive(d) => d.process(l, rr, p, sr),
                            State::Amp(a) => a.process(l, rr, p, sr),
                            State::Tape(t) => t.process(l, rr, p, sr),
                            State::Limiter(x) => x.process(l, rr, p, sr),
                            State::Filter(f) => f.process(l, rr, p, sr),
                            State::Chorus(c) => c.process(l, rr, p, sr),
                            State::Flanger(f) => f.process(l, rr, p, sr),
                            State::Phaser(x) => x.process(l, rr, p, sr),
                            State::Tremolo(t) => t.process(l, rr, p, sr),
                            State::Crush(c) => c.process(l, rr, p, sr),
                            State::Gate(g) => {
                                let side = side.map(|s| (&s.l[r.clone()], &s.r[r.clone()]));
                                g.process(l, rr, side, p, sr)
                            }
                            State::Utility(u) => u.process(l, rr, p),
                            State::RingMod(m) => {
                                let side = side.map(|s| (&s.l[r.clone()], &s.r[r.clone()]));
                                m.process(l, rr, side, p, sr)
                            }
                            State::External(e) => e.0.process(l, rr, &p[..EXTERNAL_PARAMS], &[], song),
                            State::Pitch(x) => x.process(l, rr, p, sr),
                            State::Watch(_) | State::Mod(_) | State::Bands(_) | State::None => {}
                        }
                        let (spare, out) = (&self.spare, &mut o[0]);
                        if round {
                            for k in r.clone() {
                                out.l[k] += spare.l[k];
                                out.r[k] += spare.r[k];
                            }
                        } else if part && !rings {
                            for k in r.clone() {
                                let g = level(k);
                                out.l[k] = out.l[k] * g + spare.l[k] * (1.0 - g);
                                out.r[k] = out.r[k] * g + spare.r[k] * (1.0 - g);
                            }
                        }
                    }
                }
            }
            for (k, reg) in m.outs.iter().enumerate() {
                if *reg != NONE {
                    self.regs[*reg as usize] = core::mem::replace(&mut o[k], empty());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chain(mid: Option<FxModule>) -> Vec<FxModule> {
        let mut fin = FxModule::new(FxKind::In, 1);
        fin.outs[0] = 0;
        fin.params[0] = 0.0;
        fin.params[1] = 1.0;
        let mut fout = FxModule::new(FxKind::Out, 2);
        let mut v = vec![fin];
        match mid {
            Some(mut m) => {
                m.ins[0] = 0;
                m.outs[0] = 1;
                fout.ins[0] = 1;
                v.push(m);
            }
            None => fout.ins[0] = 0,
        }
        v.push(fout);
        v
    }

    /// Runs `l`/`r` through in 64-frame blocks.
    fn run(fx: &mut Fx, l: &[f32], r: &[f32]) -> Buf {
        let mut out = Buf { l: Vec::new(), r: Vec::new() };
        for (cl, cr) in l.chunks(64).zip(r.chunks(64)) {
            let mut b = Buf { l: vec![0.0; 64], r: vec![0.0; 64] };
            b.l[..cl.len()].copy_from_slice(cl);
            b.r[..cr.len()].copy_from_slice(cr);
            fx.process(&mut b, 0, cl.len(), &Transport::default());
            out.l.extend_from_slice(&b.l[..cl.len()]);
            out.r.extend_from_slice(&b.r[..cr.len()]);
        }
        out
    }

    #[test]
    fn in_to_out_passes_audio_and_width_narrows_it() {
        let l: Vec<f32> = (0..256).map(|i| (i as f32 * 0.1).sin()).collect();
        let r: Vec<f32> = (0..256).map(|i| (i as f32 * 0.07).cos()).collect();
        let mut fx = Fx::new(chain(None), 48_000.0, 64);
        let out = run(&mut fx, &l, &r);
        assert!(out.l.iter().zip(&l).all(|(a, b)| (a - b).abs() < 1e-6));
        // width 0 is mono
        let mut c = chain(None);
        c[0].params[1] = 0.0;
        let out = run(&mut Fx::new(c, 48_000.0, 64), &l, &r);
        assert_eq!(out.l, out.r);
    }

    #[test]
    fn effects_process_and_bypass_and_state_carries_over() {
        let mut d = FxModule::new(FxKind::Delay, 9);
        d.params[..4].copy_from_slice(&[0.01, 0.0, 20_000.0, 1.0]);
        let mut impulse = vec![0.0f32; 2048];
        impulse[0] = 1.0;
        let mut fx = Fx::new(chain(Some(d)), 48_000.0, 64);
        let out = run(&mut fx, &impulse, &impulse);
        assert!(out.l[0].abs() < 1e-3 && out.l[480].abs() > 0.5, "the delay moved the impulse");
        // bypassed, the impulse goes straight through
        let mut bd = d;
        bd.params[FX_PARAMS - 1] = 1.0;
        let out = run(&mut Fx::new(chain(Some(bd)), 48_000.0, 64), &impulse, &impulse);
        assert_eq!(out.l[0], 1.0);
        // a long delay half-way through its time, handed to a new node, still echoes
        let mut long = d;
        long.params[0] = 0.03;
        let mut a = Fx::new(chain(Some(long)), 48_000.0, 64);
        run(&mut a, &impulse[..256], &impulse[..256]);
        let mut b = Fx::new(chain(Some(long)), 48_000.0, 64);
        b.adopt(&mut a);
        let silence = vec![0.0f32; 2048];
        let out = run(&mut b, &silence, &silence);
        assert!(out.l.iter().any(|x| x.abs() > 0.5), "the echo survived the swap");
        // a live parameter change reaches the module
        assert!(b.set_param(1, 0, 0.02) && !b.set_param(7, 0, 1.0));
    }

    #[test]
    fn the_side_chain_drives_the_compressor() {
        // main: a quiet signal; side: a loud one from a second input register
        let mut fin = FxModule::new(FxKind::In, 1);
        fin.outs[0] = 0;
        fin.params[1] = 1.0;
        let mut s = FxModule::new(FxKind::Split, 2);
        s.ins[0] = 0;
        s.outs = [1, 2];
        s.params[0] = 0.5;
        let mut boost = FxModule::new(FxKind::Merge, 3);
        boost.ins[0] = 2;
        boost.outs[0] = 3;
        boost.params[0] = 6.0; // the side path is louder
        let mut c = FxModule::new(FxKind::Comp, 4);
        (c.ins[0], c.ins[1]) = (1, 3);
        c.outs[0] = 4;
        c.params[..5].copy_from_slice(&[-30.0, 10.0, 0.001, 0.1, 0.0]);
        let mut fout = FxModule::new(FxKind::Out, 5);
        fout.ins[0] = 4;
        let x: Vec<f32> = (0..4800).map(|i| (i as f32 * 0.05).sin() * 0.1).collect();
        let squashed = run(&mut Fx::new(vec![fin, s, boost, c, fout], 48_000.0, 64), &x, &x);
        // without the side chain the same comp (threshold -30 db) does less
        let mut plain = c;
        plain.ins[1] = NONE;
        let mut fout2 = fout;
        fout2.ins[0] = 4;
        let gentle = run(&mut Fx::new(vec![fin, s, plain, fout2], 48_000.0, 64), &x, &x);
        let peak = |b: &Buf| b.l[2400..].iter().fold(0f32, |a, v| a.max(v.abs()));
        assert!(peak(&squashed) < peak(&gentle) * 0.7, "{} vs {}", peak(&squashed), peak(&gentle));
    }

    #[test]
    fn new_effects_run_in_a_chain_and_take_a_second_input() {
        let mut u = FxModule::new(FxKind::Utility, 9);
        u.params[..4].copy_from_slice(&[6.0206, 0.0, 1.0, 0.0]);
        let out = run(&mut Fx::new(chain(Some(u)), 48_000.0, 64), &[0.25; 64], &[0.25; 64]);
        assert!(out.l.iter().all(|x| (x - 0.5).abs() < 1e-4), "+6 db doubles");
        // a gate keyed by a split-off copy at -inf stays shut
        let mut fin = FxModule::new(FxKind::In, 1);
        fin.outs[0] = 0;
        fin.params[1] = 1.0;
        let mut s = FxModule::new(FxKind::Split, 2);
        s.ins[0] = 0;
        s.outs = [1, 2];
        s.params[0] = 0.5;
        let mut quiet = FxModule::new(FxKind::Utility, 3);
        quiet.ins[0] = 2;
        quiet.outs[0] = 3;
        quiet.params[0] = -120.0;
        let mut g = FxModule::new(FxKind::Gate, 4);
        (g.ins[0], g.ins[1]) = (1, 3);
        g.outs[0] = 4;
        g.params[..5].copy_from_slice(&[-40.0, 0.001, 0.01, 0.05, -80.0]);
        let mut fout = FxModule::new(FxKind::Out, 5);
        fout.ins[0] = 4;
        let x: Vec<f32> = (0..4800).map(|i| (i as f32 * 0.05).sin() * 0.5).collect();
        let mut fx = Fx::new(vec![fin, s, quiet, g, fout], 48_000.0, 64);
        let out = run(&mut fx, &x, &x);
        assert!(out.l[480..].iter().all(|v| v.abs() < 1e-3));
        assert!(fx.reduction(3).unwrap() > 60.0);
    }

    #[test]
    fn a_path_that_looks_ahead_stays_in_time_with_the_other() {
        let mut fin = FxModule::new(FxKind::In, 1);
        fin.outs[0] = 0;
        fin.params[1] = 1.0;
        let mut s = FxModule::new(FxKind::Split, 2);
        s.ins[0] = 0;
        s.outs = [1, 2];
        s.params[0] = 0.5;
        let mut lim = FxModule::new(FxKind::Limiter, 3);
        (lim.ins[0], lim.outs[0]) = (1, 3);
        lim.params[1] = 0.1;
        let mut m = FxModule::new(FxKind::Merge, 4);
        (m.ins[0], m.ins[1], m.outs[0]) = (3, 2, 4);
        let mut fout = FxModule::new(FxKind::Out, 5);
        fout.ins[0] = 4;
        // a second way out, straight from the input
        let mut dry = FxModule::new(FxKind::Out, 6);
        dry.ins[0] = 0;
        let x: Vec<f32> = (0..960).map(|i| (i as f32 * 0.1).sin() * 0.3).collect();
        for bypass in [0.0, 1.0] {
            lim.params[FX_PARAMS - 1] = bypass;
            let mut fx = Fx::new(vec![fin, s, lim, m, fout, dry], 48_000.0, 64);
            assert_eq!(fx.latency(), 72);
            let out = run(&mut fx, &x, &x);
            assert!(out.l[..72].iter().all(|v| *v == 0.0));
            assert!(out.l[72..].iter().zip(&x).all(|(a, b)| (a - 3.0 * b).abs() < 1e-5), "three copies, in step");
        }
    }

    #[test]
    fn split_and_merge_sum_two_paths() {
        let mut fin = FxModule::new(FxKind::In, 1);
        fin.outs[0] = 0;
        fin.params[1] = 1.0;
        let mut s = FxModule::new(FxKind::Split, 2);
        s.ins[0] = 0;
        s.outs = [1, 2];
        s.params[0] = 0.5;
        let mut m = FxModule::new(FxKind::Merge, 3);
        (m.ins[0], m.ins[1]) = (1, 2);
        m.outs[0] = 3;
        let mut fout = FxModule::new(FxKind::Out, 4);
        fout.ins[0] = 3;
        let mut fx = Fx::new(vec![fin, s, m, fout], 48_000.0, 64);
        let out = run(&mut fx, &[0.25; 64], &[0.25; 64]);
        assert!(out.l.iter().all(|x| (x - 0.5).abs() < 1e-6), "both paths at unity");
    }

    #[test]
    fn effects_on_the_song_take_their_time_from_it() {
        let song = |pos: usize, bpm: f64| Transport {
            beat: pos as f64 / 48_000.0 * bpm / 60.0,
            bpm,
            playing: 1,
            ..Transport::default()
        };
        // an impulse through a delay of a dotted eighth, at two tempos
        for (len, bpm, at) in [("1/8.", 120.0, 18_000), ("1/8.", 90.0, 24_000), ("8 bars", 120.0, 48_000 * 2)] {
            let mut d = FxModule::new(FxKind::Delay, 3);
            d.params[..6].copy_from_slice(&[0.01, 0.0, 20_000.0, 1.0, 1.0, sat_dsp::sync::length(len)]);
            let mut fx = Fx::new(chain(Some(d)), 48_000.0, 64);
            let mut heard = Vec::new();
            while heard.len() < 100_000 {
                let mut b = Buf { l: vec![0.0; 64], r: vec![0.0; 64] };
                b.l[0] = if heard.is_empty() { 1.0 } else { 0.0 };
                fx.process(&mut b, 0, 64, &song(heard.len(), bpm));
                heard.extend_from_slice(&b.l);
            }
            let loudest = (0..heard.len()).max_by(|a, b| heard[*a].abs().total_cmp(&heard[*b].abs())).unwrap();
            assert!(loudest.abs_diff(at) <= 2, "{len} at {bpm}: {loudest}");
        }
        // a tremolo dips at the same places of the song however it got there
        let mut t = FxModule::new(FxKind::Tremolo, 3);
        t.params[..6].copy_from_slice(&[3.0, 1.0, 0.0, 0.0, 1.0, sat_dsp::sync::length("1/4")]);
        let render = |from: usize| {
            let mut fx = Fx::new(chain(Some(t)), 48_000.0, 64);
            let mut out = Vec::new();
            while out.len() < 24_000 {
                let mut b = Buf { l: vec![1.0; 64], r: vec![1.0; 64] };
                fx.process(&mut b, 0, 64, &song(from + out.len(), 120.0));
                out.extend_from_slice(&b.l);
            }
            out
        };
        let (a, b) = (render(0), render(10_240));
        for k in 0..10_000 {
            assert!((a[10_240 + k] - b[k]).abs() < 0.02 || k < 2_000, "{k}");
        }
        assert!(a[18_000] < 0.05 && a[6_000] > 0.95);
    }

    #[test]
    fn modulators_among_the_effects_move_their_knobs() {
        let l = vec![0.5f32; 48_000];
        // an lfo at 2 Hz, then a follower on the input, on the out's level
        for kind in [VKind::Lfo, VKind::Follower] {
            let mut m = FxModule::new(FxKind::Mod(kind), 3);
            match kind {
                VKind::Lfo => m.params[..3].copy_from_slice(&[2.0, 3.0, 1.0]),
                _ => {
                    m.ins[0] = 0;
                    m.params[..3].copy_from_slice(&[0.001, 0.1, 0.0]);
                }
            }
            m.outs = [5, 6];
            let mut mods = chain(None);
            let to = mods.len();
            mods.insert(to - 1, m);
            let curve = crate::ModCurve { min: -60.0, max: 6.0, log: false, whole: false };
            let route = Route::new(to as u16, 0, 5 + OWN_SIGNAL, -0.5, curve);
            let flat = run(&mut Fx::new(mods.clone(), 48_000.0, 64), &l, &l);
            assert!((flat.l[40_000] - 0.5).abs() < 1e-3);
            let moved = run(&mut Fx::new(mods, 48_000.0, 64).with_routes(vec![route]), &l, &l);
            let (first, second) = (moved.l[6_000], moved.l[18_000]);
            match kind {
                // up its half, down the other
                VKind::Lfo => assert!(first < 0.1 && second > 0.4, "{first} {second}"),
                _ => assert!(first < 0.2 && second < 0.2, "{first} {second}"),
            }
        }
    }
}
