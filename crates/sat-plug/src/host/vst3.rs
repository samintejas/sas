//! Running a VST3 plugin. It comes in two halves, a component that makes
//! sound and a controller with the parameters and the window, and it is the
//! host that keeps the two in step.

// the interface's names, and its constants, which are signed on Windows
#![allow(non_snake_case, non_upper_case_globals, clippy::unnecessary_cast)]

use std::ffi::{c_char, c_void};
use std::ptr;
use std::sync::PoisonError;

use sat_engine::{PlugEvent, Transport};
use vst3::Steinberg::Vst::*;
use vst3::Steinberg::*;
use vst3::{ComPtr, ComWrapper, Interface};

use super::com::{Changes, Events, HostSide, Stream, lend, narrow, stream};
use super::window::Parent;
use super::{Audio, Block, Halves, Main, Set, Wish};
use crate::shm::{MAX_EVENTS, MAX_PARAMS};
use crate::{ParamInfo, split_spec};

/// What a saved state starts with: then the length of the component's
/// part, that part, and the controller's.
const MAGIC: &[u8; 8] = b"sat-vst3";
/// The class category of a plugin's component.
const COMPONENT: &str = "Audio Module Class";
/// Most parameters a plugin may change in a block, on its own or from its
/// window.
const CHANGES: usize = 256;

fn text(s: &[c_char]) -> String {
    let bytes: Vec<u8> = s.iter().take_while(|c| **c != 0).map(|c| *c as u8).collect();
    String::from_utf8_lossy(&bytes).trim().to_string()
}

fn hex(id: &TUID) -> String {
    id.iter().map(|b| format!("{:02x}", *b as u8)).collect()
}

/// The library a plugin is in. The factory goes first, the library last.
struct Library {
    factory: Option<ComPtr<IPluginFactory>>,
    lib: libloading::Library,
}

/// What the library is told as it is loaded.
#[cfg(target_os = "macos")]
mod bundle {
    use std::ffi::c_void;

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFURLCreateFromFileSystemRepresentation(a: *const c_void, s: *const u8, n: isize, dir: u8) -> *const c_void;
        fn CFBundleCreate(a: *const c_void, url: *const c_void) -> *const c_void;
    }

    /// The bundle at `path`, kept for good.
    pub fn at(path: &str) -> *const c_void {
        // SAFETY: a path of that length; both results may be null.
        unsafe {
            let url = CFURLCreateFromFileSystemRepresentation(std::ptr::null(), path.as_ptr(), path.len() as isize, 1);
            if url.is_null() { url } else { CFBundleCreate(std::ptr::null(), url) }
        }
    }
}

impl Library {
    /// Loads the VST3 plugin at `path`.
    ///
    /// # Safety
    /// Runs the library's code.
    unsafe fn open(path: &str) -> Result<Library, String> {
        let file = crate::scan::library(path);
        // SAFETY: per the caller; the entry points are as VST3 defines them.
        unsafe {
            let lib = libloading::Library::new(&file).map_err(|e| format!("cannot load {path}: {e}"))?;
            #[cfg(target_os = "linux")]
            let ready = {
                use libloading::os::unix;
                let handle = unix::Library::open(Some(&file), unix::RTLD_LAZY).map_err(|e| e.to_string())?.into_raw();
                let entry = lib.get::<unsafe extern "C" fn(*mut c_void) -> bool>(b"ModuleEntry\0");
                entry.is_ok_and(|f| f(handle))
            };
            #[cfg(target_os = "macos")]
            let ready = {
                let entry = lib.get::<unsafe extern "C" fn(*const c_void) -> bool>(b"bundleEntry\0");
                entry.is_ok_and(|f| f(bundle::at(path)))
            };
            #[cfg(windows)]
            let ready = lib.get::<unsafe extern "system" fn() -> bool>(b"InitDll\0").map_or(true, |f| f());
            if !ready {
                return Err(format!("{path} is not a VST3 plugin, or failed to start"));
            }
            let get = lib
                .get::<unsafe extern "system" fn() -> *mut IPluginFactory>(b"GetPluginFactory\0")
                .map_err(|e| format!("{path} is not a VST3 plugin: {e}"))?;
            let factory = ComPtr::from_raw(get()).ok_or("the plugin has no plugin factory")?;
            Ok(Library { factory: Some(factory), lib })
        }
    }

    fn factory(&self) -> &ComPtr<IPluginFactory> {
        self.factory.as_ref().expect("there until it is dropped")
    }

    /// What each plugin in it is.
    unsafe fn classes(&self) -> Vec<(TUID, crate::scan::Found)> {
        let f = self.factory();
        let f2 = f.cast::<IPluginFactory2>();
        let mut out = Vec::new();
        // SAFETY: structs the plugin fills in.
        unsafe {
            let mut about: PFactoryInfo = std::mem::zeroed();
            f.getFactoryInfo(&mut about);
            for i in 0..f.countClasses() {
                let mut a: PClassInfo = std::mem::zeroed();
                if f.getClassInfo(i, &mut a) != kResultOk || text(&a.category) != COMPONENT {
                    continue;
                }
                let mut b: PClassInfo2 = std::mem::zeroed();
                let more = f2.as_ref().is_some_and(|f| f.getClassInfo2(i, &mut b) == kResultOk);
                let kinds = if more { text(&b.subCategories) } else { String::new() };
                let vendor = Some(text(&b.vendor)).filter(|v| !v.is_empty()).unwrap_or_else(|| text(&about.vendor));
                let is = |k: &str| kinds.split('|').any(|x| x.eq_ignore_ascii_case(k));
                let instrument = is("Instrument");
                let found = crate::scan::Found {
                    id: hex(&a.cid),
                    name: text(&a.name),
                    vendor,
                    instrument,
                    // one that does not say is most likely that
                    effect: is("Fx") || !instrument,
                };
                out.push((a.cid, found));
            }
        }
        out
    }

    unsafe fn create<I: Interface>(&self, cid: &TUID) -> Option<ComPtr<I>> {
        let mut p: *mut c_void = ptr::null_mut();
        // SAFETY: ids of sixteen bytes; an object of the interface asked for.
        unsafe {
            let ok = self.factory().createInstance(cid.as_ptr(), I::IID.as_ptr() as FIDString, &mut p);
            if ok == kResultOk { ComPtr::from_raw(p as *mut I) } else { None }
        }
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        self.factory = None;
        let exit: &[u8] = if cfg!(windows) {
            b"ExitDll\0"
        } else if cfg!(target_os = "macos") {
            b"bundleExit\0"
        } else {
            b"ModuleExit\0"
        };
        // SAFETY: as VST3 defines it; the plugin's objects are gone.
        unsafe {
            if let Ok(f) = self.lib.get::<unsafe extern "system" fn() -> bool>(exit) {
                f();
            }
        }
    }
}

/// The plugins in the VST3 file at `path`.
///
/// # Safety
/// Runs the library's code.
pub(crate) unsafe fn scan(path: &str) -> Result<Vec<crate::scan::Found>, String> {
    // SAFETY: per the caller.
    unsafe { Ok(Library::open(path)?.classes().into_iter().map(|c| c.1).collect()) }
}

/// Loads `spec` (see [`split_spec`]) and activates it.
///
/// # Safety
/// Runs the plugin's code; on the main thread.
pub(crate) unsafe fn load(spec: &str, rate: f64, max_block: usize) -> Result<Halves, String> {
    let (path, id) = split_spec(spec);
    // SAFETY: a VST3 library, used as its interfaces ask.
    unsafe {
        let lib = Library::open(path)?;
        let mut all = lib.classes().into_iter();
        let (cid, found) = match id {
            Some(id) => all.find(|c| c.1.id == id).ok_or_else(|| format!("{path} has no plugin {id}"))?,
            None => all.next().ok_or("the plugin file holds no plugins")?,
        };
        let name = found.name;
        let host = ComWrapper::new(HostSide::new());
        let context = host.to_com_ptr::<IHostApplication>().ok_or("no host")?.upcast::<FUnknown>();
        if let Some(f) = lib.factory().cast::<IPluginFactory3>() {
            f.setHostContext(context.as_ptr());
        }
        let component = lib.create::<IComponent>(&cid).ok_or_else(|| format!("{name} could not be created"))?;
        if component.initialize(context.as_ptr()) != kResultOk {
            return Err(format!("{name} failed to initialise"));
        }
        let processor = component.cast::<IAudioProcessor>().ok_or_else(|| format!("{name} does not process audio"))?;
        // the controller is the same object, or a class of its own
        let mut apart = false;
        let mut controller = component.cast::<IEditController>();
        if controller.is_none() {
            let mut id: TUID = [0; 16];
            if component.getControllerClassId(&mut id) == kResultOk {
                controller = lib.create::<IEditController>(&id);
                apart = controller.is_some();
            }
        }
        if let Some(c) = &controller {
            if apart {
                c.initialize(context.as_ptr());
            }
            c.setComponentHandler(lend(&host));
        }
        let mut joined = None;
        if apart && let Some(c) = &controller {
            if let (Some(a), Some(b)) = (component.cast::<IConnectionPoint>(), c.cast::<IConnectionPoint>()) {
                a.connect(b.as_ptr());
                b.connect(a.as_ptr());
                joined = Some((a, b));
            }
            let s = Stream::new(&[]);
            if component.getState(stream(&s)) == kResultOk {
                s.rewind();
                c.setComponentState(stream(&s));
            }
        }
        let (tell, heard) = rtrb::RingBuffer::new(4096);
        let m = Vst3Main {
            name,
            component,
            processor,
            controller,
            apart,
            joined,
            host,
            view: None,
            heard,
            units: Vec::new(),
            rate,
            max_block,
            context,
            _lib: lib,
        };
        let (ins, outs) = m.buses();
        m.activate()?;
        let audio = m.audio(ins, outs, tell);
        // what it asked for while it was set up is done
        m.host.wishes.lock().unwrap_or_else(PoisonError::into_inner).clear();
        Ok((Box::new(m), Box::new(audio)))
    }
}

/// The main thread's side.
struct Vst3Main {
    name: String,
    // (let go of in this order)
    processor: ComPtr<IAudioProcessor>,
    component: ComPtr<IComponent>,
    controller: Option<ComPtr<IEditController>>,
    /// The controller is an object of its own.
    apart: bool,
    joined: Option<(ComPtr<IConnectionPoint>, ComPtr<IConnectionPoint>)>,
    host: ComWrapper<HostSide>,
    view: Option<ComPtr<IPlugView>>,
    /// Parameters the audio side set: the controller has to be told.
    heard: rtrb::Consumer<Set>,
    /// What each parameter is measured in.
    units: Vec<(u32, String)>,
    rate: f64,
    max_block: usize,
    context: ComPtr<FUnknown>,
    _lib: Library,
}

const AUDIO: MediaType = MediaTypes_::kAudio as MediaType;
const EVENT: MediaType = MediaTypes_::kEvent as MediaType;
const INPUT: BusDirection = BusDirections_::kInput as BusDirection;
const OUTPUT: BusDirection = BusDirections_::kOutput as BusDirection;

impl Vst3Main {
    fn main_bus(&self, dir: BusDirection) -> Option<usize> {
        // SAFETY: a struct the plugin fills in.
        let is_main = |i: &i32| unsafe {
            let mut b: BusInfo = std::mem::zeroed();
            self.component.getBusInfo(AUDIO, dir, *i, &mut b) == kResultOk && b.busType == BusTypes_::kMain as BusType
        };
        let n = unsafe { self.component.getBusCount(AUDIO, dir) };
        (0..n).find(is_main).or((n > 0).then_some(0)).map(|i| i as usize)
    }

    /// Asks for stereo in and out, switches the buses that are used on, and
    /// returns what there is.
    unsafe fn buses(&self) -> (Vec<Bus>, Vec<Bus>) {
        let (c, p) = (&self.component, &self.processor);
        let (into, from) = (self.main_bus(INPUT), self.main_bus(OUTPUT));
        // SAFETY: an initialised component that is not active yet.
        unsafe {
            let speakers = |dir, main: Option<usize>| -> Vec<SpeakerArrangement> {
                let arrangement = |i: i32| {
                    let mut a = 0;
                    p.getBusArrangement(dir, i, &mut a);
                    if Some(i as usize) == main { SpeakerArr::kStereo } else { a }
                };
                (0..c.getBusCount(AUDIO, dir)).map(arrangement).collect()
            };
            let (mut a, mut b) = (speakers(INPUT, into), speakers(OUTPUT, from));
            p.setBusArrangements(a.as_mut_ptr(), a.len() as i32, b.as_mut_ptr(), b.len() as i32);
            let buses = |dir, main: Option<usize>, all: bool| -> Vec<Bus> {
                let bus = |i: i32| {
                    let mut info: BusInfo = std::mem::zeroed();
                    c.getBusInfo(AUDIO, dir, i, &mut info);
                    // what it settled on, which the info may not follow
                    let mut a: SpeakerArrangement = 0;
                    let said = p.getBusArrangement(dir, i, &mut a) == kResultOk && a != 0;
                    let channels = if said { a.count_ones() as i32 } else { info.channelCount };
                    let main = Some(i as usize) == main;
                    c.activateBus(AUDIO, dir, i, (main || all) as TBool);
                    Bus::new(channels.clamp(0, 64) as usize, main, self.max_block)
                };
                (0..c.getBusCount(AUDIO, dir)).map(bus).collect()
            };
            let ins = buses(INPUT, into, false);
            // an instrument's other outputs are heard with its main one
            let outs = buses(OUTPUT, from, ins.is_empty());
            if c.getBusCount(EVENT, INPUT) > 0 {
                c.activateBus(EVENT, INPUT, 0, 1);
            }
            (ins, outs)
        }
    }

    unsafe fn activate(&self) -> Result<(), String> {
        let mut setup = ProcessSetup {
            processMode: ProcessModes_::kRealtime as i32,
            symbolicSampleSize: SymbolicSampleSizes_::kSample32 as i32,
            maxSamplesPerBlock: self.max_block as i32,
            sampleRate: self.rate,
        };
        // SAFETY: an initialised component that is not active. (Some answer
        // "not implemented" and work.)
        unsafe {
            self.processor.setupProcessing(&mut setup);
            match self.component.setActive(1) {
                kResultOk | kNotImplemented => Ok(()),
                _ => Err(format!("{} failed to activate", self.name)),
            }
        }
    }

    unsafe fn audio(&self, ins: Vec<Bus>, outs: Vec<Bus>, tell: rtrb::Producer<Set>) -> Vst3Audio {
        // SAFETY: the main thread, plugin initialised.
        let (notes, mut speaks) = unsafe {
            let notes = self.component.getBusCount(EVENT, INPUT) > 0;
            (notes, Speaks::default())
        };
        if let Some(c) = &self.controller {
            // SAFETY: as above; structs the plugin fills in.
            unsafe {
                if let Some(x) = c.cast::<INoteExpressionController>() {
                    for i in 0..x.getNoteExpressionCount(0, 0) {
                        let mut info: NoteExpressionTypeInfo = std::mem::zeroed();
                        if x.getNoteExpressionInfo(0, 0, i, &mut info) == kResultOk {
                            speaks.types |= 1u32.checked_shl(info.typeId).unwrap_or(0);
                        }
                    }
                }
                if let Some(m) = c.cast::<IMidiMapping>() {
                    let ask = |cc: u32| {
                        let mut id = 0;
                        (m.getMidiControllerAssignment(0, 0, cc as i16, &mut id) == kResultOk).then_some(id)
                    };
                    speaks.bend = ask(ControllerNumbers_::kPitchBend as u32);
                    speaks.slide = ask(74);
                }
            }
        }
        Vst3Audio {
            processor: self.processor.clone(),
            host: self.host.clone(),
            ins: Buses::new(ins),
            outs: Buses::new(outs),
            notes,
            speaks,
            held: Vec::with_capacity(256),
            edits: Vec::with_capacity(CHANGES),
            input: Changes::new(MAX_PARAMS + CHANGES),
            output: Changes::new(CHANGES),
            events: Events::new(MAX_EVENTS * 2),
            said: Events::new(MAX_EVENTS),
            tell,
            steady: 0,
            rate: self.rate,
        }
    }

    /// Tells the controller what the audio side did.
    unsafe fn catch_up(&mut self) {
        while let Ok((id, v)) = self.heard.pop() {
            if let Some(c) = &self.controller {
                // SAFETY: on the main thread.
                unsafe { c.setParamNormalized(id, v) };
            }
        }
    }
}

/// The kind of window editors are built for here.
fn window_type() -> FIDString {
    if cfg!(windows) {
        kPlatformTypeHWND
    } else if cfg!(target_os = "macos") {
        kPlatformTypeNSView
    } else {
        kPlatformTypeX11EmbedWindowID
    }
}

fn rect(w: u32, h: u32) -> ViewRect {
    ViewRect { left: 0, top: 0, right: w as i32, bottom: h as i32 }
}

fn size(r: &ViewRect) -> Option<(u32, u32)> {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    (w > 0 && h > 0).then_some((w as u32, h as u32))
}

// SAFETY, for the calls below: on the main thread with a live plugin, per
// the trait.
impl Main for Vst3Main {
    fn name(&self) -> String {
        self.name.clone()
    }

    unsafe fn params(&mut self) -> Vec<ParamInfo> {
        unsafe { self.catch_up() };
        let Some(c) = &self.controller else { return Vec::new() };
        let mut groups = Vec::new();
        if let Some(u) = c.cast::<IUnitInfo>() {
            for i in 0..unsafe { u.getUnitCount() } {
                let mut info: UnitInfo = unsafe { std::mem::zeroed() };
                // unit 0 is the whole plugin
                if unsafe { u.getUnitInfo(i, &mut info) } == kResultOk && info.id != 0 {
                    groups.push((info.id, narrow(&info.name)));
                }
            }
        }
        let mut out = Vec::new();
        self.units.clear();
        for i in 0..unsafe { c.getParameterCount() } {
            let mut p: ParameterInfo = unsafe { std::mem::zeroed() };
            if unsafe { c.getParameterInfo(i, &mut p) } != kResultOk {
                continue;
            }
            use ParameterInfo_::ParameterFlags_ as f;
            let name = narrow(&p.title);
            // thousands of stand-ins for MIDI controllers in some
            if ["MIDI CC ", "MIDI Ch. "].iter().any(|x| name.starts_with(x)) {
                continue;
            }
            let hidden = f::kIsHidden | f::kIsReadOnly | f::kIsBypass | f::kIsProgramChange;
            out.push(ParamInfo {
                id: p.id,
                name,
                group: groups.iter().find(|g| g.0 == p.unitId).map(|g| g.1.clone()).unwrap_or_default(),
                default: p.defaultNormalizedValue.clamp(0.0, 1.0),
                now: unsafe { c.getParamNormalized(p.id) }.clamp(0.0, 1.0),
                shown: p.flags & f::kCanAutomate != 0 && p.flags & hidden == 0,
            });
            let unit = narrow(&p.units);
            if !unit.is_empty() {
                self.units.push((p.id, unit));
            }
        }
        out
    }

    unsafe fn latency(&mut self) -> u32 {
        unsafe { self.processor.getLatencySamples() }
    }

    unsafe fn value(&mut self, id: u32) -> Option<f64> {
        unsafe { self.catch_up() };
        self.controller.as_ref().map(|c| unsafe { c.getParamNormalized(id) })
    }

    unsafe fn text(&mut self, id: u32, v: f64) -> Option<String> {
        let mut s: String128 = [0; 128];
        if unsafe { self.controller.as_ref()?.getParamStringByValue(id, v, &mut s) } != kResultOk {
            return None;
        }
        let t = narrow(&s);
        // some write the unit themselves
        match self.units.iter().find(|u| u.0 == id) {
            Some((_, u)) if !t.ends_with(u.as_str()) => Some(format!("{t} {u}")),
            _ => Some(t),
        }
    }

    unsafe fn save(&mut self) -> Result<Vec<u8>, String> {
        unsafe { self.catch_up() };
        let (a, b) = (Stream::new(&[]), Stream::new(&[]));
        if unsafe { self.component.getState(stream(&a)) } != kResultOk {
            return Err(format!("{} could not save its state", self.name));
        }
        // (not every controller has a state of its own)
        let own = self.controller.as_ref().is_some_and(|c| unsafe { c.getState(stream(&b)) } == kResultOk);
        let first = a.bytes();
        let mut out = MAGIC.to_vec();
        out.extend((first.len() as u32).to_le_bytes());
        out.extend(first);
        if own {
            out.extend(b.bytes());
        }
        Ok(out)
    }

    unsafe fn load(&mut self, bytes: &[u8]) -> Result<(), String> {
        let bad = || format!("{} rejected the saved state", self.name);
        let rest = bytes.strip_prefix(MAGIC).ok_or_else(bad)?;
        let (len, rest) = rest.split_first_chunk::<4>().ok_or_else(bad)?;
        let (first, own) = rest.split_at_checked(u32::from_le_bytes(*len) as usize).ok_or_else(bad)?;
        let s = Stream::new(first);
        if unsafe { self.component.setState(stream(&s)) } != kResultOk {
            return Err(bad());
        }
        unsafe { self.catch_up() };
        if let Some(c) = &self.controller {
            s.rewind();
            unsafe { c.setComponentState(stream(&s)) };
            if !own.is_empty() {
                unsafe { c.setState(stream(&Stream::new(own))) };
            }
        }
        Ok(())
    }

    unsafe fn tick(&mut self) -> Vec<Wish> {
        unsafe {
            self.catch_up();
            self.host.run_timers();
        }
        std::mem::take(&mut *self.host.wishes.lock().unwrap_or_else(PoisonError::into_inner))
    }

    unsafe fn restart(&mut self) -> Result<(), String> {
        unsafe {
            self.component.setActive(0);
            let done = self.activate();
            // being switched on, some ask for this again
            self.host.wishes.lock().unwrap_or_else(PoisonError::into_inner).retain(|w| *w != Wish::Restart);
            done
        }
    }

    fn has_editor(&self) -> bool {
        // known for certain only once it is asked for one, which is slow
        self.controller.is_some()
    }

    unsafe fn open(&mut self, parent: &Parent, scale: f64) -> Result<(u32, u32), String> {
        let none = || format!("{} has no window of its own: its knobs are on the card", self.name);
        let c = self.controller.as_ref().ok_or_else(none)?;
        // SAFETY: a view of the caller's, let go of in `close`.
        let v = unsafe { ComPtr::from_raw(c.createView(ViewType::kEditor)) }.ok_or_else(none)?;
        if unsafe { v.isPlatformTypeSupported(window_type()) } != kResultOk {
            return Err(none());
        }
        unsafe { v.setFrame(lend(&self.host)) };
        if !cfg!(target_os = "macos")
            && let Some(s) = v.cast::<IPlugViewContentScaleSupport>()
        {
            unsafe { s.setContentScaleFactor(scale as f32) };
        }
        let at = match *parent {
            Parent::X11(x) => x as usize as *mut c_void,
            Parent::Win32(h) => h as *mut c_void,
            Parent::Cocoa(v) => v,
        };
        let mut r = rect(0, 0);
        unsafe { v.getSize(&mut r) };
        let before = size(&r);
        let ok = unsafe { v.attached(at, window_type()) } == kResultOk;
        // some know their size only now
        let after = if unsafe { v.getSize(&mut r) } == kResultOk { size(&r) } else { None };
        self.view = Some(v);
        if !ok {
            return Err(format!("{} could not put its editor in a window", self.name));
        }
        Ok(after.or(before).unwrap_or((600, 400)))
    }

    unsafe fn close(&mut self) {
        if let Some(v) = self.view.take() {
            unsafe {
                v.removed();
                v.setFrame(ptr::null_mut());
            }
        }
    }

    unsafe fn resizable(&mut self) -> bool {
        self.view.as_ref().is_some_and(|v| unsafe { v.canResize() } == kResultOk)
    }

    unsafe fn resize(&mut self, w: u32, h: u32) -> (u32, u32) {
        let Some(v) = &self.view else { return (w, h) };
        let mut r = rect(w, h);
        unsafe {
            if v.canResize() == kResultOk {
                v.checkSizeConstraint(&mut r);
                v.onSize(&mut r);
            } else {
                v.getSize(&mut r);
            }
        }
        size(&r).unwrap_or((w, h))
    }

    fn fds(&self) -> Vec<(i32, u32)> {
        self.host.fds()
    }

    unsafe fn on_fd(&mut self, fd: i32, _flags: u32) {
        unsafe { self.host.on_fd(fd) };
    }

    unsafe fn destroy(&mut self) {
        unsafe {
            self.close();
            self.component.setActive(0);
            if let Some((a, b)) = self.joined.take() {
                a.disconnect(b.as_ptr());
                b.disconnect(a.as_ptr());
            }
            if let Some(c) = self.controller.take() {
                c.setComponentHandler(ptr::null_mut());
                if self.apart {
                    c.terminate();
                }
            }
            self.component.terminate();
        }
        let _ = &self.context;
    }
}

/// An audio bus and its own buffers, for channels the engine has none for.
struct Bus {
    main: bool,
    bufs: Vec<Vec<f32>>,
    ptrs: Vec<*mut f32>,
}

impl Bus {
    fn new(channels: usize, main: bool, max_block: usize) -> Bus {
        let mut bufs: Vec<Vec<f32>> = (0..channels).map(|_| vec![0.0; max_block]).collect();
        let ptrs = bufs.iter_mut().map(|b| b.as_mut_ptr()).collect();
        Bus { main, bufs, ptrs }
    }
}

/// The buses one way, and the list of them the plugin gets.
struct Buses {
    each: Vec<Bus>,
    list: Vec<AudioBusBuffers>,
    main: Option<usize>,
}

impl Buses {
    fn new(mut each: Vec<Bus>) -> Buses {
        let list = each
            .iter_mut()
            .map(|b| AudioBusBuffers {
                numChannels: b.ptrs.len() as i32,
                silenceFlags: 0,
                __field0: AudioBusBuffers__type0 { channelBuffers32: b.ptrs.as_mut_ptr() },
            })
            .collect();
        let main = each.iter().position(|b| b.main);
        Buses { each, list, main }
    }
}

/// How a plugin takes what a note does while it sounds.
#[derive(Default)]
struct Speaks {
    /// Note expressions it knows, a bit for each type.
    types: u32,
    /// Its parameters for the pitch wheel and for controller 74, for all
    /// notes at once.
    bend: Option<ParamID>,
    slide: Option<ParamID>,
}

impl Speaks {
    fn knows(&self, kind: NoteExpressionTypeID) -> bool {
        self.types & (1 << kind) != 0
    }
}

/// The audio thread's side.
struct Vst3Audio {
    processor: ComPtr<IAudioProcessor>,
    host: ComWrapper<HostSide>,
    ins: Buses,
    outs: Buses,
    /// It takes notes.
    notes: bool,
    speaks: Speaks,
    /// Notes started and not released: (id, key).
    held: Vec<(i32, u16)>,
    /// Taken from the host side.
    edits: Vec<Set>,
    input: ComWrapper<Changes>,
    output: ComWrapper<Changes>,
    events: ComWrapper<Events>,
    said: ComWrapper<Events>,
    tell: rtrb::Producer<Set>,
    steady: i64,
    rate: f64,
}

// SAFETY: the plugin's audio side is handed to one thread and used there.
// Of the host side it only touches the edits, behind their lock.
unsafe impl Send for Vst3Audio {}

impl Vst3Audio {
    fn event(&self, at: u32, kind: u32, what: Event__type0) {
        self.events.push(Event {
            busIndex: 0,
            sampleOffset: at as i32,
            ppqPosition: 0.0,
            flags: Event_::EventFlags_::kIsLive as u16,
            r#type: kind as u16,
            __field0: what,
        });
    }

    fn off(&self, at: u32, id: i32, key: u16) {
        let noteOff = NoteOffEvent { channel: 0, pitch: key as i16, velocity: 0.5, noteId: id, tuning: 0.0 };
        self.event(at, Event_::EventTypes_::kNoteOffEvent as u32, Event__type0 { noteOff });
    }

    /// The event for a note, or for how it moves.
    fn note(&mut self, e: &PlugEvent) {
        if !self.notes {
            return;
        }
        use NoteExpressionTypeIDs_ as x;
        match e.kind {
            PlugEvent::ON => {
                if self.held.len() < self.held.capacity() {
                    self.held.push((e.id, e.key));
                }
                let noteOn = NoteOnEvent {
                    channel: 0,
                    pitch: e.key as i16,
                    tuning: 0.0,
                    velocity: e.value.clamp(0.0, 1.0),
                    length: 0,
                    noteId: e.id,
                };
                self.event(e.at, Event_::EventTypes_::kNoteOnEvent as u32, Event__type0 { noteOn });
            }
            PlugEvent::OFF => {
                self.held.retain(|h| h.0 != e.id);
                self.off(e.at, e.id, e.key);
            }
            PlugEvent::ALL_OFF => {
                while let Some((id, key)) = self.held.pop() {
                    self.off(e.at, id, key);
                }
            }
            PlugEvent::PRESSURE => {
                let pressure = e.value.clamp(0.0, 1.0);
                let polyPressure = PolyPressureEvent { channel: 0, pitch: e.key as i16, pressure, noteId: e.id };
                self.event(e.at, Event_::EventTypes_::kPolyPressureEvent as u32, Event__type0 { polyPressure });
            }
            kind => {
                let v = e.value as f64;
                // 120 semitones either way, and four times as loud, are full
                let (typeId, value) = match kind {
                    PlugEvent::BEND => (x::kTuningTypeID, v / 240.0 + 0.5),
                    PlugEvent::SLIDE => (x::kBrightnessTypeID, v),
                    PlugEvent::GAIN => (x::kVolumeTypeID, v / 4.0),
                    PlugEvent::PAN => (x::kPanTypeID, (v + 1.0) / 2.0),
                    _ => return,
                };
                if self.speaks.knows(typeId) {
                    let value = value.clamp(0.0, 1.0);
                    let noteExpressionValue = NoteExpressionValueEvent { typeId, noteId: e.id, value };
                    let kind = Event_::EventTypes_::kNoteExpressionValueEvent as u32;
                    return self.event(e.at, kind, Event__type0 { noteExpressionValue });
                }
                // the wheel moves every note, two semitones at most
                let wheel = match kind {
                    PlugEvent::BEND => self.speaks.bend.map(|id| (id, (v / 2.0).clamp(-1.0, 1.0) * 0.5 + 0.5)),
                    PlugEvent::SLIDE => self.speaks.slide.map(|id| (id, v.clamp(0.0, 1.0))),
                    _ => None,
                };
                if let Some((id, v)) = wheel {
                    self.input.push(id, e.at as i32, v);
                }
            }
        }
    }

    /// Takes in what was turned in the window. True if anything was.
    fn take_edits(&mut self, moved: &mut dyn FnMut(Set)) -> bool {
        self.edits.clear();
        // the window's thread holds it for a moment at most: else next time
        if let Ok(mut e) = self.host.edits.try_lock() {
            let n = e.len().min(self.edits.capacity());
            self.edits.extend(e.drain(..n));
        }
        for &(id, v) in &self.edits {
            self.input.push(id, 0, v);
            moved((id, v));
        }
        !self.edits.is_empty()
    }

    /// Has the plugin play `n` samples, or take parameters in with none.
    unsafe fn run(&mut self, n: usize, context: &mut ProcessContext) {
        let buses = n > 0;
        let list =
            |b: &mut Buses| if buses { (b.list.len() as i32, b.list.as_mut_ptr()) } else { (0, ptr::null_mut()) };
        let ((numInputs, inputs), (numOutputs, outputs)) = (list(&mut self.ins), list(&mut self.outs));
        let mut data = ProcessData {
            processMode: ProcessModes_::kRealtime as i32,
            symbolicSampleSize: SymbolicSampleSizes_::kSample32 as i32,
            numSamples: n as i32,
            numInputs,
            numOutputs,
            inputs,
            outputs,
            inputParameterChanges: lend(&self.input),
            outputParameterChanges: lend(&self.output),
            inputEvents: lend(&self.events),
            outputEvents: lend(&self.said),
            processContext: context,
        };
        self.output.clear();
        self.said.clear();
        // SAFETY: per the callers.
        unsafe { self.processor.process(&mut data) };
        // what it moved itself (meters, mostly) goes to its window
        for s in self.output.last() {
            let _ = self.tell.push(s);
        }
        self.input.clear();
        self.events.clear();
    }

    fn context(&self, t: &Transport) -> ProcessContext {
        use ProcessContext_::StatesAndFlags_ as f;
        let playing = if t.playing != 0 { f::kPlaying } else { 0 };
        let recording = if t.recording != 0 { f::kRecording } else { 0 };
        let known = f::kProjectTimeMusicValid | f::kBarPositionValid | f::kTempoValid | f::kTimeSigValid;
        ProcessContext {
            state: (known | f::kContTimeValid | playing | recording) as u32,
            sampleRate: self.rate,
            projectTimeSamples: (t.beat * 60.0 / t.bpm.max(1.0) * self.rate).round() as i64,
            systemTime: 0,
            continousTimeSamples: self.steady,
            projectTimeMusic: t.beat,
            barPositionMusic: t.bar_beat,
            cycleStartMusic: 0.0,
            cycleEndMusic: 0.0,
            tempo: t.bpm,
            timeSigNumerator: t.sig.0 as i32,
            timeSigDenominator: t.sig.1 as i32,
            chord: Chord { keyNote: 0, rootNote: 0, chordMask: 0 },
            smpteOffsetSubframes: 0,
            frameRate: FrameRate { framesPerSecond: 0, flags: 0 },
            samplesToNextClock: 0,
        }
    }
}

// SAFETY, for the calls below: on the audio thread with an active plugin,
// per the trait.
impl Audio for Vst3Audio {
    unsafe fn start(&mut self) {
        unsafe { self.processor.setProcessing(1) };
        self.held.clear();
    }

    unsafe fn stop(&mut self) {
        unsafe { self.processor.setProcessing(0) };
    }

    unsafe fn process(&mut self, b: &Block<'_>, moved: &mut dyn FnMut(Set)) {
        let n = b.frames;
        for &(id, v) in b.sets {
            self.input.push(id, 0, v);
            let _ = self.tell.push((id, v));
        }
        self.take_edits(moved);
        b.events.iter().for_each(|e| self.note(e));
        // the main buses use the engine's buffers where the channels match
        if let Some(p) = self.ins.main.map(|i| &mut self.ins.each[i]) {
            match p.ptrs.len() {
                0 => {}
                1 => {
                    for (k, v) in p.bufs[0][..n].iter_mut().enumerate() {
                        // SAFETY: `n` samples each, per the caller.
                        *v = unsafe { (*b.input[0].add(k) + *b.input[1].add(k)) * 0.5 };
                    }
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
        let instrument = self.ins.each.is_empty();
        if instrument {
            self.outs.each.iter_mut().flat_map(|p| &mut p.bufs).for_each(|b| b[..n].fill(0.0));
        }
        if let Some(p) = self.outs.main.map(|i| &mut self.outs.each[i]) {
            for (q, out) in p.ptrs.iter_mut().zip(b.output) {
                *q = out;
            }
        }
        self.ins.list.iter_mut().chain(&mut self.outs.list).for_each(|b| b.silenceFlags = 0);
        let mut context = self.context(b.song);
        unsafe { self.run(n, &mut context) };
        self.steady += n as i64;
        let Some(i) = self.outs.main else { return };
        // one channel plays on both sides; an instrument's other outputs
        // are heard with its main one
        if self.outs.each[i].ptrs.len() == 1 {
            // SAFETY: `n` samples each, apart.
            unsafe { ptr::copy_nonoverlapping(b.output[0], b.output[1], n) };
        }
        if instrument {
            for (_, p) in self.outs.each.iter().enumerate().filter(|(j, _)| *j != i) {
                let Some(last) = p.bufs.len().checked_sub(1) else { continue };
                for (c, out) in b.output.iter().enumerate() {
                    for (k, x) in p.bufs[c.min(last)][..n].iter().enumerate() {
                        // SAFETY: as above.
                        unsafe { *out.add(k) += x };
                    }
                }
            }
        }
    }

    unsafe fn idle(&mut self, moved: &mut dyn FnMut(Set)) {
        if self.take_edits(moved) {
            let mut context = self.context(&Transport::default());
            unsafe { self.run(0, &mut context) };
        }
    }
}
