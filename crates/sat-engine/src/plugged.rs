//! A hosted plugin as a track's instrument: turns the notes the instrument
//! node plays into events for the plugin, and runs it once a block.
//!
//! The other instruments run a stretch at a time between notes. A plugin is
//! in another process, so instead the stretches only count time, the events
//! gather with the sample they fall on, and the plugin plays the block at
//! its end.

use crate::fx::Ext;
use crate::instrument::{MAX_PARAMS, MOD_TICK};
use crate::latency::Line;
use crate::schedule::Buf;
use crate::touch::{TOUCH_DIMS, Touch, TouchCurves};
use crate::transport::{PlugEvent, Transport};
use crate::{NoteEvent, Rolled};

/// Most notes held at once.
const MAX_HELD: usize = 64;
/// Most events in one block. The last few are kept for releases.
pub(crate) const MAX_EVENTS: usize = 512;
/// Events kept free for releases: one for each note held.
const SPARE: usize = MAX_HELD + 1;
/// The touch dimensions as events, in [`TouchCurves`] order.
const DIMS: [u16; TOUCH_DIMS] = [PlugEvent::BEND, PlugEvent::PRESSURE, PlugEvent::SLIDE];

#[derive(Debug, Clone, Copy, Default)]
struct Held {
    id: i32,
    key: u8,
    /// Samples left until it is released.
    left: i64,
    touch: Touch,
    /// The touch values last sent.
    sent: [f32; TOUCH_DIMS],
}

/// A plugin playing a layer of an instrument.
#[derive(Debug, Clone)]
pub(crate) struct Plugged {
    /// Names the plugin across schedules.
    pub(crate) key: u64,
    /// Its processor: silent without one.
    ext: Option<Ext>,
    /// Level (dB), then the plugin's knobs.
    pub(crate) params: [f32; MAX_PARAMS],
    held: Box<[Held; MAX_HELD]>,
    n: usize,
    next: i32,
    events: Box<[PlugEvent; MAX_EVENTS]>,
    count: usize,
    /// Samples of the block counted so far.
    at: usize,
}

impl Plugged {
    pub(crate) fn new(key: u64, ext: Option<Box<dyn crate::External>>, params: [f32; MAX_PARAMS]) -> Plugged {
        let mut p = Plugged {
            key,
            ext: ext.map(Ext),
            params,
            held: Box::new([Held::default(); MAX_HELD]),
            n: 0,
            next: 0,
            events: Box::new([PlugEvent::default(); MAX_EVENTS]),
            count: 0,
            at: 0,
        };
        // whatever the plugin was playing for an instrument that is gone;
        // one that carries on takes this back
        p.push(PlugEvent::ALL_OFF, 0, 0, 0.0);
        p
    }

    /// How late its sound is, in samples.
    pub(crate) fn latency(&self) -> usize {
        self.ext.as_ref().map_or(0, |e| e.0.latency())
    }

    fn push(&mut self, kind: u16, id: i32, key: u8, value: f32) {
        let room = match kind {
            PlugEvent::OFF | PlugEvent::ALL_OFF => MAX_EVENTS,
            _ => MAX_EVENTS - SPARE,
        };
        if self.count < room {
            self.events[self.count] = PlugEvent { at: self.at as u32, id, kind, key: key as u16, value };
            self.count += 1;
        }
    }

    /// Starts a note.
    pub(crate) fn start(&mut self, e: &NoteEvent, rolled: Rolled) {
        if self.count >= MAX_EVENTS - SPARE - 6 {
            return;
        }
        // the same pitch again, or no room: the older note ends first
        let same = self.held[..self.n].iter().position(|h| h.key == e.pitch);
        if let Some(i) = same.or((self.n == MAX_HELD).then_some(0)) {
            self.off(i);
        }
        self.next = self.next.wrapping_add(1) & 0x3fff_ffff;
        let id = self.next;
        self.push(PlugEvent::ON, id, e.pitch, rolled.velocity);
        if rolled.gain != 1.0 {
            self.push(PlugEvent::GAIN, id, e.pitch, rolled.gain);
        }
        if rolled.pan != 0.0 {
            self.push(PlugEvent::PAN, id, e.pitch, rolled.pan);
        }
        self.held[self.n] =
            Held { id, key: e.pitch, left: e.len.max(1), touch: Touch::start(e), sent: [0.0; TOUCH_DIMS] };
        self.n += 1;
    }

    /// Releases held note `i`.
    fn off(&mut self, i: usize) {
        let h = self.held[i];
        self.push(PlugEvent::OFF, h.id, h.key, 0.0);
        self.held.copy_within(i + 1..self.n, i);
        self.n -= 1;
    }

    /// Releases the note played live at `pitch`.
    pub(crate) fn release_live(&mut self, pitch: u8) {
        if let Some(i) = self.held[..self.n].iter().position(|h| h.key == pitch && h.left > crate::LIVE_HOLD / 2) {
            self.off(i);
        }
    }

    /// Releases every note.
    pub(crate) fn release_all(&mut self) {
        while self.n > 0 {
            self.off(self.n - 1);
        }
    }

    /// Moves dimension `dim` of the note played live at `pitch`.
    pub(crate) fn touch_live(&mut self, pitch: u8, dim: usize, v: f32) {
        let live = self.held[..self.n].iter_mut().filter(|h| h.key == pitch && h.left > crate::LIVE_HOLD / 2);
        live.for_each(|h| h.touch.set(dim, v));
    }

    pub(crate) fn remap(&mut self, old: &[TouchCurves], new: &[TouchCurves]) {
        self.held[..self.n].iter_mut().for_each(|h| h.touch.remap(old, new));
    }

    /// Carries on from `old`, the same plugin in the schedule before.
    pub(crate) fn adopt(&mut self, old: &Plugged) {
        *self.held = *old.held;
        *self.events = *old.events;
        (self.n, self.next, self.count, self.at) = (old.n, old.next, old.count, 0);
    }

    /// Counts `len` samples on, releasing the notes that end in them and
    /// moving the ones that bend.
    pub(crate) fn pass(&mut self, curves: &[TouchCurves], len: usize) {
        let from = self.at;
        let mut i = 0;
        while i < self.n {
            let left = self.held[i].left;
            let n = left.min(len as i64) as usize;
            if self.held[i].touch.on {
                for k in 0..n {
                    let v = self.held[i].touch.next(curves);
                    if !k.is_multiple_of(MOD_TICK as usize) {
                        continue;
                    }
                    self.at = from + k;
                    for (d, (&kind, v)) in DIMS.iter().zip(v).enumerate() {
                        if (v - self.held[i].sent[d]).abs() > 1e-4 {
                            let h = &mut self.held[i];
                            h.sent[d] = v;
                            let (id, key) = (h.id, h.key);
                            self.push(kind, id, key, v);
                        }
                    }
                }
            }
            if left <= len as i64 && left < crate::LIVE_HOLD / 2 {
                self.at = from + n;
                self.off(i);
                continue;
            }
            if left < crate::LIVE_HOLD / 2 {
                self.held[i].left -= len as i64;
            }
            i += 1;
        }
        self.at = from + len;
    }

    /// Plays the block counted so far into `out[..len]`.
    pub(crate) fn play(&mut self, out: &mut Buf, len: usize, song: &Transport) {
        let (l, r) = (&mut out.l[..len], &mut out.r[..len]);
        l.fill(0.0);
        r.fill(0.0);
        // a plugin wants them in time order; an insertion sort keeps the
        // order of those at one sample, and allocates nothing
        let events = &mut self.events[..self.count];
        for i in 1..events.len() {
            let mut j = i;
            while j > 0 && events[j - 1].at > events[j].at {
                events.swap(j - 1, j);
                j -= 1;
            }
        }
        for e in events.iter_mut() {
            e.at = e.at.min(len.saturating_sub(1) as u32);
        }
        if let Some(e) = &mut self.ext {
            e.0.process(l, r, &self.params[1..], events, song);
            let g = sat_dsp::db_gain(self.params[0]);
            l.iter_mut().chain(r).for_each(|x| *x *= g);
        }
        self.count = 0;
        self.at = 0;
    }
}

/// A layer that waits for its block to be over before it is heard: a
/// plugin, or an instrument next to a plugin that is later than it.
#[derive(Debug, Clone)]
pub(crate) struct Late {
    /// The layer's own sound, from sample 0.
    pub(crate) buf: Buf,
    pub(crate) line: Line,
    /// Samples written so far.
    pub(crate) at: usize,
}
