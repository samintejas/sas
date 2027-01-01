//! CLAP plugins.

use std::cell::Cell;
use std::ffi::{CStr, CString, c_char, c_void};
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use clap_sys::audio_buffer::clap_audio_buffer;
use clap_sys::entry::clap_plugin_entry;
use clap_sys::events::*;
use clap_sys::ext::audio_ports::{
    CLAP_AUDIO_PORT_IS_MAIN, CLAP_EXT_AUDIO_PORTS, clap_audio_port_info, clap_plugin_audio_ports,
};
use clap_sys::ext::gui::*;
use clap_sys::ext::latency::{CLAP_EXT_LATENCY, clap_host_latency, clap_plugin_latency};
use clap_sys::ext::log::{CLAP_EXT_LOG, clap_host_log, clap_log_severity};
use clap_sys::ext::note_ports::*;
use clap_sys::ext::params::*;
use clap_sys::ext::posix_fd_support::*;
use clap_sys::ext::state::{CLAP_EXT_STATE, clap_host_state, clap_plugin_state};
use clap_sys::ext::thread_check::{CLAP_EXT_THREAD_CHECK, clap_host_thread_check};
use clap_sys::ext::timer_support::*;
use clap_sys::factory::plugin_factory::{CLAP_PLUGIN_FACTORY_ID, clap_plugin_factory};
use clap_sys::fixedpoint::{CLAP_BEATTIME_FACTOR, CLAP_SECTIME_FACTOR};
use clap_sys::host::clap_host;
use clap_sys::plugin::{clap_plugin, clap_plugin_descriptor};
use clap_sys::process::clap_process;
use clap_sys::stream::{clap_istream, clap_ostream};
use clap_sys::version::CLAP_VERSION;

use sat_engine::{PlugEvent, Transport};

use super::window::Parent;
use super::{Audio, BUILTIN, Block, Halves, Main, Set, Wish};
use crate::shm::{MAX_EVENTS, MAX_PARAMS};
use crate::{ParamInfo, split_spec};

thread_local! {
    /// This is the audio thread.
    pub(crate) static AUDIO: Cell<bool> = const { Cell::new(false) };
    /// This is the main thread.
    static MAIN: Cell<bool> = const { Cell::new(false) };
}

/// What the plugin's callbacks leave for the main thread.
#[derive(Default)]
struct Asked {
    /// Wants its `on_main_thread` called.
    callback: AtomicBool,
    /// Wants its parameters flushed.
    flush: AtomicBool,
    wishes: Mutex<Vec<Wish>>,
    timers: Mutex<Timers>,
    fds: Mutex<Vec<(i32, u32)>>,
}

/// The last id given out, then each timer: id, period, when it is due.
type Timers = (u32, Vec<(u32, Duration, Instant)>);

impl Asked {
    fn wish(&self, w: Wish) {
        let mut v = self.wishes.lock().unwrap_or_else(PoisonError::into_inner);
        if !v.contains(&w) {
            v.push(w);
        }
    }
}

/// What was asked of the host the plugin holds.
///
/// # Safety
/// `h` is the host given to the plugin, which outlives it.
unsafe fn asked<'a>(h: *const clap_host) -> &'a Asked {
    unsafe { &*((*h).host_data as *const Asked) }
}

unsafe extern "C" fn host_extension(_h: *const clap_host, id: *const c_char) -> *const c_void {
    if id.is_null() {
        return ptr::null();
    }
    let p = |x: *const c_void| x;
    // SAFETY: a nul-terminated id; the extensions are 'static.
    match unsafe { CStr::from_ptr(id) } {
        i if i == CLAP_EXT_THREAD_CHECK => p(&THREADS as *const _ as _),
        i if i == CLAP_EXT_PARAMS => p(&PARAMS as *const _ as _),
        i if i == CLAP_EXT_LATENCY => p(&LATENCY as *const _ as _),
        i if i == CLAP_EXT_STATE => p(&STATE as *const _ as _),
        i if i == CLAP_EXT_GUI => p(&GUI as *const _ as _),
        i if i == CLAP_EXT_TIMER_SUPPORT => p(&TIMERS as *const _ as _),
        i if i == CLAP_EXT_POSIX_FD_SUPPORT && cfg!(unix) => p(&FDS as *const _ as _),
        i if i == CLAP_EXT_NOTE_PORTS => p(&NOTES as *const _ as _),
        i if i == CLAP_EXT_LOG => p(&LOG as *const _ as _),
        _ => ptr::null(),
    }
}

// SAFETY, for every callback below: the plugin passes the host it was given.
unsafe extern "C" fn request_restart(h: *const clap_host) {
    unsafe { asked(h) }.wish(Wish::Restart);
}
unsafe extern "C" fn request_process(_h: *const clap_host) {}
unsafe extern "C" fn request_callback(h: *const clap_host) {
    unsafe { asked(h) }.callback.store(true, Ordering::Release);
}

static THREADS: clap_host_thread_check =
    clap_host_thread_check { is_main_thread: Some(is_main), is_audio_thread: Some(is_audio) };
unsafe extern "C" fn is_main(_h: *const clap_host) -> bool {
    MAIN.get()
}
unsafe extern "C" fn is_audio(_h: *const clap_host) -> bool {
    AUDIO.get()
}

static PARAMS: clap_host_params =
    clap_host_params { rescan: Some(params_rescan), clear: Some(params_clear), request_flush: Some(params_flush) };
unsafe extern "C" fn params_rescan(h: *const clap_host, flags: u32) {
    let a = unsafe { asked(h) };
    if flags & (CLAP_PARAM_RESCAN_INFO | CLAP_PARAM_RESCAN_ALL) != 0 {
        a.wish(Wish::Params);
    }
    if flags & (CLAP_PARAM_RESCAN_VALUES | CLAP_PARAM_RESCAN_ALL) != 0 {
        a.wish(Wish::Values);
    }
}
unsafe extern "C" fn params_clear(_h: *const clap_host, _id: u32, _flags: u32) {}
unsafe extern "C" fn params_flush(h: *const clap_host) {
    unsafe { asked(h) }.flush.store(true, Ordering::Release);
}

static LATENCY: clap_host_latency = clap_host_latency { changed: Some(latency_changed) };
unsafe extern "C" fn latency_changed(h: *const clap_host) {
    unsafe { asked(h) }.wish(Wish::Latency);
}

static STATE: clap_host_state = clap_host_state { mark_dirty: Some(mark_dirty) };
unsafe extern "C" fn mark_dirty(h: *const clap_host) {
    unsafe { asked(h) }.wish(Wish::Dirty);
}

static GUI: clap_host_gui = clap_host_gui {
    resize_hints_changed: Some(gui_hints),
    request_resize: Some(gui_resize),
    request_show: Some(gui_yes),
    request_hide: Some(gui_hide),
    closed: Some(gui_closed),
};
unsafe extern "C" fn gui_hints(_h: *const clap_host) {}
unsafe extern "C" fn gui_resize(h: *const clap_host, w: u32, y: u32) -> bool {
    unsafe { asked(h) }.wish(Wish::Resize(w, y));
    true
}
unsafe extern "C" fn gui_yes(_h: *const clap_host) -> bool {
    true
}
unsafe extern "C" fn gui_hide(h: *const clap_host) -> bool {
    unsafe { asked(h) }.wish(Wish::Close);
    true
}
unsafe extern "C" fn gui_closed(h: *const clap_host, _destroyed: bool) {
    unsafe { asked(h) }.wish(Wish::Close);
}

static TIMERS: clap_host_timer_support =
    clap_host_timer_support { register_timer: Some(timer_add), unregister_timer: Some(timer_remove) };
unsafe extern "C" fn timer_add(h: *const clap_host, ms: u32, id: *mut u32) -> bool {
    let mut t = unsafe { asked(h) }.timers.lock().unwrap_or_else(PoisonError::into_inner);
    t.0 += 1;
    let (n, period) = (t.0, Duration::from_millis(ms.max(5) as u64));
    t.1.push((n, period, Instant::now() + period));
    // SAFETY: the plugin gives room for the id.
    unsafe { *id = n };
    true
}
unsafe extern "C" fn timer_remove(h: *const clap_host, id: u32) -> bool {
    let mut t = unsafe { asked(h) }.timers.lock().unwrap_or_else(PoisonError::into_inner);
    let n = t.1.len();
    t.1.retain(|x| x.0 != id);
    t.1.len() < n
}

static FDS: clap_host_posix_fd_support =
    clap_host_posix_fd_support { register_fd: Some(fd_add), modify_fd: Some(fd_add), unregister_fd: Some(fd_remove) };
unsafe extern "C" fn fd_add(h: *const clap_host, fd: i32, flags: u32) -> bool {
    let mut v = unsafe { asked(h) }.fds.lock().unwrap_or_else(PoisonError::into_inner);
    v.retain(|x| x.0 != fd);
    v.push((fd, flags));
    true
}
unsafe extern "C" fn fd_remove(h: *const clap_host, fd: i32) -> bool {
    unsafe { asked(h) }.fds.lock().unwrap_or_else(PoisonError::into_inner).retain(|x| x.0 != fd);
    true
}

static NOTES: clap_host_note_ports =
    clap_host_note_ports { supported_dialects: Some(note_dialects), rescan: Some(note_rescan) };
unsafe extern "C" fn note_dialects(_h: *const clap_host) -> u32 {
    CLAP_NOTE_DIALECT_CLAP | CLAP_NOTE_DIALECT_MIDI
}
unsafe extern "C" fn note_rescan(_h: *const clap_host, _flags: u32) {}

static LOG: clap_host_log = clap_host_log { log: Some(log) };
unsafe extern "C" fn log(_h: *const clap_host, severity: clap_log_severity, msg: *const c_char) {
    if severity >= clap_sys::ext::log::CLAP_LOG_ERROR {
        eprintln!("plugin: {}", cstr(msg));
    }
}

/// One event for the plugin, whatever its type.
#[derive(Clone, Copy)]
#[repr(C)]
union AnyEvent {
    header: clap_event_header,
    param: clap_event_param_value,
    note: clap_event_note,
    expr: clap_event_note_expression,
    midi: clap_event_midi,
}

fn header<T>(time: u32, type_: u16) -> clap_event_header {
    clap_event_header { size: size_of::<T>() as u32, time, space_id: CLAP_CORE_EVENT_SPACE_ID, type_, flags: 0 }
}

unsafe extern "C" fn events_size(list: *const clap_input_events) -> u32 {
    // SAFETY: ctx is the Vec this host passed in for this call.
    unsafe { (*((*list).ctx as *const Vec<AnyEvent>)).len() as u32 }
}

unsafe extern "C" fn events_get(list: *const clap_input_events, i: u32) -> *const clap_event_header {
    // SAFETY: as in events_size; every event starts with its header.
    let v = unsafe { &*((*list).ctx as *const Vec<AnyEvent>) };
    v.get(i as usize).map_or(ptr::null(), |e| unsafe { &e.header as *const _ })
}

/// Where the plugin's own parameter moves go during a call.
struct Moves<'a> {
    ranges: &'a [Range],
    moved: &'a mut dyn FnMut(Set),
}

unsafe extern "C" fn events_push(list: *const clap_output_events, e: *const clap_event_header) -> bool {
    // SAFETY: ctx is the Moves this host passed in; the plugin gives a
    // valid event, whose type says what it is.
    unsafe {
        let m = &mut *((*list).ctx as *mut Moves<'_>);
        if !e.is_null() && (*e).space_id == CLAP_CORE_EVENT_SPACE_ID && (*e).type_ == CLAP_EVENT_PARAM_VALUE {
            let v = &*(e as *const clap_event_param_value);
            if let Some(r) = m.ranges.iter().find(|r| r.id == v.param_id) {
                (m.moved)((r.id, r.share(v.value)));
            }
        }
    }
    true
}

unsafe extern "C" fn stream_write(stream: *const clap_ostream, buffer: *const c_void, size: u64) -> i64 {
    // SAFETY: ctx is the Vec `save` passed in, and the plugin gives `size`
    // readable bytes.
    unsafe {
        let out = &mut *((*stream).ctx as *mut Vec<u8>);
        out.extend_from_slice(std::slice::from_raw_parts(buffer as *const u8, size as usize));
    }
    size as i64
}

/// A saved state being read back.
struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

unsafe extern "C" fn stream_read(stream: *const clap_istream, buffer: *mut c_void, size: u64) -> i64 {
    // SAFETY: ctx is the Reader `load` passed in, and the plugin gives room
    // for `size` bytes.
    unsafe {
        let r = &mut *((*stream).ctx as *mut Reader);
        let n = (size as usize).min(r.bytes.len() - r.at);
        ptr::copy_nonoverlapping(r.bytes[r.at..].as_ptr(), buffer as *mut u8, n);
        r.at += n;
        n as i64
    }
}

/// A parameter's id and range.
#[derive(Clone, Copy)]
struct Range {
    id: u32,
    min: f64,
    max: f64,
    whole: bool,
    cookie: *mut c_void,
}

// SAFETY: the cookie is only handed back to the plugin.
unsafe impl Send for Range {}

impl Range {
    fn plain(&self, share: f64) -> f64 {
        let v = self.min + share.clamp(0.0, 1.0) * (self.max - self.min);
        if self.whole { v.round() } else { v }
    }

    fn share(&self, plain: f64) -> f64 {
        if self.max > self.min { ((plain - self.min) / (self.max - self.min)).clamp(0.0, 1.0) } else { 0.0 }
    }
}

/// The library a plugin is in, unloaded last.
struct Library {
    entry: *const clap_plugin_entry,
    _lib: Option<libloading::Library>,
}

impl Library {
    /// Loads the CLAP file at `path` (or a built-in one).
    ///
    /// # Safety
    /// Runs the library's code.
    unsafe fn open(path: &str) -> Result<Library, String> {
        let (lib, entry): (Option<libloading::Library>, *const clap_plugin_entry) = if path.starts_with(BUILTIN) {
            (None, &crate::testplug::ENTRY)
        } else {
            // SAFETY: per the caller.
            let lib = unsafe { libloading::Library::new(crate::scan::library(path)) }
                .map_err(|e| format!("cannot load {path}: {e}"))?;
            let sym: *const clap_plugin_entry = unsafe {
                *lib.get::<*const clap_plugin_entry>(b"clap_entry\0")
                    .map_err(|e| format!("{path} is not a CLAP plugin: {e}"))?
            };
            (Some(lib), sym)
        };
        if entry.is_null() {
            return Err("the plugin has no entry".into());
        }
        let cpath = CString::new(path).unwrap_or_default();
        // SAFETY: a CLAP entry, used as the spec says.
        if !unsafe { (*entry).init.is_some_and(|f| f(cpath.as_ptr())) } {
            return Err("the plugin failed to initialise".into());
        }
        Ok(Library { entry, _lib: lib })
    }

    unsafe fn factory(&self) -> Result<*const clap_plugin_factory, String> {
        // SAFETY: an initialised entry.
        let f = unsafe { (*self.entry).get_factory.map_or(ptr::null(), |f| f(CLAP_PLUGIN_FACTORY_ID.as_ptr())) };
        if f.is_null() { Err("the plugin has no plugin factory".into()) } else { Ok(f as *const clap_plugin_factory) }
    }

    /// What each plugin in it is.
    unsafe fn descriptors(&self) -> Result<Vec<&'static clap_plugin_descriptor>, String> {
        // SAFETY: descriptors live as long as the library, which this
        // process never unloads while it uses them.
        unsafe {
            let factory = self.factory()?;
            let n = (*factory).get_plugin_count.map_or(0, |c| c(factory));
            let get = (*factory).get_plugin_descriptor;
            Ok((0..n).filter_map(|i| get.and_then(|d| d(factory, i).as_ref())).collect())
        }
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        // SAFETY: the plugins are gone.
        unsafe {
            if let Some(d) = (*self.entry).deinit {
                d();
            }
        }
    }
}

/// The plugins in the CLAP file at `path`.
///
/// # Safety
/// Runs the library's code.
pub(crate) unsafe fn scan(path: &str) -> Result<Vec<crate::scan::Found>, String> {
    // SAFETY: per the caller; strings are copied before the library goes.
    unsafe {
        let lib = Library::open(path)?;
        let found = lib.descriptors()?.into_iter().map(|d| {
            let mut features = Vec::new();
            let mut f = d.features;
            while !f.is_null() && !(*f).is_null() {
                features.push(cstr(*f));
                f = f.add(1);
            }
            crate::scan::Found {
                id: cstr(d.id),
                name: cstr(d.name),
                vendor: cstr(d.vendor),
                instrument: features.iter().any(|f| f == "instrument"),
                effect: features.iter().any(|f| f == "audio-effect"),
            }
        });
        Ok(found.collect())
    }
}

/// Loads `spec` (see [`split_spec`]) and activates it.
///
/// # Safety
/// Runs the plugin's code; on the main thread.
pub(crate) unsafe fn load(spec: &str, rate: f64, max_block: usize) -> Result<Halves, String> {
    MAIN.set(true);
    let (path, id) = split_spec(spec);
    // SAFETY: a CLAP library, used as the spec says.
    unsafe {
        let lib = Library::open(path)?;
        let all = lib.descriptors()?;
        let desc = match (path.strip_prefix(BUILTIN), id) {
            (Some(name), _) => crate::testplug::named(name).ok_or_else(|| format!("no built-in plugin {name}"))?,
            (None, Some(id)) => {
                all.into_iter().find(|d| cstr(d.id) == id).ok_or_else(|| format!("{path} has no plugin {id}"))?
            }
            (None, None) => all.into_iter().next().ok_or("the plugin file holds no plugins")?,
        };
        let name = cstr(desc.name);
        let asked = Arc::new(Asked::default());
        let host = Box::new(clap_host {
            clap_version: CLAP_VERSION,
            host_data: Arc::as_ptr(&asked) as *mut c_void,
            name: c"Signals".as_ptr(),
            vendor: c"Signals".as_ptr(),
            url: c"https://github.com/samintejas/sas".as_ptr(),
            version: c"0.1.0".as_ptr(),
            get_extension: Some(host_extension),
            request_restart: Some(request_restart),
            request_process: Some(request_process),
            request_callback: Some(request_callback),
        });
        let factory = lib.factory()?;
        let plugin = (*factory).create_plugin.map_or(ptr::null(), |c| c(factory, &*host, desc.id));
        if plugin.is_null() {
            return Err(format!("{name} could not be created"));
        }
        let mut m = ClapMain { name, plugin, asked, rate, max_block, params: Vec::new(), _host: host, lib };
        if !(*plugin).init.is_some_and(|i| i(plugin)) {
            return Err(format!("{} failed to initialise", m.name));
        }
        m.activate()?;
        m.params();
        let audio = m.audio();
        Ok((Box::new(m), Box::new(audio)))
    }
}

/// The main thread's side.
struct ClapMain {
    name: String,
    plugin: *const clap_plugin,
    asked: Arc<Asked>,
    rate: f64,
    max_block: usize,
    params: Vec<Range>,
    _host: Box<clap_host>,
    lib: Library,
}

impl ClapMain {
    /// The plugin's extension `id`.
    ///
    /// # Safety
    /// `T` must be the extension's type.
    unsafe fn ext<T>(&self, id: &CStr) -> Option<&'static T> {
        // SAFETY: per the caller; an extension lives as long as the plugin.
        unsafe { ext(self.plugin, id) }
    }

    unsafe fn activate(&self) -> Result<(), String> {
        // SAFETY: an initialised plugin that is not active.
        let ok =
            unsafe { (*self.plugin).activate.is_some_and(|a| a(self.plugin, self.rate, 1, self.max_block as u32)) };
        if ok { Ok(()) } else { Err(format!("{} failed to activate", self.name)) }
    }

    fn range(&self, id: u32) -> Option<Range> {
        self.params.iter().find(|r| r.id == id).copied()
    }

    unsafe fn audio(&self) -> ClapAudio {
        // SAFETY: the main thread, plugin initialised.
        unsafe {
            let ports = |input: bool| -> Vec<Port> {
                let Some(e) = self.ext::<clap_plugin_audio_ports>(CLAP_EXT_AUDIO_PORTS) else { return Vec::new() };
                let (Some(count), Some(get)) = (e.count, e.get) else { return Vec::new() };
                (0..count(self.plugin, input))
                    .filter_map(|i| {
                        let mut info: clap_audio_port_info = std::mem::zeroed();
                        get(self.plugin, i, input, &mut info).then(|| {
                            Port::new(
                                info.channel_count as usize,
                                info.flags & CLAP_AUDIO_PORT_IS_MAIN != 0,
                                self.max_block,
                            )
                        })
                    })
                    .collect()
            };
            // MIDI only for one that does not know CLAP's own notes
            let midi = self.ext::<clap_plugin_note_ports>(CLAP_EXT_NOTE_PORTS).and_then(|e| {
                let mut info: clap_note_port_info = std::mem::zeroed();
                let ok = e.get.is_some_and(|g| g(self.plugin, 0, true, &mut info));
                ok.then_some(info.supported_dialects & CLAP_NOTE_DIALECT_CLAP == 0)
            });
            ClapAudio {
                plugin: self.plugin,
                asked: self.asked.clone(),
                params: self.params.clone(),
                flush: self.ext::<clap_plugin_params>(CLAP_EXT_PARAMS).and_then(|p| p.flush),
                ins: ports(true),
                outs: ports(false),
                notes: midi.is_some(),
                midi: midi.unwrap_or(false),
                held: Vec::with_capacity(256),
                events: Vec::with_capacity(MAX_PARAMS + MAX_EVENTS * 2),
                steady: 0,
                started: false,
                rate: self.rate,
            }
        }
    }
}

/// `plugin`'s extension `id`.
unsafe fn ext<T>(plugin: *const clap_plugin, id: &CStr) -> Option<&'static T> {
    // SAFETY: per the callers.
    unsafe { ((*plugin).get_extension.map_or(ptr::null(), |g| g(plugin, id.as_ptr())) as *const T).as_ref() }
}

/// The window system editors are built for here.
fn window_api() -> &'static CStr {
    if cfg!(windows) {
        CLAP_WINDOW_API_WIN32
    } else if cfg!(target_os = "macos") {
        CLAP_WINDOW_API_COCOA
    } else {
        CLAP_WINDOW_API_X11
    }
}

// SAFETY, for the calls below: on the main thread with a live plugin, per
// the trait.
impl Main for ClapMain {
    fn name(&self) -> String {
        self.name.clone()
    }

    unsafe fn params(&mut self) -> Vec<ParamInfo> {
        let Some(e) = (unsafe { self.ext::<clap_plugin_params>(CLAP_EXT_PARAMS) }) else { return Vec::new() };
        let (Some(count), Some(get)) = (e.count, e.get_info) else { return Vec::new() };
        self.params.clear();
        let mut out = Vec::new();
        for i in 0..unsafe { count(self.plugin) } {
            let mut info: clap_param_info = unsafe { std::mem::zeroed() };
            if !unsafe { get(self.plugin, i, &mut info) } {
                continue;
            }
            let whole = info.flags & CLAP_PARAM_IS_STEPPED != 0;
            let r = Range { id: info.id, min: info.min_value, max: info.max_value, whole, cookie: info.cookie };
            let hidden = CLAP_PARAM_IS_HIDDEN | CLAP_PARAM_IS_READONLY | CLAP_PARAM_IS_BYPASS;
            out.push(ParamInfo {
                id: info.id,
                name: cstr(info.name.as_ptr()),
                group: cstr(info.module.as_ptr()),
                default: r.share(info.default_value),
                now: 0.0,
                shown: info.flags & hidden == 0,
            });
            self.params.push(r);
        }
        for p in &mut out {
            p.now = unsafe { self.value(p.id) }.unwrap_or(p.default);
        }
        out
    }

    unsafe fn latency(&mut self) -> u32 {
        unsafe { self.ext::<clap_plugin_latency>(CLAP_EXT_LATENCY) }
            .and_then(|e| e.get)
            .map_or(0, |get| unsafe { get(self.plugin) })
    }

    unsafe fn value(&mut self, id: u32) -> Option<f64> {
        let r = self.range(id)?;
        let get = unsafe { self.ext::<clap_plugin_params>(CLAP_EXT_PARAMS) }?.get_value?;
        let mut v = 0.0;
        unsafe { get(self.plugin, id, &mut v) }.then(|| r.share(v))
    }

    unsafe fn text(&mut self, id: u32, v: f64) -> Option<String> {
        let r = self.range(id)?;
        let f = unsafe { self.ext::<clap_plugin_params>(CLAP_EXT_PARAMS) }?.value_to_text?;
        let mut buf = [0 as c_char; 128];
        unsafe { f(self.plugin, id, r.plain(v), buf.as_mut_ptr(), 127) }.then(|| cstr(buf.as_ptr()))
    }

    unsafe fn save(&mut self) -> Result<Vec<u8>, String> {
        let Some(save) = unsafe { self.ext::<clap_plugin_state>(CLAP_EXT_STATE) }.and_then(|e| e.save) else {
            return Err(format!("{} has no state to save", self.name));
        };
        let mut bytes: Vec<u8> = Vec::new();
        let stream = clap_ostream { ctx: &mut bytes as *mut _ as *mut c_void, write: Some(stream_write) };
        if unsafe { save(self.plugin, &stream) } {
            Ok(bytes)
        } else {
            Err(format!("{} could not save its state", self.name))
        }
    }

    unsafe fn load(&mut self, bytes: &[u8]) -> Result<(), String> {
        let Some(load) = unsafe { self.ext::<clap_plugin_state>(CLAP_EXT_STATE) }.and_then(|e| e.load) else {
            return Err(format!("{} cannot load a state", self.name));
        };
        let mut reader = Reader { bytes, at: 0 };
        let stream = clap_istream { ctx: &mut reader as *mut _ as *mut c_void, read: Some(stream_read) };
        if unsafe { load(self.plugin, &stream) } {
            Ok(())
        } else {
            Err(format!("{} rejected the saved state", self.name))
        }
    }

    unsafe fn tick(&mut self) -> Vec<Wish> {
        if self.asked.callback.swap(false, Ordering::AcqRel)
            && let Some(f) = unsafe { (*self.plugin).on_main_thread }
        {
            unsafe { f(self.plugin) };
        }
        let now = Instant::now();
        let mut due = Vec::new();
        for (id, period, at) in &mut self.asked.timers.lock().unwrap_or_else(PoisonError::into_inner).1 {
            if *at <= now {
                due.push(*id);
                *at = now + *period;
            }
        }
        if !due.is_empty()
            && let Some(f) =
                unsafe { self.ext::<clap_plugin_timer_support>(CLAP_EXT_TIMER_SUPPORT) }.and_then(|e| e.on_timer)
        {
            due.into_iter().for_each(|id| unsafe { f(self.plugin, id) });
        }
        std::mem::take(&mut *self.asked.wishes.lock().unwrap_or_else(PoisonError::into_inner))
    }

    unsafe fn restart(&mut self) -> Result<(), String> {
        if let Some(d) = unsafe { (*self.plugin).deactivate } {
            unsafe { d(self.plugin) };
        }
        unsafe { self.activate() }
    }

    fn has_editor(&self) -> bool {
        let api = window_api().as_ptr();
        unsafe { self.ext::<clap_plugin_gui>(CLAP_EXT_GUI) }
            .and_then(|g| g.is_api_supported)
            .is_some_and(|f| unsafe { f(self.plugin, api, false) })
    }

    unsafe fn open(&mut self, parent: &Parent, scale: f64) -> Result<(u32, u32), String> {
        let p = self.plugin;
        let g = unsafe { self.ext::<clap_plugin_gui>(CLAP_EXT_GUI) }.ok_or("it has no window")?;
        let api = window_api().as_ptr();
        if !g.create.is_some_and(|f| unsafe { f(p, api, false) }) {
            return Err(format!("{} could not make its window", self.name));
        }
        if !cfg!(target_os = "macos")
            && let Some(f) = g.set_scale
        {
            unsafe { f(p, scale) };
        }
        let specific = match *parent {
            Parent::X11(x) => clap_window_handle { x11: x as _ },
            Parent::Win32(h) => clap_window_handle { win32: h as *mut c_void },
            Parent::Cocoa(v) => clap_window_handle { cocoa: v },
        };
        let (mut w, mut h) = (0, 0);
        if !g.get_size.is_some_and(|f| unsafe { f(p, &mut w, &mut h) }) || w == 0 || h == 0 {
            (w, h) = (600, 400);
        }
        let win = clap_window { api, specific };
        if !g.set_parent.is_some_and(|f| unsafe { f(p, &win) }) {
            return Err(format!("{} could not put its editor in a window", self.name));
        }
        if let Some(f) = g.show {
            unsafe { f(p) };
        }
        Ok((w, h))
    }

    unsafe fn close(&mut self) {
        if let Some(g) = unsafe { self.ext::<clap_plugin_gui>(CLAP_EXT_GUI) } {
            if let Some(f) = g.hide {
                unsafe { f(self.plugin) };
            }
            if let Some(f) = g.destroy {
                unsafe { f(self.plugin) };
            }
        }
    }

    unsafe fn resizable(&mut self) -> bool {
        unsafe { self.ext::<clap_plugin_gui>(CLAP_EXT_GUI) }
            .and_then(|g| g.can_resize)
            .is_some_and(|f| unsafe { f(self.plugin) })
    }

    unsafe fn resize(&mut self, w: u32, h: u32) -> (u32, u32) {
        let Some(g) = (unsafe { self.ext::<clap_plugin_gui>(CLAP_EXT_GUI) }) else { return (w, h) };
        let p = self.plugin;
        let (mut a, mut b) = (w, h);
        if unsafe { self.resizable() } {
            if let Some(f) = g.adjust_size {
                unsafe { f(p, &mut a, &mut b) };
            }
            if let Some(f) = g.set_size {
                unsafe { f(p, a, b) };
            }
        } else if let Some(f) = g.get_size {
            unsafe { f(p, &mut a, &mut b) };
        }
        if a == 0 || b == 0 { (w, h) } else { (a, b) }
    }

    fn fds(&self) -> Vec<(i32, u32)> {
        self.asked.fds.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    unsafe fn on_fd(&mut self, fd: i32, flags: u32) {
        // it may have let go of the file since
        if self.fds().iter().any(|f| f.0 == fd)
            && let Some(f) =
                unsafe { self.ext::<clap_plugin_posix_fd_support>(CLAP_EXT_POSIX_FD_SUPPORT) }.and_then(|e| e.on_fd)
        {
            unsafe { f(self.plugin, fd, flags) };
        }
    }

    unsafe fn destroy(&mut self) {
        unsafe {
            if let Some(d) = (*self.plugin).deactivate {
                d(self.plugin);
            }
            if let Some(d) = (*self.plugin).destroy {
                d(self.plugin);
            }
        }
        let _ = &self.lib;
    }
}

/// An audio port and its own buffers, for channels the engine has none for.
struct Port {
    main: bool,
    bufs: Vec<Vec<f32>>,
    ptrs: Vec<*mut f32>,
}

impl Port {
    fn new(channels: usize, main: bool, max_block: usize) -> Port {
        let mut bufs: Vec<Vec<f32>> = (0..channels).map(|_| vec![0.0; max_block]).collect();
        let ptrs = bufs.iter_mut().map(|b| b.as_mut_ptr()).collect();
        Port { main, bufs, ptrs }
    }

    fn buffer(&mut self) -> clap_audio_buffer {
        clap_audio_buffer {
            data32: self.ptrs.as_mut_ptr(),
            data64: ptr::null_mut(),
            channel_count: self.ptrs.len() as u32,
            latency: 0,
            constant_mask: 0,
        }
    }
}

/// The audio thread's side.
struct ClapAudio {
    plugin: *const clap_plugin,
    asked: Arc<Asked>,
    params: Vec<Range>,
    #[allow(clippy::type_complexity)]
    flush: Option<unsafe extern "C" fn(*const clap_plugin, *const clap_input_events, *const clap_output_events)>,
    ins: Vec<Port>,
    outs: Vec<Port>,
    /// It has a note input, and takes MIDI alone.
    notes: bool,
    midi: bool,
    /// Notes started and not released: (id, key).
    held: Vec<(i32, u16)>,
    events: Vec<AnyEvent>,
    steady: i64,
    started: bool,
    rate: f64,
}

// SAFETY: the plugin's audio side is handed to one thread and used there.
unsafe impl Send for ClapAudio {}

/// Most ports looked after; the few plugins with more get silence there.
const PORTS: usize = 64;

impl ClapAudio {
    /// The event for a note, or for how it moves.
    fn note(&mut self, e: &PlugEvent) {
        if !self.notes {
            return;
        }
        let note = |type_, at, id, key: u16, velocity: f32| AnyEvent {
            note: clap_event_note {
                header: header::<clap_event_note>(at, type_),
                note_id: id,
                port_index: 0,
                channel: 0,
                key: key as i16,
                velocity: velocity as f64,
            },
        };
        let midi = |at, a: u8, b: u8, c: u8| AnyEvent {
            midi: clap_event_midi {
                header: header::<clap_event_midi>(at, CLAP_EVENT_MIDI),
                port_index: 0,
                data: [a, b, c],
            },
        };
        let seven = |x: f32| (x.clamp(0.0, 1.0) * 127.0).round() as u8;
        let ev = match e.kind {
            PlugEvent::ON => {
                if self.held.len() < self.held.capacity() {
                    self.held.push((e.id, e.key));
                }
                if self.midi {
                    midi(e.at, 0x90, e.key as u8, seven(e.value).max(1))
                } else {
                    note(CLAP_EVENT_NOTE_ON, e.at, e.id, e.key, e.value)
                }
            }
            PlugEvent::OFF => {
                self.held.retain(|h| h.0 != e.id);
                if self.midi {
                    midi(e.at, 0x80, e.key as u8, 64)
                } else {
                    note(CLAP_EVENT_NOTE_OFF, e.at, e.id, e.key, 0.5)
                }
            }
            PlugEvent::ALL_OFF => {
                while let Some((id, key)) = self.held.pop() {
                    self.events.push(if self.midi {
                        midi(e.at, 0x80, key as u8, 64)
                    } else {
                        note(CLAP_EVENT_NOTE_OFF, e.at, id, key, 0.5)
                    });
                }
                return;
            }
            // one channel: a bend moves every note, two semitones at most
            PlugEvent::BEND if self.midi => {
                let v = ((e.value / 2.0).clamp(-1.0, 1.0) * 8191.0 + 8192.0) as u16;
                midi(e.at, 0xe0, (v & 0x7f) as u8, (v >> 7) as u8)
            }
            PlugEvent::PRESSURE if self.midi => midi(e.at, 0xa0, e.key as u8, seven(e.value)),
            PlugEvent::SLIDE if self.midi => midi(e.at, 0xb0, 74, seven(e.value)),
            _ if self.midi => return,
            kind => {
                let (expression_id, value) = match kind {
                    PlugEvent::BEND => (CLAP_NOTE_EXPRESSION_TUNING, e.value as f64),
                    PlugEvent::PRESSURE => (CLAP_NOTE_EXPRESSION_PRESSURE, e.value as f64),
                    PlugEvent::SLIDE => (CLAP_NOTE_EXPRESSION_BRIGHTNESS, e.value as f64),
                    PlugEvent::GAIN => (CLAP_NOTE_EXPRESSION_VOLUME, (e.value as f64).clamp(0.0, 4.0)),
                    PlugEvent::PAN => (CLAP_NOTE_EXPRESSION_PAN, (e.value as f64 + 1.0) / 2.0),
                    _ => return,
                };
                AnyEvent {
                    expr: clap_event_note_expression {
                        header: header::<clap_event_note_expression>(e.at, CLAP_EVENT_NOTE_EXPRESSION),
                        expression_id,
                        note_id: e.id,
                        port_index: 0,
                        channel: 0,
                        key: e.key as i16,
                        value,
                    },
                }
            }
        };
        self.events.push(ev);
    }

    fn set(&mut self, (id, v): Set) {
        let Some(r) = self.params.iter().find(|r| r.id == id) else { return };
        self.events.push(AnyEvent {
            param: clap_event_param_value {
                header: header::<clap_event_param_value>(0, CLAP_EVENT_PARAM_VALUE),
                param_id: id,
                cookie: r.cookie,
                note_id: -1,
                port_index: -1,
                channel: -1,
                key: -1,
                value: r.plain(v),
            },
        });
    }
}

fn transport(t: &Transport) -> clap_event_transport {
    let beats = |b: f64| (b * CLAP_BEATTIME_FACTOR as f64) as i64;
    let playing = if t.playing != 0 { CLAP_TRANSPORT_IS_PLAYING } else { 0 };
    let recording = if t.recording != 0 { CLAP_TRANSPORT_IS_RECORDING } else { 0 };
    clap_event_transport {
        header: header::<clap_event_transport>(0, CLAP_EVENT_TRANSPORT),
        flags: CLAP_TRANSPORT_HAS_TEMPO
            | CLAP_TRANSPORT_HAS_BEATS_TIMELINE
            | CLAP_TRANSPORT_HAS_SECONDS_TIMELINE
            | CLAP_TRANSPORT_HAS_TIME_SIGNATURE
            | playing
            | recording,
        song_pos_beats: beats(t.beat),
        song_pos_seconds: (t.beat * 60.0 / t.bpm.max(1.0) * CLAP_SECTIME_FACTOR as f64) as i64,
        tempo: t.bpm,
        tempo_inc: 0.0,
        loop_start_beats: 0,
        loop_end_beats: 0,
        loop_start_seconds: 0,
        loop_end_seconds: 0,
        bar_start: beats(t.bar_beat),
        bar_number: t.bar,
        tsig_num: t.sig.0,
        tsig_denom: t.sig.1,
    }
}

// SAFETY, for the calls below: on the audio thread with an active plugin,
// per the trait.
impl Audio for ClapAudio {
    unsafe fn start(&mut self) {
        self.started = unsafe { (*self.plugin).start_processing.is_none_or(|s| s(self.plugin)) };
        self.held.clear();
    }

    unsafe fn stop(&mut self) {
        if std::mem::take(&mut self.started)
            && let Some(s) = unsafe { (*self.plugin).stop_processing }
        {
            unsafe { s(self.plugin) };
        }
    }

    unsafe fn process(&mut self, b: &Block<'_>, moved: &mut dyn FnMut(Set)) {
        let n = b.frames;
        self.events.clear();
        b.sets.iter().for_each(|s| self.set(*s));
        b.events.iter().for_each(|e| self.note(e));
        // the main ports use the engine's buffers where the channels match
        let main = |p: &[Port]| p.iter().position(|p| p.main).or(if p.is_empty() { None } else { Some(0) });
        let (into, from) = (main(&self.ins), main(&self.outs));
        if let Some(p) = into.map(|i| &mut self.ins[i]) {
            match p.ptrs.len() {
                0 => {}
                1 => {
                    for (k, v) in p.bufs[0][..n].iter_mut().enumerate() {
                        // SAFETY: `n` samples each, per the caller.
                        *v = unsafe { (*b.input[0].add(k) + *b.input[1].add(k)) * 0.5 };
                    }
                    p.ptrs[0] = p.bufs[0].as_mut_ptr();
                }
                _ => {
                    p.ptrs[0] = b.input[0] as *mut f32;
                    p.ptrs[1] = b.input[1] as *mut f32;
                }
            }
        }
        for out in b.output {
            // SAFETY: as above. A plugin that writes nothing is silent.
            unsafe { ptr::write_bytes(out, 0, n) };
        }
        if self.ins.is_empty() {
            self.outs.iter_mut().flat_map(|p| &mut p.bufs).for_each(|b| b[..n].fill(0.0));
        }
        if let Some(p) = from.map(|i| &mut self.outs[i]) {
            for (c, q) in p.ptrs.iter_mut().take(2).enumerate() {
                *q = b.output[c];
            }
        }
        let empty = || clap_audio_buffer {
            data32: ptr::null_mut(),
            data64: ptr::null_mut(),
            channel_count: 0,
            latency: 0,
            constant_mask: 0,
        };
        let (mut ins, mut outs) = ([const { None }; PORTS], [const { None }; PORTS]);
        let (ins, mut outs): ([clap_audio_buffer; PORTS], [clap_audio_buffer; PORTS]) = {
            for (d, p) in ins.iter_mut().zip(&mut self.ins) {
                *d = Some(p.buffer());
            }
            for (d, p) in outs.iter_mut().zip(&mut self.outs) {
                *d = Some(p.buffer());
            }
            (ins.map(|x| x.unwrap_or_else(empty)), outs.map(|x| x.unwrap_or_else(empty)))
        };
        let mut moves = Moves { ranges: &self.params, moved };
        let in_events = clap_input_events {
            ctx: &self.events as *const _ as *mut c_void,
            size: Some(events_size),
            get: Some(events_get),
        };
        let out_events = clap_output_events { ctx: &mut moves as *mut _ as *mut c_void, try_push: Some(events_push) };
        let song = transport(b.song);
        let process = clap_process {
            steady_time: self.steady,
            frames_count: n as u32,
            transport: &song,
            audio_inputs: ins.as_ptr(),
            audio_outputs: outs.as_mut_ptr(),
            audio_inputs_count: self.ins.len().min(PORTS) as u32,
            audio_outputs_count: self.outs.len().min(PORTS) as u32,
            in_events: &in_events,
            out_events: &out_events,
        };
        if self.started
            && let Some(f) = unsafe { (*self.plugin).process }
        {
            unsafe { f(self.plugin, &process) };
        }
        self.steady += n as i64;
        let _ = self.rate;
        // one channel plays on both sides; an instrument's other outputs
        // are heard with its main one
        if let Some(i) = from {
            if self.outs[i].ptrs.len() == 1 {
                unsafe { ptr::copy_nonoverlapping(b.output[0], b.output[1], n) };
            }
            if self.ins.is_empty() {
                for (j, p) in self.outs.iter().enumerate().filter(|(j, _)| *j != i) {
                    debug_assert!(j != i);
                    let Some(last) = p.bufs.len().checked_sub(1) else { continue };
                    for (c, out) in b.output.iter().enumerate() {
                        let src = &p.bufs[c.min(last)];
                        for (k, x) in src[..n].iter().enumerate() {
                            unsafe { *out.add(k) += x };
                        }
                    }
                }
            }
        }
    }

    unsafe fn idle(&mut self, moved: &mut dyn FnMut(Set)) {
        if !self.asked.flush.swap(false, Ordering::AcqRel) {
            return;
        }
        let Some(flush) = self.flush else { return };
        self.events.clear();
        let mut moves = Moves { ranges: &self.params, moved };
        let in_events = clap_input_events {
            ctx: &self.events as *const _ as *mut c_void,
            size: Some(events_size),
            get: Some(events_get),
        };
        let out_events = clap_output_events { ctx: &mut moves as *mut _ as *mut c_void, try_push: Some(events_push) };
        unsafe { flush(self.plugin, &in_events, &out_events) };
    }
}

fn cstr(p: *const c_char) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: CLAP strings are nul-terminated.
    unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
}
