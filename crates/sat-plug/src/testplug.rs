//! The crash-test plugin: a CLAP gain effect that can also panic, abort or
//! hang on request, to prove a misbehaving plugin cannot take the set down.
//!
//! It is built into `sat-plughost` (load it as `builtin:crash-test`) and is
//! also what the `sat-testplug` library exports as its `clap_entry`, so the
//! same code is loaded through `dlopen` too.
//!
//! It saves and loads its parameter values as its state (three f64, little
//! endian).
//!
//! Parameters: 0 `gain` (dB, -60 to 12), 1 `mode` (0 run, 1 panic, 2 abort,
//! 3 hang), 2 `leak` (MB to leak per block, 0 to 8).
//!
//! A second plugin, `builtin:late-test`, is the same with its output
//! [`LATE`] samples late, which it reports as its latency.
//!
//! A third, `builtin:synth-test`, is an instrument: each note is a constant
//! of its velocity on the left (`key / 128 + tuning` on the right) from the
//! sample it starts at to the one it ends at. Its `leak` parameter instead
//! makes it move its own `gain` to that many dB, as if by hand.

use std::ffi::{CStr, c_char, c_void};
use std::ptr;

use clap_sys::audio_buffer::clap_audio_buffer;
use clap_sys::entry::clap_plugin_entry;
use clap_sys::events::{
    CLAP_CORE_EVENT_SPACE_ID, CLAP_EVENT_NOTE_EXPRESSION, CLAP_EVENT_NOTE_OFF, CLAP_EVENT_NOTE_ON,
    CLAP_EVENT_PARAM_VALUE, CLAP_NOTE_EXPRESSION_TUNING, clap_event_note, clap_event_note_expression,
    clap_event_param_value, clap_input_events, clap_output_events,
};
use clap_sys::ext::audio_ports::{
    CLAP_AUDIO_PORT_IS_MAIN, CLAP_EXT_AUDIO_PORTS, CLAP_PORT_STEREO, clap_audio_port_info, clap_plugin_audio_ports,
};
use clap_sys::ext::note_ports::{
    CLAP_EXT_NOTE_PORTS, CLAP_NOTE_DIALECT_CLAP, clap_note_port_info, clap_plugin_note_ports,
};
use clap_sys::ext::gui::{CLAP_EXT_GUI, clap_plugin_gui, clap_window};
use clap_sys::ext::latency::{CLAP_EXT_LATENCY, clap_plugin_latency};
use clap_sys::ext::params::{CLAP_EXT_PARAMS, clap_param_info, clap_plugin_params};
use clap_sys::ext::state::{CLAP_EXT_STATE, clap_plugin_state};
use clap_sys::factory::plugin_factory::{CLAP_PLUGIN_FACTORY_ID, clap_plugin_factory};
use clap_sys::host::clap_host;
use clap_sys::id::clap_id;
use clap_sys::plugin::{clap_plugin, clap_plugin_descriptor};
use clap_sys::process::{CLAP_PROCESS_CONTINUE, CLAP_PROCESS_ERROR, clap_process, clap_process_status};
use clap_sys::stream::{clap_istream, clap_ostream};
use clap_sys::version::CLAP_VERSION;

/// The plugin's id.
pub const ID: &CStr = c"sat.test.crash";

/// The id of the plugin that is late.
pub const LATE_ID: &CStr = c"sat.test.late";

/// The id of the instrument.
pub const SYNTH_ID: &CStr = c"sat.test.synth";

/// Its latency in samples.
pub const LATE: usize = 300;

/// Parameter ids.
pub const GAIN: clap_id = 0;
/// See [`GAIN`].
pub const MODE: clap_id = 1;
/// See [`GAIN`].
pub const LEAK: clap_id = 2;

/// Modes.
pub const RUN: f64 = 0.0;
/// See [`RUN`].
pub const PANIC: f64 = 1.0;
/// See [`RUN`].
pub const ABORT: f64 = 2.0;
/// See [`RUN`].
pub const HANG: f64 = 3.0;

struct Features([*const c_char; 3]);
unsafe impl Sync for Features {}
static FEATURES: Features = Features([c"audio-effect".as_ptr(), c"utility".as_ptr(), ptr::null()]);

static DESCRIPTOR: clap_plugin_descriptor = clap_plugin_descriptor {
    clap_version: CLAP_VERSION,
    id: ID.as_ptr(),
    name: c"sat crash test".as_ptr(),
    vendor: c"sat".as_ptr(),
    url: c"".as_ptr(),
    manual_url: c"".as_ptr(),
    support_url: c"".as_ptr(),
    version: c"1.0.0".as_ptr(),
    description: c"A gain that can panic, abort, hang or leak on request".as_ptr(),
    features: &FEATURES.0 as *const _ as *const *const c_char,
};

static LATE_DESCRIPTOR: clap_plugin_descriptor = clap_plugin_descriptor {
    clap_version: CLAP_VERSION,
    id: LATE_ID.as_ptr(),
    name: c"sat late test".as_ptr(),
    vendor: c"sat".as_ptr(),
    url: c"".as_ptr(),
    manual_url: c"".as_ptr(),
    support_url: c"".as_ptr(),
    version: c"1.0.0".as_ptr(),
    description: c"The crash test with its output late".as_ptr(),
    features: &FEATURES.0 as *const _ as *const *const c_char,
};

/// The built-in plugin called `name` after `builtin:`.
pub(crate) fn named(name: &str) -> Option<&'static clap_plugin_descriptor> {
    match name {
        "crash-test" => Some(&DESCRIPTOR),
        "late-test" => Some(&LATE_DESCRIPTOR),
        "synth-test" => Some(&SYNTH_DESCRIPTOR),
        _ => None,
    }
}

struct SynthFeatures([*const c_char; 3]);
unsafe impl Sync for SynthFeatures {}
static SYNTH_FEATURES: SynthFeatures = SynthFeatures([c"instrument".as_ptr(), c"synthesizer".as_ptr(), ptr::null()]);

static SYNTH_DESCRIPTOR: clap_plugin_descriptor = clap_plugin_descriptor {
    clap_version: CLAP_VERSION,
    id: SYNTH_ID.as_ptr(),
    name: c"sat synth test".as_ptr(),
    vendor: c"sat".as_ptr(),
    url: c"".as_ptr(),
    manual_url: c"".as_ptr(),
    support_url: c"".as_ptr(),
    version: c"1.0.0".as_ptr(),
    description: c"A square per note, and what it is told about the song".as_ptr(),
    features: &SYNTH_FEATURES.0 as *const _ as *const *const c_char,
};

/// The entry point a host looks up.
pub static ENTRY: clap_plugin_entry = clap_plugin_entry {
    clap_version: CLAP_VERSION,
    init: Some(entry_init),
    deinit: Some(entry_deinit),
    get_factory: Some(entry_get_factory),
};

static FACTORY: clap_plugin_factory = clap_plugin_factory {
    get_plugin_count: Some(factory_count),
    get_plugin_descriptor: Some(factory_descriptor),
    create_plugin: Some(factory_create),
};

static PARAMS: clap_plugin_params = clap_plugin_params {
    count: Some(params_count),
    get_info: Some(params_info),
    get_value: Some(params_value),
    value_to_text: None,
    text_to_value: None,
    flush: Some(params_flush),
};

static LATENCY: clap_plugin_latency = clap_plugin_latency { get: Some(latency_get) };

static STATE: clap_plugin_state = clap_plugin_state { save: Some(state_save), load: Some(state_load) };

const INFO: [(&CStr, f64, f64, f64); 3] =
    [(c"gain", -60.0, 12.0, 0.0), (c"mode", 0.0, 3.0, 0.0), (c"leak", 0.0, 8.0, 0.0)];

struct Plugin {
    clap: clap_plugin,
    values: [f64; 3],
    leaked: Vec<Vec<u8>>,
    /// What the late plugin holds back, per channel (empty: not late).
    held: [std::collections::VecDeque<f32>; 2],
    /// The instrument's sounding notes (id, key, velocity, tuning), if it
    /// is one.
    notes: Option<Vec<(i32, i16, f64, f64)>>,
}

unsafe extern "C" fn entry_init(_path: *const c_char) -> bool {
    true
}

unsafe extern "C" fn entry_deinit() {}

unsafe extern "C" fn entry_get_factory(id: *const c_char) -> *const c_void {
    // SAFETY: the host passes a nul-terminated id.
    if !id.is_null() && unsafe { CStr::from_ptr(id) } == CLAP_PLUGIN_FACTORY_ID {
        &FACTORY as *const _ as *const c_void
    } else {
        ptr::null()
    }
}

unsafe extern "C" fn factory_count(_f: *const clap_plugin_factory) -> u32 {
    3
}

unsafe extern "C" fn factory_descriptor(_f: *const clap_plugin_factory, index: u32) -> *const clap_plugin_descriptor {
    match index {
        0 => &DESCRIPTOR,
        1 => &LATE_DESCRIPTOR,
        2 => &SYNTH_DESCRIPTOR,
        _ => ptr::null(),
    }
}

unsafe extern "C" fn factory_create(
    _f: *const clap_plugin_factory,
    _host: *const clap_host,
    id: *const c_char,
) -> *const clap_plugin {
    // SAFETY: the host passes a nul-terminated id.
    let (desc, late, synth) = match (!id.is_null()).then(|| unsafe { CStr::from_ptr(id) }) {
        Some(i) if i == ID => (&DESCRIPTOR, 0, false),
        Some(i) if i == LATE_ID => (&LATE_DESCRIPTOR, LATE, false),
        Some(i) if i == SYNTH_ID => (&SYNTH_DESCRIPTOR, 0, true),
        _ => return ptr::null(),
    };
    let p = Box::new(Plugin {
        clap: clap_plugin {
            desc,
            plugin_data: ptr::null_mut(),
            init: Some(plugin_init),
            destroy: Some(plugin_destroy),
            activate: Some(plugin_activate),
            deactivate: Some(plugin_noop),
            start_processing: Some(plugin_start),
            stop_processing: Some(plugin_noop),
            reset: Some(plugin_noop),
            process: Some(plugin_process),
            get_extension: Some(plugin_extension),
            on_main_thread: Some(plugin_noop),
        },
        values: INFO.map(|i| i.3),
        leaked: Vec::new(),
        held: std::array::from_fn(|_| vec![0.0; late].into()),
        notes: synth.then(Vec::new),
    });
    let raw = Box::into_raw(p);
    // SAFETY: just allocated; clap is the first field, so the plugin
    // pointer and the clap_plugin pointer are the same.
    unsafe {
        (*raw).clap.plugin_data = raw as *mut c_void;
        &(*raw).clap
    }
}

/// The plugin behind a `clap_plugin` pointer.
///
/// # Safety
/// `p` must come from [`factory_create`] and not be destroyed.
unsafe fn this<'a>(p: *const clap_plugin) -> &'a mut Plugin {
    // SAFETY: per the caller; plugin_data points at the boxed Plugin.
    unsafe { &mut *((*p).plugin_data as *mut Plugin) }
}

unsafe extern "C" fn plugin_init(_p: *const clap_plugin) -> bool {
    true
}

unsafe extern "C" fn plugin_destroy(p: *const clap_plugin) {
    // SAFETY: created by factory_create with Box::into_raw.
    unsafe { drop(Box::from_raw((*p).plugin_data as *mut Plugin)) };
}

unsafe extern "C" fn plugin_activate(_p: *const clap_plugin, _sr: f64, _min: u32, _max: u32) -> bool {
    true
}

unsafe extern "C" fn plugin_start(_p: *const clap_plugin) -> bool {
    true
}

unsafe extern "C" fn plugin_noop(_p: *const clap_plugin) {}

unsafe extern "C" fn plugin_extension(p: *const clap_plugin, id: *const c_char) -> *const c_void {
    // SAFETY: the host passes a nul-terminated id.
    if id.is_null() {
        return ptr::null();
    }
    match unsafe { CStr::from_ptr(id) } {
        i if i == CLAP_EXT_PARAMS => &PARAMS as *const _ as *const c_void,
        i if i == CLAP_EXT_LATENCY => &LATENCY as *const _ as *const c_void,
        i if i == CLAP_EXT_GUI => &GUI as *const _ as *const c_void,
        i if i == CLAP_EXT_AUDIO_PORTS => &PORTS as *const _ as *const c_void,
        // SAFETY: the host's plugin.
        i if i == CLAP_EXT_NOTE_PORTS && unsafe { this(p) }.notes.is_some() => &NOTES as *const _ as *const c_void,
        i if i == CLAP_EXT_STATE => &STATE as *const _ as *const c_void,
        _ => ptr::null(),
    }
}

static PORTS: clap_plugin_audio_ports = clap_plugin_audio_ports { count: Some(ports_count), get: Some(ports_get) };

unsafe extern "C" fn ports_count(p: *const clap_plugin, input: bool) -> u32 {
    // SAFETY: the host's plugin.
    !(input && unsafe { this(p) }.notes.is_some()) as u32
}

unsafe extern "C" fn ports_get(_p: *const clap_plugin, i: u32, _in: bool, info: *mut clap_audio_port_info) -> bool {
    // SAFETY: the host passes a writable info struct.
    let x = unsafe { &mut *info };
    x.id = 0;
    x.name = [0; clap_sys::string_sizes::CLAP_NAME_SIZE];
    x.flags = CLAP_AUDIO_PORT_IS_MAIN;
    x.channel_count = 2;
    x.port_type = CLAP_PORT_STEREO.as_ptr();
    x.in_place_pair = clap_sys::id::CLAP_INVALID_ID;
    i == 0
}

/// An empty window: enough to open and close one.
static GUI: clap_plugin_gui = clap_plugin_gui {
    is_api_supported: Some(gui_supported),
    get_preferred_api: None,
    create: Some(gui_supported),
    destroy: Some(plugin_noop),
    set_scale: None,
    get_size: Some(gui_size),
    can_resize: None,
    get_resize_hints: None,
    adjust_size: None,
    set_size: None,
    set_parent: Some(gui_parent),
    set_transient: None,
    suggest_title: None,
    show: None,
    hide: None,
};

unsafe extern "C" fn gui_supported(_p: *const clap_plugin, _api: *const c_char, floating: bool) -> bool {
    !floating
}

unsafe extern "C" fn gui_size(_p: *const clap_plugin, w: *mut u32, h: *mut u32) -> bool {
    // SAFETY: the host gives room for both.
    unsafe { (*w, *h) = (320, 200) };
    true
}

unsafe extern "C" fn gui_parent(_p: *const clap_plugin, _w: *const clap_window) -> bool {
    true
}

static NOTES: clap_plugin_note_ports = clap_plugin_note_ports { count: Some(notes_count), get: Some(notes_get) };

unsafe extern "C" fn notes_count(_p: *const clap_plugin, input: bool) -> u32 {
    input as u32
}

unsafe extern "C" fn notes_get(_p: *const clap_plugin, i: u32, input: bool, info: *mut clap_note_port_info) -> bool {
    // SAFETY: the host passes a writable info struct.
    let x = unsafe { &mut *info };
    x.id = 0;
    x.supported_dialects = CLAP_NOTE_DIALECT_CLAP;
    x.preferred_dialect = CLAP_NOTE_DIALECT_CLAP;
    x.name = [0; clap_sys::string_sizes::CLAP_NAME_SIZE];
    i == 0 && input
}

/// The instrument's block: every sample hears the notes on at it.
///
/// # Safety
/// `pr` must be the host's, with one stereo output.
unsafe fn synth(pl: &mut Plugin, pr: &clap_process) {
    // SAFETY: per the caller; the host's own event list and buffers.
    unsafe {
        let list = &*pr.in_events;
        let n = list.size.map_or(0, |f| f(pr.in_events));
        let out = &*pr.audio_outputs;
        let (l, r) = (*out.data32, *out.data32.add(1));
        let gain = 10f64.powf(pl.values[GAIN as usize] / 20.0);
        let notes = pl.notes.as_mut().expect("an instrument");
        let mut next = 0;
        for k in 0..pr.frames_count {
            while next < n {
                let e = list.get.map_or(ptr::null(), |f| f(pr.in_events, next));
                if (*e).time > k {
                    break;
                }
                next += 1;
                match (*e).type_ {
                    CLAP_EVENT_NOTE_ON => {
                        let e = &*(e as *const clap_event_note);
                        notes.push((e.note_id, e.key, e.velocity, 0.0));
                    }
                    CLAP_EVENT_NOTE_OFF => {
                        let e = &*(e as *const clap_event_note);
                        notes.retain(|x| x.0 != e.note_id);
                    }
                    CLAP_EVENT_NOTE_EXPRESSION => {
                        let e = &*(e as *const clap_event_note_expression);
                        let tuned = notes.iter_mut().filter(|x| x.0 == e.note_id);
                        if e.expression_id == CLAP_NOTE_EXPRESSION_TUNING {
                            tuned.for_each(|x| x.3 = e.value);
                        }
                    }
                    _ => {}
                }
            }
            *l.add(k as usize) = (notes.iter().map(|x| x.2).sum::<f64>() * gain) as f32;
            *r.add(k as usize) = (notes.iter().map(|x| x.1 as f64 / 128.0 + x.3).sum::<f64>() * gain) as f32;
        }
        let to = pl.values[LEAK as usize];
        if to != 0.0 && pl.values[GAIN as usize] != to {
            pl.values[GAIN as usize] = to;
            let e = clap_event_param_value {
                header: clap_sys::events::clap_event_header {
                    size: size_of::<clap_event_param_value>() as u32,
                    time: 0,
                    space_id: CLAP_CORE_EVENT_SPACE_ID,
                    type_: CLAP_EVENT_PARAM_VALUE,
                    flags: 0,
                },
                param_id: GAIN,
                cookie: ptr::null_mut(),
                note_id: -1,
                port_index: -1,
                channel: -1,
                key: -1,
                value: to,
            };
            if let Some(push) = (*pr.out_events).try_push {
                push(pr.out_events, &e.header);
            }
        }
    }
}

unsafe extern "C" fn latency_get(p: *const clap_plugin) -> u32 {
    // SAFETY: the host's plugin.
    unsafe { this(p) }.held[0].len() as u32
}

unsafe extern "C" fn state_save(p: *const clap_plugin, stream: *const clap_ostream) -> bool {
    // SAFETY: the host's plugin and a valid stream.
    let (pl, s) = unsafe { (this(p), &*stream) };
    let Some(write) = s.write else { return false };
    let bytes: Vec<u8> = pl.values.iter().flat_map(|v| v.to_le_bytes()).collect();
    let mut at = 0;
    while at < bytes.len() {
        // SAFETY: the rest of `bytes`, valid for the call.
        let n = unsafe { write(stream, bytes[at..].as_ptr() as *const c_void, (bytes.len() - at) as u64) };
        if n <= 0 {
            return false;
        }
        at += n as usize;
    }
    true
}

unsafe extern "C" fn state_load(p: *const clap_plugin, stream: *const clap_istream) -> bool {
    // SAFETY: the host's plugin and a valid stream.
    let (pl, s) = unsafe { (this(p), &*stream) };
    let Some(read) = s.read else { return false };
    let mut bytes = [0u8; 24];
    let mut at = 0;
    while at < bytes.len() {
        // SAFETY: room for the rest of `bytes`.
        let n = unsafe { read(stream, bytes[at..].as_mut_ptr() as *mut c_void, (bytes.len() - at) as u64) };
        if n <= 0 {
            return false;
        }
        at += n as usize;
    }
    for (i, v) in pl.values.iter_mut().enumerate() {
        let x = f64::from_le_bytes(bytes[i * 8..i * 8 + 8].try_into().unwrap_or_default());
        let (_, lo, hi, _) = INFO[i];
        // a saved crash mode would crash again on load: it comes back running
        *v = if i == MODE as usize { RUN } else { x.clamp(lo, hi) };
    }
    true
}

/// Applies the parameter events in `list`.
///
/// # Safety
/// `list` must be null or a valid host event list.
unsafe fn read_events(pl: &mut Plugin, list: *const clap_input_events) {
    if list.is_null() {
        return;
    }
    // SAFETY: per the caller.
    let l = unsafe { &*list };
    let (Some(size), Some(get)) = (l.size, l.get) else { return };
    // SAFETY: the host's own list callbacks.
    for i in 0..unsafe { size(list) } {
        let e = unsafe { get(list, i) };
        if e.is_null() {
            continue;
        }
        // SAFETY: a header the host owns for this call.
        let h = unsafe { &*e };
        if h.space_id == CLAP_CORE_EVENT_SPACE_ID && h.type_ == CLAP_EVENT_PARAM_VALUE {
            // SAFETY: the type says it is a param value event.
            let v = unsafe { &*(e as *const clap_event_param_value) };
            if let Some(x) = pl.values.get_mut(v.param_id as usize) {
                let (_, lo, hi, _) = INFO[v.param_id as usize];
                *x = v.value.clamp(lo, hi);
            }
        }
    }
}

unsafe extern "C" fn plugin_process(p: *const clap_plugin, process: *const clap_process) -> clap_process_status {
    // SAFETY: the host calls with its own plugin and a valid process struct.
    let (pl, pr) = unsafe { (this(p), &*process) };
    unsafe { read_events(pl, pr.in_events) };
    match pl.values[MODE as usize].round() {
        m if m == PANIC => panic!("crash test: panic in process"),
        m if m == ABORT => std::process::abort(),
        m if m == HANG => loop {
            std::thread::sleep(std::time::Duration::from_secs(1));
        },
        _ => {}
    }
    if pl.notes.is_some() {
        // SAFETY: the host's process struct.
        unsafe { synth(pl, pr) };
        return CLAP_PROCESS_CONTINUE;
    }
    let leak = pl.values[LEAK as usize].round() as usize;
    if leak > 0 {
        pl.leaked.push(vec![1u8; leak << 20]);
    }
    if pr.audio_inputs_count < 1 || pr.audio_outputs_count < 1 {
        return CLAP_PROCESS_ERROR;
    }
    let g = 10f64.powf(pl.values[GAIN as usize] / 20.0) as f32;
    let n = pr.frames_count as usize;
    // SAFETY: the host gives one input and one output buffer of `n` frames.
    let (input, output): (&clap_audio_buffer, &clap_audio_buffer) = unsafe { (&*pr.audio_inputs, &*pr.audio_outputs) };
    let ch = input.channel_count.min(output.channel_count) as usize;
    for c in 0..ch {
        // SAFETY: as above, `ch` channels of `n` frames each.
        let (a, b) = unsafe { (*input.data32.add(c), *output.data32.add(c)) };
        for k in 0..n {
            let mut x = unsafe { *a.add(k) } * g;
            if let Some(h) = pl.held.get_mut(c).filter(|h| !h.is_empty()) {
                h.push_back(x);
                x = h.pop_front().unwrap_or(0.0);
            }
            unsafe { *b.add(k) = x };
        }
    }
    CLAP_PROCESS_CONTINUE
}

unsafe extern "C" fn params_count(_p: *const clap_plugin) -> u32 {
    INFO.len() as u32
}

unsafe extern "C" fn params_info(_p: *const clap_plugin, index: u32, info: *mut clap_param_info) -> bool {
    let Some((name, lo, hi, def)) = INFO.get(index as usize) else { return false };
    // SAFETY: the host passes a writable info struct.
    let i = unsafe { &mut *info };
    i.id = index;
    i.flags = 0;
    i.cookie = ptr::null_mut();
    i.name = [0; clap_sys::string_sizes::CLAP_NAME_SIZE];
    for (d, s) in i.name.iter_mut().zip(name.to_bytes()) {
        *d = *s as c_char;
    }
    i.module = [0; clap_sys::string_sizes::CLAP_PATH_SIZE];
    i.min_value = *lo;
    i.max_value = *hi;
    i.default_value = *def;
    true
}

unsafe extern "C" fn params_value(p: *const clap_plugin, id: clap_id, out: *mut f64) -> bool {
    // SAFETY: the host's plugin and a writable value.
    let pl = unsafe { this(p) };
    match pl.values.get(id as usize) {
        Some(v) => {
            unsafe { *out = *v };
            true
        }
        None => false,
    }
}

unsafe extern "C" fn params_flush(
    p: *const clap_plugin,
    input: *const clap_input_events,
    _out: *const clap_output_events,
) {
    // SAFETY: the host's plugin and event list.
    unsafe { read_events(this(p), input) };
}
