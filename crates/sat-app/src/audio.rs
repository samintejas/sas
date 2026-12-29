//! Audio output: runs the engine inside the device callback, with the
//! input (once one is handed over) for monitoring.
//!
//! The callback asks for a fixed buffer (the "audio buffer" setting)
//! rather than the device's default: through PipeWire's ALSA plugin the
//! default is a small period with only two periods of buffer, shorter
//! than PipeWire's own cycle, which underruns all the time. It also tries
//! to run at real-time priority, and counts dropouts and its own load
//! instead of printing from the audio thread.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Instant;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use sat_engine::Engine;

use crate::cushion::Cushion;
use crate::midi::{self, Stamped};

/// MIDI messages one callback places; more wait for the next one.
const MAX_MIDI: usize = 1024;
/// MIDI timing resolution inside a callback, in frames.
const MIDI_GRAIN: usize = 16;
/// The same for a note's bend, pressure or slide: an expressive controller
/// sends hundreds a second for every finger, and the voices glide between
/// them anyway.
const TOUCH_GRAIN: usize = 128;

fn midi_grain(m: &sat_engine::MidiIn) -> usize {
    if matches!(m, sat_engine::MidiIn::Touch { .. }) { TOUCH_GRAIN } else { MIDI_GRAIN }
}

/// The MIDI input for the callback: the ring and the clock its messages
/// are stamped against.
pub type MidiFeed = (rtrb::Consumer<Stamped>, Instant);

/// Where the callback picks up its engine (and MIDI) on its first run.
type Slot = Arc<std::sync::Mutex<Option<(Engine, Option<MidiFeed>)>>>;

/// Largest callback the input cushion reads in one go; bigger callbacks
/// play without input.
const MAX_CALLBACK: usize = 8192;

/// The buffer used until one is chosen: past PipeWire's usual 1024-frame
/// cycle at 48 kHz once doubled, so it holds even with other apps playing.
pub const DEFAULT_BUFFER: Option<u32> = Some(1024);

/// What the callback reports to the rest of the app, through atomics.
#[derive(Debug, Default)]
pub struct Health {
    /// Dropouts (underruns or overruns) since the stream started.
    xruns: AtomicU32,
    /// The last callback's time as a share of its budget, in thousandths.
    load: AtomicU32,
    /// The highest load since it was last read, in thousandths.
    peak: AtomicU32,
    /// The callback runs at real-time priority.
    realtime: AtomicBool,
    /// The device is gone or its stream no longer runs.
    lost: AtomicBool,
    /// Callbacks so far.
    calls: AtomicU32,
    errors: Errors,
}

/// Errors a stream reports: some come without end, thousands a second, from
/// a stream that is no use any more.
#[derive(Debug, Default)]
pub struct Errors {
    row: AtomicU32,
    said: AtomicU32,
}

impl Errors {
    /// So many without a buffer in between, and the stream is given up.
    const MANY: u32 = 200;

    /// Another one. Returns whether it is time to give up the stream.
    pub fn add(&self, e: &dyn std::fmt::Display) -> bool {
        // the log is not to fill the disk
        if self.said.load(Ordering::Relaxed) < 10 {
            self.said.fetch_add(1, Ordering::Relaxed);
            eprintln!("audio error: {e}");
        }
        self.row.fetch_add(1, Ordering::Relaxed) + 1 >= Errors::MANY
    }

    /// A buffer went through.
    pub fn fine(&self) {
        self.row.store(0, Ordering::Relaxed);
    }
}

impl Health {
    /// Dropouts so far.
    pub fn xruns(&self) -> u32 {
        self.xruns.load(Ordering::Relaxed)
    }

    /// The highest callback load since the last call (1.0 = the whole
    /// budget), and resets it.
    pub fn take_peak(&self) -> f32 {
        self.peak.swap(0, Ordering::Relaxed) as f32 / 1000.0
    }

    /// The stream has ended by itself: the device was unplugged, or the
    /// sound server went away.
    pub fn lost(&self) -> bool {
        self.lost.load(Ordering::Relaxed)
    }

    /// Callbacks so far; one that stands still is a stream that hangs.
    pub fn calls(&self) -> u32 {
        self.calls.load(Ordering::Relaxed)
    }

    /// The last callback's load (1.0 = the whole budget).
    pub fn load(&self) -> f32 {
        self.load.load(Ordering::Relaxed) as f32 / 1000.0
    }

    /// Whether the callback got real-time priority.
    pub fn realtime(&self) -> bool {
        self.realtime.load(Ordering::Relaxed)
    }

    fn note_load(&self, secs: f64, budget: f64) {
        let k = (secs / budget.max(1e-9) * 1000.0).min(u32::MAX as f64) as u32;
        self.load.store(k, Ordering::Relaxed);
        self.peak.fetch_max(k, Ordering::Relaxed);
    }
}

/// Asks the OS to run the calling (audio) thread ahead of the UI. On Linux
/// that is SCHED_FIFO, which needs an rtprio limit (the `audio` or
/// `pipewire` group on most distributions); without it the thread keeps
/// its normal priority. Elsewhere the audio API already does this.
pub fn promote() -> bool {
    #[cfg(target_os = "linux")]
    {
        use thread_priority::{
            RealtimeThreadSchedulePolicy, ThreadPriority, ThreadSchedulePolicy, set_thread_priority_and_policy,
            thread_native_id,
        };
        // below PipeWire's own data thread (88), above everything else
        let prio = ThreadPriority::from_posix(thread_priority::ScheduleParams { sched_priority: 70 });
        let fifo = ThreadSchedulePolicy::Realtime(RealtimeThreadSchedulePolicy::Fifo);
        if set_thread_priority_and_policy(thread_native_id(), prio, fifo).is_ok() {
            return true;
        }
        // the next best: the most favourable normal priority allowed
        let _ = thread_priority::set_current_thread_priority(ThreadPriority::Max);
        false
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

/// A running output stream. Dropping it stops audio.
pub struct Output {
    _stream: cpal::Stream,
    /// Device sample rate.
    pub sample_rate: f64,
    /// Device description, for logs.
    pub name: String,
    /// Hands the callback the input to monitor (once).
    monitor: rtrb::Producer<rtrb::Consumer<f32>>,
    /// Output latency the device reports, in microseconds.
    latency_us: Arc<AtomicU32>,
    /// Frames per callback the device settled on (0 when it does not say).
    pub buffer: u32,
    /// Dropouts, load and priority.
    pub health: Arc<Health>,
    /// Threads the engine runs on, the callback's included.
    pub threads: usize,
}

impl Output {
    /// Lets the engine hear `input` (stereo pairs) from now on.
    pub fn monitor(&mut self, input: rtrb::Consumer<f32>) {
        let _ = self.monitor.push(input);
    }

    /// Seconds from rendering a frame to hearing it.
    pub fn latency(&self) -> f64 {
        self.latency_us.load(Ordering::Relaxed) as f64 / 1e6
    }
}

/// The device's sample rate, so the schedule can be compiled for it.
pub fn device_rate() -> Option<f64> {
    let dev = cpal::default_host().default_output_device()?;
    Some(dev.default_output_config().ok()?.sample_rate() as f64)
}

/// The buffer to ask for: `want` frames, kept inside what the device
/// supports, or the device's default.
fn buffer_size(want: Option<u32>, supported: &cpal::SupportedBufferSize) -> cpal::BufferSize {
    match (want, supported) {
        (None, _) => cpal::BufferSize::Default,
        (Some(n), cpal::SupportedBufferSize::Range { min, max }) if min <= max => {
            cpal::BufferSize::Fixed(n.clamp(*min, *max))
        }
        (Some(n), _) => cpal::BufferSize::Fixed(n),
    }
}

/// Opens the default output device with a callback of about `buffer`
/// frames (`None`: the device's default) and runs `engine` in it.
/// `max_block` must not exceed what the engine's schedule was built for.
/// If the device refuses the buffer, its default is used.
/// MIDI messages from `midi` play on the engine's live targets, placed
/// inside each buffer by when they arrived.
pub fn start(engine: Engine, max_block: usize, buffer: Option<u32>, midi: Option<MidiFeed>) -> Result<Output, String> {
    let host = cpal::default_host();
    let dev = host.default_output_device().ok_or("no output device")?;
    let supported = dev.default_output_config().map_err(|e| e.to_string())?;
    let format = supported.sample_format();
    let mut config: cpal::StreamConfig = supported.config();
    config.buffer_size = buffer_size(buffer, supported.buffer_size());
    let threads = engine.workers() + 1;
    // the engine comes back on failure, so the default can be tried with it
    let slot = Arc::new(std::sync::Mutex::new(Some((engine, midi))));
    let out = match open(&dev, format, config, max_block, &slot) {
        Ok(out) => Ok(out),
        Err(e) if config.buffer_size != cpal::BufferSize::Default => {
            eprintln!("audio: buffer {:?} refused ({e}); using the device default", config.buffer_size);
            config.buffer_size = cpal::BufferSize::Default;
            open(&dev, format, config, max_block, &slot)
        }
        Err(e) => Err(e),
    };
    out.map(|o| Output { threads, ..o })
}

fn open(
    dev: &cpal::Device,
    format: cpal::SampleFormat,
    config: cpal::StreamConfig,
    max_block: usize,
    slot: &Slot,
) -> Result<Output, String> {
    match format {
        cpal::SampleFormat::F32 => open_as::<f32>(dev, config, max_block, slot),
        cpal::SampleFormat::I16 => open_as::<i16>(dev, config, max_block, slot),
        cpal::SampleFormat::I32 => open_as::<i32>(dev, config, max_block, slot),
        cpal::SampleFormat::U16 => open_as::<u16>(dev, config, max_block, slot),
        f => Err(format!("unsupported output format {f:?}")),
    }
}

fn open_as<T: cpal::SizedSample + cpal::FromSample<f32>>(
    dev: &cpal::Device,
    config: cpal::StreamConfig,
    max_block: usize,
    slot: &Slot,
) -> Result<Output, String> {
    let channels = config.channels as usize;
    let sample_rate = config.sample_rate as f64;
    let name = dev.description().map(|d| d.to_string()).unwrap_or_else(|_| "output".into());
    let health = Arc::new(Health::default());
    let (h_cb, h_err) = (health.clone(), health.clone());
    // the callback takes the engine on its first run (an uncontended
    // try_lock, once); until then, and if the stream never starts, the
    // engine stays in the slot
    let slot_cb = slot.clone();
    let mut engine: Option<Engine> = None;
    let mut midi_in: Option<MidiFeed> = None;
    let mut events = [(0usize, sat_engine::MidiIn::AllOff); MAX_MIDI];
    let mut promoted = false;
    // scratch buffers, allocated here so the callback never allocates
    let mut left = vec![0.0f32; max_block];
    let mut right = vec![0.0f32; max_block];
    let mut cushion = Cushion::new(MAX_CALLBACK);
    let (monitor, mut monitor_rx) = rtrb::RingBuffer::<rtrb::Consumer<f32>>::new(1);
    let mut input: Option<rtrb::Consumer<f32>> = None;
    let latency_us = Arc::new(AtomicU32::new(0));
    let lat = latency_us.clone();
    let stream = dev
        .build_output_stream(
            config,
            move |data: &mut [T], info: &cpal::OutputCallbackInfo| {
                let t0 = Instant::now();
                h_cb.calls.fetch_add(1, Ordering::Relaxed);
                h_cb.errors.fine();
                if !promoted {
                    promoted = true;
                    h_cb.realtime.store(promote(), Ordering::Relaxed);
                }
                if engine.is_none()
                    && let Ok(mut g) = slot_cb.try_lock()
                    && let Some((e, m)) = g.take()
                {
                    engine = Some(e);
                    midi_in = m;
                }
                let Some(engine) = engine.as_mut() else {
                    data.fill(T::EQUILIBRIUM);
                    return;
                };
                if input.is_none()
                    && let Ok(i) = monitor_rx.pop()
                {
                    input = Some(i);
                }
                let ts = info.timestamp();
                lat.store(ts.playback.duration_since(ts.callback).as_micros() as u32, Ordering::Relaxed);
                let frames = data.len() / channels.max(1);
                // the whole callback's input at once, so it has no gaps mid-callback
                let got = match &mut input {
                    Some(i) if frames <= MAX_CALLBACK => cushion.fill(i, frames),
                    _ => 0,
                };
                // this callback's MIDI, each message at its place in the buffer
                let mut n_ev = 0;
                if let Some((rx, epoch)) = &mut midi_in {
                    let now = t0.saturating_duration_since(*epoch).as_micros() as u64;
                    while n_ev < MAX_MIDI
                        && let Ok(m) = rx.pop()
                    {
                        events[n_ev] = (midi::offset(m.at_us, now, frames, sample_rate, midi_grain(&m.msg)), m.msg);
                        n_ev += 1;
                    }
                    // arrival order is time order, so offsets only grow; keep it so
                    for i in 1..n_ev {
                        events[i].0 = events[i].0.max(events[i - 1].0);
                    }
                }
                let mut ev = 0;
                let mut done = 0;
                while done < frames {
                    while ev < n_ev && events[ev].0 <= done {
                        engine.midi(events[ev].1);
                        ev += 1;
                    }
                    let until = if ev < n_ev { events[ev].0 } else { frames };
                    let n = (until - done).min(max_block);
                    let k = got.saturating_sub(done).min(n);
                    let (il, ir) =
                        (&cushion.l[done.min(got)..done.min(got) + k], &cushion.r[done.min(got)..done.min(got) + k]);
                    engine.process_with_input(il, ir, &mut left[..n], &mut right[..n]);
                    for k in 0..n {
                        let frame = &mut data[(done + k) * channels..(done + k + 1) * channels];
                        for (ch, s) in frame.iter_mut().enumerate() {
                            // past full scale the device clips anyway; some wrap round
                            *s = T::from_sample_(match ch {
                                0 => left[k].clamp(-1.0, 1.0),
                                1 => right[k].clamp(-1.0, 1.0),
                                _ => 0.0,
                            });
                        }
                    }
                    done += n;
                }
                h_cb.note_load(t0.elapsed().as_secs_f64(), frames as f64 / sample_rate);
            },
            // this runs on the audio thread too: count, hardly ever print
            move |e| match e.kind() {
                cpal::ErrorKind::Xrun => {
                    h_err.xruns.fetch_add(1, Ordering::Relaxed);
                }
                // these leave the stream running
                cpal::ErrorKind::DeviceChanged | cpal::ErrorKind::RealtimeDenied => {}
                cpal::ErrorKind::DeviceNotAvailable
                | cpal::ErrorKind::HostUnavailable
                | cpal::ErrorKind::StreamInvalidated => h_err.lost.store(true, Ordering::Relaxed),
                _ => {
                    if h_err.errors.add(&e) {
                        h_err.lost.store(true, Ordering::Relaxed);
                    }
                }
            },
            None,
        )
        .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    let buffer = stream.buffer_size().unwrap_or(0);
    Ok(Output { _stream: stream, sample_rate, name, monitor, latency_us, buffer, health, threads: 1 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_errors_without_end_give_up_a_stream() {
        let e = Errors::default();
        for _ in 0..50 {
            assert!((0..100).all(|_| !e.add(&"again")));
            e.fine();
        }
        assert!((0..Errors::MANY).any(|_| e.add(&"again")));
        assert_eq!(e.said.load(Ordering::Relaxed), 10);
    }

    #[test]
    fn the_buffer_stays_inside_what_the_device_takes() {
        let range = cpal::SupportedBufferSize::Range { min: 64, max: 4096 };
        assert_eq!(buffer_size(Some(1024), &range), cpal::BufferSize::Fixed(1024));
        assert_eq!(buffer_size(Some(8192), &range), cpal::BufferSize::Fixed(4096));
        assert_eq!(buffer_size(Some(16), &range), cpal::BufferSize::Fixed(64));
        assert_eq!(buffer_size(None, &range), cpal::BufferSize::Default);
        assert_eq!(buffer_size(Some(512), &cpal::SupportedBufferSize::Unknown), cpal::BufferSize::Fixed(512));
    }

    /// Plays a silent schedule on the default output for a moment
    /// (`cargo test -p sat-app -- --ignored`, needs an output device).
    #[test]
    #[ignore]
    fn opens_the_default_output() {
        use sat_engine::{InputChannel, Monitor, MonitorMode, NodeId, NodeKind, ScheduleBuilder};
        let mut b = ScheduleBuilder::new(device_rate().unwrap_or(48_000.0), 1024);
        let m = NodeId(1);
        b.node(m, NodeKind::Monitor(Box::new(Monitor::new(MonitorMode::Off, InputChannel::Left))), vec![]);
        let (e, h) = sat_engine::engine(b.build(m).unwrap(), 8);
        let out = start(e, 1024, Some(1024), None).expect("output");
        std::thread::sleep(std::time::Duration::from_millis(500));
        eprintln!("buffer {} xruns {} realtime {}", out.buffer, out.health.xruns(), out.health.realtime());
        assert!(h.telemetry().blocks() > 0, "the callback ran");
    }

    /// Notes from the MIDI ring sound on the live target through the real
    /// callback (`cargo test -p sat-app -- --ignored`, needs an output device).
    #[test]
    #[ignore]
    fn midi_notes_play_through_the_callback() {
        use sat_engine::{Command, LiveTargets, MidiIn, NodeId, NodeKind, ScheduleBuilder, Synth, Wave};
        let mut b = ScheduleBuilder::new(device_rate().unwrap_or(48_000.0), 1024);
        let s = NodeId(1);
        b.node(s, NodeKind::Synth(Box::new(Synth::new(Vec::new(), Wave::Saw, 0.5))), vec![]);
        let (e, mut h) = sat_engine::engine(b.build(s).unwrap(), 8);
        h.send(Command::LiveTargets(LiveTargets::new([s]))).unwrap();
        let (mut tx, rx) = rtrb::RingBuffer::new(16);
        let epoch = Instant::now();
        let _out = start(e, 1024, Some(1024), Some((rx, epoch))).expect("output");
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert_eq!(h.telemetry().peaks().0, 0.0, "silent before a note");
        let at_us = epoch.elapsed().as_micros() as u64;
        tx.push(Stamped { at_us, msg: MidiIn::Note { pitch: 60, velocity: 1.0, on: true } }).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(h.telemetry().peaks().0 > 0.05, "the held note sounds");
        let at_us = epoch.elapsed().as_micros() as u64;
        tx.push(Stamped { at_us, msg: MidiIn::Note { pitch: 60, velocity: 0.0, on: false } }).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(600));
        assert!(h.telemetry().peaks().0 < 1e-3, "released");
    }
}
