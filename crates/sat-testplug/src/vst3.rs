//! A small VST3 instrument for tests, in two halves as most are: every note
//! is a constant as loud as its velocity times `gain`, half as loud again
//! per semitone of tuning. Turning `link` has the controller turn `gain` to
//! a quarter, the way a window does.

// the interface's names, and its constants, which are signed on Windows
#![allow(non_snake_case, non_upper_case_globals, clippy::unnecessary_cast)]

use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_void};

use vst3::Steinberg::Vst::*;
use vst3::Steinberg::*;
use vst3::{Class, ComPtr, ComRef, ComWrapper, uid};

const COMPONENT: TUID = uid(0x5A7D0001, 0x11112222, 0x33334444, 0x55556666);
const CONTROLLER: TUID = uid(0x5A7D0002, 0x11112222, 0x33334444, 0x55556666);
const GAIN: ParamID = 7;
const LINK: ParamID = 9;

fn chars(s: &str, out: &mut [c_char]) {
    out.fill(0);
    out.iter_mut().zip(s.bytes()).for_each(|(o, b)| *o = b as c_char);
}

fn wide(s: &str, out: &mut [TChar]) {
    out.fill(0);
    out.iter_mut().zip(s.encode_utf16()).for_each(|(o, c)| *o = c);
}

/// Reads the one number a state is.
unsafe fn read(s: *mut IBStream) -> Option<f64> {
    let mut b = [0u8; 8];
    let mut n = 0;
    // SAFETY: a stream of the host's.
    let ok = unsafe { ComRef::from_raw(s)?.read(b.as_mut_ptr() as *mut c_void, 8, &mut n) };
    (ok == kResultOk && n == 8).then(|| f64::from_le_bytes(b))
}

unsafe fn write(s: *mut IBStream, v: f64) -> tresult {
    let mut b = v.to_le_bytes();
    // SAFETY: as above.
    let Some(s) = (unsafe { ComRef::from_raw(s) }) else { return kInvalidArgument };
    unsafe { s.write(b.as_mut_ptr() as *mut c_void, 8, std::ptr::null_mut()) }
}

struct Note {
    id: i32,
    level: f64,
    tuning: f64,
}

struct Component {
    gain: Cell<f64>,
    notes: RefCell<Vec<Note>>,
}

impl Class for Component {
    type Interfaces = (IComponent, IAudioProcessor);
}

// SAFETY, for every implementation below: the host passes what VST3 asks.
impl IPluginBaseTrait for Component {
    unsafe fn initialize(&self, _context: *mut FUnknown) -> tresult {
        kResultOk
    }

    unsafe fn terminate(&self) -> tresult {
        kResultOk
    }
}

impl IComponentTrait for Component {
    unsafe fn getControllerClassId(&self, id: *mut TUID) -> tresult {
        unsafe { *id = CONTROLLER };
        kResultOk
    }

    unsafe fn setIoMode(&self, _mode: IoMode) -> tresult {
        kNotImplemented
    }

    unsafe fn getBusCount(&self, kind: MediaType, dir: BusDirection) -> int32 {
        // notes in, sound out
        ((kind == MediaTypes_::kEvent as MediaType) == (dir == BusDirections_::kInput as BusDirection)) as int32
    }

    unsafe fn getBusInfo(&self, kind: MediaType, dir: BusDirection, i: int32, bus: *mut BusInfo) -> tresult {
        if i != 0 {
            return kInvalidArgument;
        }
        let bus = unsafe { &mut *bus };
        (bus.mediaType, bus.direction, bus.channelCount) = (kind, dir, 2);
        (bus.busType, bus.flags) = (BusTypes_::kMain as BusType, 1);
        wide("main", &mut bus.name);
        kResultOk
    }

    unsafe fn getRoutingInfo(&self, _i: *mut RoutingInfo, _o: *mut RoutingInfo) -> tresult {
        kNotImplemented
    }

    unsafe fn activateBus(&self, _k: MediaType, _d: BusDirection, _i: int32, _on: TBool) -> tresult {
        kResultOk
    }

    unsafe fn setActive(&self, _on: TBool) -> tresult {
        self.notes.borrow_mut().clear();
        kResultOk
    }

    unsafe fn setState(&self, s: *mut IBStream) -> tresult {
        let Some(v) = (unsafe { read(s) }) else { return kResultFalse };
        self.gain.set(v);
        kResultOk
    }

    unsafe fn getState(&self, s: *mut IBStream) -> tresult {
        unsafe { write(s, self.gain.get()) }
    }
}

impl IAudioProcessorTrait for Component {
    unsafe fn setBusArrangements(
        &self,
        _i: *mut SpeakerArrangement,
        ins: int32,
        out: *mut SpeakerArrangement,
        outs: int32,
    ) -> tresult {
        let ok = ins == 0 && outs == 1 && unsafe { *out } == SpeakerArr::kStereo;
        if ok { kResultTrue } else { kResultFalse }
    }

    unsafe fn getBusArrangement(&self, _d: BusDirection, _i: int32, a: *mut SpeakerArrangement) -> tresult {
        unsafe { *a = SpeakerArr::kStereo };
        kResultOk
    }

    unsafe fn canProcessSampleSize(&self, _size: int32) -> tresult {
        kResultOk
    }

    unsafe fn getLatencySamples(&self) -> uint32 {
        0
    }

    unsafe fn setupProcessing(&self, _setup: *mut ProcessSetup) -> tresult {
        kResultOk
    }

    unsafe fn setProcessing(&self, _on: TBool) -> tresult {
        kResultOk
    }

    unsafe fn process(&self, data: *mut ProcessData) -> tresult {
        unsafe {
            let d = &*data;
            if let Some(c) = ComRef::from_raw(d.inputParameterChanges) {
                for i in 0..c.getParameterCount() {
                    let Some(q) = ComRef::from_raw(c.getParameterData(i)) else { continue };
                    let (mut at, mut v) = (0, 0.0);
                    let last = q.getPointCount() - 1;
                    if q.getParameterId() == GAIN && q.getPoint(last, &mut at, &mut v) == kResultOk {
                        self.gain.set(v);
                    }
                }
            }
            let mut notes = self.notes.borrow_mut();
            if let Some(l) = ComRef::from_raw(d.inputEvents) {
                for i in 0..l.getEventCount() {
                    let mut e: Event = std::mem::zeroed();
                    l.getEvent(i, &mut e);
                    use Event_::EventTypes_ as t;
                    match e.r#type as u32 {
                        k if k == t::kNoteOnEvent as u32 => {
                            let n = e.__field0.noteOn;
                            notes.push(Note { id: n.noteId, level: n.velocity as f64, tuning: 0.0 });
                        }
                        k if k == t::kNoteOffEvent as u32 => {
                            let id = e.__field0.noteOff.noteId;
                            notes.retain(|n| n.id != id);
                        }
                        k if k == t::kNoteExpressionValueEvent as u32 => {
                            let x = e.__field0.noteExpressionValue;
                            let tuned = (x.value - 0.5) * 240.0;
                            notes.iter_mut().filter(|n| n.id == x.noteId).for_each(|n| n.tuning = tuned);
                        }
                        _ => {}
                    }
                }
            }
            let sum: f64 = notes.iter().map(|n| n.level * (1.0 + n.tuning / 2.0)).sum();
            if d.numSamples > 0 && d.numOutputs == 1 {
                let bus = &*d.outputs;
                for c in 0..bus.numChannels as usize {
                    let out = *bus.__field0.channelBuffers32.add(c);
                    std::slice::from_raw_parts_mut(out, d.numSamples as usize).fill((sum * self.gain.get()) as f32);
                }
            }
        }
        kResultOk
    }

    unsafe fn getTailSamples(&self) -> uint32 {
        0
    }
}

#[derive(Default)]
struct Controller {
    gain: Cell<f64>,
    link: Cell<f64>,
    handler: RefCell<Option<ComPtr<IComponentHandler>>>,
}

impl Class for Controller {
    type Interfaces = (IEditController, INoteExpressionController);
}

impl IPluginBaseTrait for Controller {
    unsafe fn initialize(&self, _context: *mut FUnknown) -> tresult {
        kResultOk
    }

    unsafe fn terminate(&self) -> tresult {
        kResultOk
    }
}

impl IEditControllerTrait for Controller {
    unsafe fn setComponentState(&self, s: *mut IBStream) -> tresult {
        let Some(v) = (unsafe { read(s) }) else { return kResultFalse };
        self.gain.set(v);
        kResultOk
    }

    unsafe fn setState(&self, _s: *mut IBStream) -> tresult {
        kNotImplemented
    }

    unsafe fn getState(&self, _s: *mut IBStream) -> tresult {
        kNotImplemented
    }

    unsafe fn getParameterCount(&self) -> int32 {
        2
    }

    unsafe fn getParameterInfo(&self, i: int32, info: *mut ParameterInfo) -> tresult {
        let p = unsafe { &mut *info };
        let (id, name, unit, default) = match i {
            0 => (GAIN, "gain", "%", 1.0),
            1 => (LINK, "link", "", 0.0),
            _ => return kInvalidArgument,
        };
        (p.id, p.defaultNormalizedValue, p.stepCount, p.unitId) = (id, default, 0, 0);
        p.flags = ParameterInfo_::ParameterFlags_::kCanAutomate;
        wide(name, &mut p.title);
        wide(name, &mut p.shortTitle);
        wide(unit, &mut p.units);
        kResultOk
    }

    unsafe fn getParamStringByValue(&self, _id: ParamID, v: ParamValue, out: *mut String128) -> tresult {
        wide(&format!("{:.0}", v * 100.0), unsafe { &mut *out });
        kResultOk
    }

    unsafe fn getParamValueByString(&self, _id: ParamID, _s: *mut TChar, _v: *mut ParamValue) -> tresult {
        kNotImplemented
    }

    unsafe fn normalizedParamToPlain(&self, _id: ParamID, v: ParamValue) -> ParamValue {
        v
    }

    unsafe fn plainParamToNormalized(&self, _id: ParamID, v: ParamValue) -> ParamValue {
        v
    }

    unsafe fn getParamNormalized(&self, id: ParamID) -> ParamValue {
        if id == GAIN { self.gain.get() } else { self.link.get() }
    }

    unsafe fn setParamNormalized(&self, id: ParamID, v: ParamValue) -> tresult {
        if id == GAIN {
            self.gain.set(v);
        } else if self.link.replace(v) != v
            && let Some(h) = &*self.handler.borrow()
        {
            self.gain.set(0.25);
            unsafe {
                h.beginEdit(GAIN);
                h.performEdit(GAIN, 0.25);
                h.endEdit(GAIN);
            }
        }
        kResultOk
    }

    unsafe fn setComponentHandler(&self, h: *mut IComponentHandler) -> tresult {
        *self.handler.borrow_mut() = unsafe { ComRef::from_raw(h) }.map(|h| h.to_com_ptr());
        kResultOk
    }

    unsafe fn createView(&self, _name: FIDString) -> *mut IPlugView {
        std::ptr::null_mut()
    }
}

impl INoteExpressionControllerTrait for Controller {
    unsafe fn getNoteExpressionCount(&self, _bus: int32, _channel: int16) -> int32 {
        1
    }

    unsafe fn getNoteExpressionInfo(
        &self,
        _bus: int32,
        _channel: int16,
        i: int32,
        info: *mut NoteExpressionTypeInfo,
    ) -> tresult {
        if i != 0 {
            return kInvalidArgument;
        }
        unsafe { (*info).typeId = NoteExpressionTypeIDs_::kTuningTypeID };
        kResultOk
    }

    unsafe fn getNoteExpressionStringByValue(
        &self,
        _bus: int32,
        _channel: int16,
        _id: NoteExpressionTypeID,
        _v: NoteExpressionValue,
        _s: *mut String128,
    ) -> tresult {
        kNotImplemented
    }

    unsafe fn getNoteExpressionValueByString(
        &self,
        _bus: int32,
        _channel: int16,
        _id: NoteExpressionTypeID,
        _s: *const TChar,
        _v: *mut NoteExpressionValue,
    ) -> tresult {
        kNotImplemented
    }
}

struct Factory;

impl Class for Factory {
    type Interfaces = (IPluginFactory2,);
}

/// What the library holds: id, category, kinds, name.
const CLASSES: [(TUID, &str, &str); 2] =
    [(COMPONENT, "Audio Module Class", "Instrument|Synth"), (CONTROLLER, "Component Controller Class", "")];

impl IPluginFactoryTrait for Factory {
    unsafe fn getFactoryInfo(&self, info: *mut PFactoryInfo) -> tresult {
        chars("sat", unsafe { &mut (*info).vendor });
        kResultOk
    }

    unsafe fn countClasses(&self) -> int32 {
        CLASSES.len() as int32
    }

    unsafe fn getClassInfo(&self, i: int32, info: *mut PClassInfo) -> tresult {
        let (Some(c), p) = (CLASSES.get(i as usize), unsafe { &mut *info }) else { return kInvalidArgument };
        (p.cid, p.cardinality) = (c.0, 0x7fff_ffff);
        chars(c.1, &mut p.category);
        chars("sat vst3 test", &mut p.name);
        kResultOk
    }

    unsafe fn createInstance(&self, cid: FIDString, iid: FIDString, obj: *mut *mut c_void) -> tresult {
        let made = match unsafe { *(cid as *const TUID) } {
            COMPONENT => {
                ComWrapper::new(Component { gain: Cell::new(1.0), notes: RefCell::default() }).to_com_ptr::<FUnknown>()
            }
            CONTROLLER => ComWrapper::new(Controller::default()).to_com_ptr::<FUnknown>(),
            _ => None,
        };
        let Some(p) = made else { return kInvalidArgument };
        unsafe { ((*(*p.as_ptr()).vtbl).queryInterface)(p.as_ptr(), iid as *const TUID, obj) }
    }
}

impl IPluginFactory2Trait for Factory {
    unsafe fn getClassInfo2(&self, i: int32, info: *mut PClassInfo2) -> tresult {
        let (Some(c), p) = (CLASSES.get(i as usize), unsafe { &mut *info }) else { return kInvalidArgument };
        (p.cid, p.cardinality) = (c.0, 0x7fff_ffff);
        chars(c.1, &mut p.category);
        chars("sat vst3 test", &mut p.name);
        chars(c.2, &mut p.subCategories);
        kResultOk
    }
}

/// The entry points VST3 hosts look up.
#[unsafe(no_mangle)]
pub extern "system" fn GetPluginFactory() -> *mut IPluginFactory {
    ComWrapper::new(Factory).to_com_ptr::<IPluginFactory>().map_or(std::ptr::null_mut(), ComPtr::into_raw)
}

#[cfg(target_os = "linux")]
mod entry {
    #[unsafe(no_mangle)]
    pub extern "C" fn ModuleEntry(handle: *mut std::ffi::c_void) -> bool {
        !handle.is_null()
    }
    #[unsafe(no_mangle)]
    pub extern "C" fn ModuleExit() -> bool {
        true
    }
}

#[cfg(target_os = "macos")]
mod entry {
    #[unsafe(no_mangle)]
    pub extern "C" fn bundleEntry(_bundle: *const std::ffi::c_void) -> bool {
        true
    }
    #[unsafe(no_mangle)]
    pub extern "C" fn bundleExit() -> bool {
        true
    }
}
