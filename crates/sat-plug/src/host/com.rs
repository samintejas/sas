//! What a VST3 plugin asks its host for, as objects it can hold: the host
//! itself (with its window frame and run loop), streams, messages, and the
//! lists of parameter changes and events that go with each block.

use std::cell::{Cell, RefCell, UnsafeCell};
use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_void};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use vst3::Steinberg::Linux::{IEventHandlerTrait, ITimerHandlerTrait};
use vst3::Steinberg::Vst::*;
use vst3::Steinberg::*;
use vst3::{Class, ComPtr, ComRef, ComWrapper, Interface};

use super::{Set, Wish};

/// Most points of one parameter in a block.
const POINTS: usize = 16;

/// `s` as VST3 writes text, cut to fit.
pub(crate) fn wide(s: &str, out: &mut [TChar]) {
    out.fill(0);
    let room = out.len().saturating_sub(1);
    out.iter_mut().zip(s.encode_utf16().take(room)).for_each(|(o, c)| *o = c);
}

/// Text a plugin wrote.
pub(crate) fn narrow(s: &[TChar]) -> String {
    let end = s.iter().position(|c| *c == 0).unwrap_or(s.len());
    String::from_utf16_lossy(&s[..end]).trim().to_string()
}

/// What the host's main thread keeps for a plugin. Parameter edits may
/// come from any thread; everything else from the main one.
#[derive(Default)]
pub(crate) struct HostSide {
    pub wishes: Mutex<Vec<Wish>>,
    /// Parameters turned in the window, on their way to the audio side.
    pub edits: Mutex<Vec<Set>>,
    timers: RefCell<Vec<Timer>>,
    files: RefCell<Vec<(ComPtr<Linux::IEventHandler>, i32)>>,
}

struct Timer {
    handler: ComPtr<Linux::ITimerHandler>,
    period: Duration,
    due: Instant,
}

impl HostSide {
    pub fn new() -> HostSide {
        // the audio side takes edits out without allocating
        HostSide { edits: Mutex::new(Vec::with_capacity(EDITS)), ..HostSide::default() }
    }

    pub fn wish(&self, w: Wish) {
        let mut v = self.wishes.lock().unwrap_or_else(PoisonError::into_inner);
        if !v.contains(&w) {
            v.push(w);
        }
    }

    /// Runs the timers that are due.
    ///
    /// # Safety
    /// On the main thread. The handlers may register and unregister.
    pub unsafe fn run_timers(&self) {
        let now = Instant::now();
        let mut due = Vec::new();
        for t in self.timers.borrow_mut().iter_mut().filter(|t| t.due <= now) {
            t.due = now + t.period;
            due.push(t.handler.clone());
        }
        for h in due {
            // one before it may have stopped it
            let there = self.timers.borrow().iter().any(|t| t.handler.as_ptr() == h.as_ptr());
            if there {
                // SAFETY: a live handler, on the main thread.
                unsafe { h.onTimer() };
            }
        }
    }

    pub fn fds(&self) -> Vec<(i32, u32)> {
        self.files.borrow().iter().map(|(_, fd)| (*fd, 1)).collect()
    }

    /// `fd` can be read.
    ///
    /// # Safety
    /// As for [`HostSide::run_timers`].
    pub unsafe fn on_fd(&self, fd: i32) {
        let all: Vec<_> = self.files.borrow().iter().filter(|f| f.1 == fd).map(|f| f.0.clone()).collect();
        for h in all {
            let there = self.files.borrow().iter().any(|f| f.0.as_ptr() == h.as_ptr() && f.1 == fd);
            if there {
                // SAFETY: a live handler, on the main thread.
                unsafe { h.onFDIsSet(fd) };
            }
        }
    }
}

/// Edits that can wait between two blocks.
const EDITS: usize = 1024;

impl Class for HostSide {
    type Interfaces =
        (IHostApplication, IComponentHandler, IComponentHandler2, IUnitHandler, IPlugFrame, Linux::IRunLoop);
}

/// Hands `obj` out as interface `iid`.
unsafe fn give<C: Class>(obj: ComWrapper<C>, iid: *mut TUID, out: *mut *mut c_void) -> tresult
where
    C::Interfaces: vst3::com_scrape_types::MakeHeader<C, ComWrapper<C>>,
{
    let Some(p) = obj.to_com_ptr::<FUnknown>() else { return kNoInterface };
    // SAFETY: a live object; the plugin's pointers are per the interface.
    unsafe { ((*(*p.as_ptr()).vtbl).queryInterface)(p.as_ptr(), iid, out) }
}

// SAFETY, for every implementation below: the plugin passes valid pointers,
// as the interfaces ask.
impl IHostApplicationTrait for HostSide {
    unsafe fn getName(&self, name: *mut String128) -> tresult {
        let Some(n) = (unsafe { name.as_mut() }) else { return kInvalidArgument };
        wide("Signals", n);
        kResultOk
    }

    unsafe fn createInstance(&self, cid: *mut TUID, iid: *mut TUID, obj: *mut *mut c_void) -> tresult {
        if cid.is_null() || iid.is_null() || obj.is_null() {
            return kInvalidArgument;
        }
        // SAFETY: as above.
        unsafe {
            match *cid {
                c if c == IMessage_iid => give(ComWrapper::new(Message::default()), iid, obj),
                c if c == IAttributeList_iid => give(ComWrapper::new(Attributes::default()), iid, obj),
                _ => {
                    *obj = std::ptr::null_mut();
                    kNoInterface
                }
            }
        }
    }
}

impl IComponentHandlerTrait for HostSide {
    unsafe fn beginEdit(&self, _id: ParamID) -> tresult {
        kResultOk
    }

    unsafe fn performEdit(&self, id: ParamID, v: ParamValue) -> tresult {
        let mut e = self.edits.lock().unwrap_or_else(PoisonError::into_inner);
        // only where it ended up counts, so a stopped engine fills nothing
        if let Some(x) = e.iter_mut().find(|x| x.0 == id) {
            x.1 = v;
        } else if e.len() < EDITS {
            e.push((id, v));
        } else {
            return kResultFalse;
        }
        kResultOk
    }

    unsafe fn endEdit(&self, _id: ParamID) -> tresult {
        self.wish(Wish::Dirty);
        kResultOk
    }

    unsafe fn restartComponent(&self, flags: int32) -> tresult {
        let has = |f: RestartFlags| flags & f != 0;
        if has(RestartFlags_::kReloadComponent) || has(RestartFlags_::kIoChanged) || has(RestartFlags_::kLatencyChanged)
        {
            self.wish(Wish::Restart);
        }
        if has(RestartFlags_::kParamTitlesChanged) || has(RestartFlags_::kReloadComponent) {
            self.wish(Wish::Params);
        }
        if has(RestartFlags_::kParamValuesChanged) {
            self.wish(Wish::Values);
        }
        kResultOk
    }
}

impl IComponentHandler2Trait for HostSide {
    unsafe fn setDirty(&self, state: TBool) -> tresult {
        if state != 0 {
            self.wish(Wish::Dirty);
        }
        kResultOk
    }

    unsafe fn requestOpenEditor(&self, _name: FIDString) -> tresult {
        kNotImplemented
    }

    unsafe fn startGroupEdit(&self) -> tresult {
        kResultOk
    }

    unsafe fn finishGroupEdit(&self) -> tresult {
        kResultOk
    }
}

impl IUnitHandlerTrait for HostSide {
    unsafe fn notifyUnitSelection(&self, _unit: UnitID) -> tresult {
        kResultOk
    }

    unsafe fn notifyProgramListChange(&self, _list: ProgramListID, _program: int32) -> tresult {
        kResultOk
    }
}

impl IPlugFrameTrait for HostSide {
    unsafe fn resizeView(&self, view: *mut IPlugView, size: *mut ViewRect) -> tresult {
        // SAFETY: as above.
        let (Some(view), Some(r)) = (unsafe { ComRef::from_raw(view) }, unsafe { size.as_ref() }) else {
            return kInvalidArgument;
        };
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        if w <= 0 || h <= 0 {
            return kInvalidArgument;
        }
        self.wish(Wish::Resize(w as u32, h as u32));
        let mut r = ViewRect { left: 0, top: 0, right: w, bottom: h };
        unsafe { view.onSize(&mut r) };
        kResultOk
    }
}

impl Linux::IRunLoopTrait for HostSide {
    unsafe fn registerEventHandler(&self, h: *mut Linux::IEventHandler, fd: Linux::FileDescriptor) -> tresult {
        // SAFETY: as above; held until it is unregistered.
        let Some(h) = (unsafe { ComRef::from_raw(h) }) else { return kInvalidArgument };
        self.files.borrow_mut().push((h.to_com_ptr(), fd));
        kResultOk
    }

    unsafe fn unregisterEventHandler(&self, h: *mut Linux::IEventHandler) -> tresult {
        // let go of after the list is, as that may call back
        let mut gone = Vec::new();
        self.files.borrow_mut().retain(|f| {
            let keep = f.0.as_ptr() != h;
            if !keep {
                gone.push(f.0.clone());
            }
            keep
        });
        if gone.is_empty() { kInvalidArgument } else { kResultOk }
    }

    unsafe fn registerTimer(&self, h: *mut Linux::ITimerHandler, ms: Linux::TimerInterval) -> tresult {
        // SAFETY: as above.
        let Some(h) = (unsafe { ComRef::from_raw(h) }) else { return kInvalidArgument };
        let period = Duration::from_millis(ms.max(1));
        let due = Instant::now() + period;
        self.timers.borrow_mut().push(Timer { handler: h.to_com_ptr(), period, due });
        kResultOk
    }

    unsafe fn unregisterTimer(&self, h: *mut Linux::ITimerHandler) -> tresult {
        let mut gone = Vec::new();
        self.timers.borrow_mut().retain(|t| {
            let keep = t.handler.as_ptr() != h;
            if !keep {
                gone.push(t.handler.clone());
            }
            keep
        });
        if gone.is_empty() { kInvalidArgument } else { kResultOk }
    }
}

/// Bytes a plugin reads from or writes to.
#[derive(Default)]
pub(crate) struct Stream(RefCell<(Vec<u8>, usize)>);

impl Stream {
    pub fn new(bytes: &[u8]) -> ComWrapper<Stream> {
        ComWrapper::new(Stream(RefCell::new((bytes.to_vec(), 0))))
    }

    pub fn bytes(&self) -> Vec<u8> {
        self.0.borrow().0.clone()
    }

    pub fn rewind(&self) {
        self.0.borrow_mut().1 = 0;
    }
}

/// The pointer to hand a plugin a stream by, while `s` lives.
pub(crate) fn stream(s: &ComWrapper<Stream>) -> *mut IBStream {
    s.as_com_ref::<IBStream>().map_or(std::ptr::null_mut(), |r| r.as_ptr())
}

impl Class for Stream {
    type Interfaces = (IBStream,);
}

impl IBStreamTrait for Stream {
    unsafe fn read(&self, buffer: *mut c_void, n: int32, did: *mut int32) -> tresult {
        if buffer.is_null() || n < 0 {
            return kInvalidArgument;
        }
        let mut s = self.0.borrow_mut();
        let (bytes, at) = &mut *s;
        let k = (n as usize).min(bytes.len().saturating_sub(*at));
        // SAFETY: `buffer` holds `n` bytes, and `k` more are there to read.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr().add((*at).min(bytes.len())), buffer as *mut u8, k) };
        *at += k;
        if let Some(d) = unsafe { did.as_mut() } {
            *d = k as int32;
        }
        kResultOk
    }

    unsafe fn write(&self, buffer: *mut c_void, n: int32, did: *mut int32) -> tresult {
        if (buffer.is_null() && n != 0) || n < 0 {
            return kInvalidArgument;
        }
        let mut s = self.0.borrow_mut();
        let (bytes, at) = &mut *s;
        let end = *at + n as usize;
        if bytes.len() < end {
            bytes.resize(end, 0);
        }
        if n > 0 {
            // SAFETY: `n` bytes at `buffer`, and room for them made above.
            unsafe { std::ptr::copy_nonoverlapping(buffer as *const u8, bytes.as_mut_ptr().add(*at), n as usize) };
        }
        *at = end;
        if let Some(d) = unsafe { did.as_mut() } {
            *d = n;
        }
        kResultOk
    }

    unsafe fn seek(&self, pos: int64, mode: int32, result: *mut int64) -> tresult {
        let mut s = self.0.borrow_mut();
        let from = match mode as u32 {
            0 => 0,
            1 => s.1 as i64,
            2 => s.0.len() as i64,
            _ => return kInvalidArgument,
        };
        s.1 = from.saturating_add(pos).clamp(0, s.0.len() as i64) as usize;
        if let Some(r) = unsafe { result.as_mut() } {
            *r = s.1 as i64;
        }
        kResultOk
    }

    unsafe fn tell(&self, pos: *mut int64) -> tresult {
        let Some(p) = (unsafe { pos.as_mut() }) else { return kInvalidArgument };
        *p = self.0.borrow().1 as i64;
        kResultOk
    }
}

/// A message between the two halves of a plugin.
#[derive(Default)]
struct Message {
    id: RefCell<CString>,
    attributes: RefCell<Option<ComPtr<IAttributeList>>>,
}

impl Class for Message {
    type Interfaces = (IMessage,);
}

impl IMessageTrait for Message {
    unsafe fn getMessageID(&self) -> FIDString {
        self.id.borrow().as_ptr()
    }

    unsafe fn setMessageID(&self, id: FIDString) {
        let s = if id.is_null() { CString::default() } else { unsafe { CStr::from_ptr(id) }.to_owned() };
        *self.id.borrow_mut() = s;
    }

    unsafe fn getAttributes(&self) -> *mut IAttributeList {
        let mut a = self.attributes.borrow_mut();
        let list = a.get_or_insert_with(|| {
            ComWrapper::new(Attributes::default()).to_com_ptr().expect("it is an attribute list")
        });
        list.as_ptr()
    }
}

enum Value {
    Int(i64),
    Float(f64),
    Text(Vec<TChar>),
    Bytes(Box<[u8]>),
}

#[derive(Default)]
struct Attributes(RefCell<HashMap<CString, Value>>);

impl Attributes {
    unsafe fn set(&self, id: AttrID, v: Value) -> tresult {
        if id.is_null() {
            return kInvalidArgument;
        }
        self.0.borrow_mut().insert(unsafe { CStr::from_ptr(id) }.to_owned(), v);
        kResultOk
    }

    unsafe fn get(&self, id: AttrID, take: impl FnOnce(&Value) -> bool) -> tresult {
        if id.is_null() {
            return kInvalidArgument;
        }
        let ok = self.0.borrow().get(unsafe { CStr::from_ptr(id) }).is_some_and(take);
        if ok { kResultOk } else { kResultFalse }
    }
}

/// The name of an attribute.
type AttrID = *const c_char;

impl Class for Attributes {
    type Interfaces = (IAttributeList,);
}

impl IAttributeListTrait for Attributes {
    unsafe fn setInt(&self, id: AttrID, value: int64) -> tresult {
        unsafe { self.set(id, Value::Int(value)) }
    }

    unsafe fn getInt(&self, id: AttrID, value: *mut int64) -> tresult {
        let get = |v: &Value| matches!(v, Value::Int(x) if unsafe { value.as_mut() }.map(|o| *o = *x).is_some());
        unsafe { self.get(id, get) }
    }

    unsafe fn setFloat(&self, id: AttrID, value: f64) -> tresult {
        unsafe { self.set(id, Value::Float(value)) }
    }

    unsafe fn getFloat(&self, id: AttrID, value: *mut f64) -> tresult {
        let get = |v: &Value| matches!(v, Value::Float(x) if unsafe { value.as_mut() }.map(|o| *o = *x).is_some());
        unsafe { self.get(id, get) }
    }

    unsafe fn setString(&self, id: AttrID, string: *const TChar) -> tresult {
        if string.is_null() {
            return kInvalidArgument;
        }
        let mut s = Vec::new();
        // SAFETY: a nul-terminated text.
        unsafe {
            while *string.add(s.len()) != 0 {
                s.push(*string.add(s.len()));
            }
            self.set(id, Value::Text(s))
        }
    }

    unsafe fn getString(&self, id: AttrID, string: *mut TChar, size: uint32) -> tresult {
        let room = size as usize / size_of::<TChar>();
        if string.is_null() || room == 0 {
            return kInvalidArgument;
        }
        let get = |v: &Value| {
            let Value::Text(t) = v else { return false };
            let n = t.len().min(room - 1);
            // SAFETY: room for `room` characters.
            unsafe {
                std::ptr::copy_nonoverlapping(t.as_ptr(), string, n);
                *string.add(n) = 0;
            }
            true
        };
        unsafe { self.get(id, get) }
    }

    unsafe fn setBinary(&self, id: AttrID, data: *const c_void, size: uint32) -> tresult {
        if data.is_null() && size > 0 {
            return kInvalidArgument;
        }
        let bytes = if size == 0 {
            Box::default()
        } else {
            // SAFETY: `size` bytes, as said.
            unsafe { std::slice::from_raw_parts(data as *const u8, size as usize) }.into()
        };
        unsafe { self.set(id, Value::Bytes(bytes)) }
    }

    unsafe fn getBinary(&self, id: AttrID, data: *mut *const c_void, size: *mut uint32) -> tresult {
        let get = |v: &Value| {
            let Value::Bytes(b) = v else { return false };
            let (Some(d), Some(s)) = (unsafe { data.as_mut() }, unsafe { size.as_mut() }) else { return false };
            (*d, *s) = (b.as_ptr() as *const c_void, b.len() as uint32);
            true
        };
        unsafe { self.get(id, get) }
    }
}

/// One parameter's values in a block. Used on the audio thread alone.
pub(crate) struct Queue {
    id: Cell<ParamID>,
    count: Cell<usize>,
    points: [Cell<(i32, f64)>; POINTS],
}

impl Class for Queue {
    type Interfaces = (IParamValueQueue,);
}

impl IParamValueQueueTrait for Queue {
    unsafe fn getParameterId(&self) -> ParamID {
        self.id.get()
    }

    unsafe fn getPointCount(&self) -> int32 {
        self.count.get() as int32
    }

    unsafe fn getPoint(&self, i: int32, at: *mut int32, v: *mut ParamValue) -> tresult {
        let (Some(at), Some(v)) = (unsafe { at.as_mut() }, unsafe { v.as_mut() }) else { return kInvalidArgument };
        if i < 0 || i as usize >= self.count.get() {
            return kResultFalse;
        }
        (*at, *v) = self.points[i as usize].get();
        kResultOk
    }

    unsafe fn addPoint(&self, at: int32, v: ParamValue, index: *mut int32) -> tresult {
        // when full, the last one is where it ends up
        let i = self.count.get().min(POINTS - 1);
        self.points[i].set((at, v));
        self.count.set(i + 1);
        if let Some(x) = unsafe { index.as_mut() } {
            *x = i as int32;
        }
        kResultOk
    }
}

/// The parameter changes that go with a block, or come out of it.
pub(crate) struct Changes {
    queues: Vec<ComWrapper<Queue>>,
    count: Cell<usize>,
}

impl Changes {
    /// Room for `most` parameters.
    pub fn new(most: usize) -> ComWrapper<Changes> {
        let queue =
            || Queue { id: Cell::new(0), count: Cell::new(0), points: std::array::from_fn(|_| Cell::new((0, 0.0))) };
        ComWrapper::new(Changes { queues: (0..most).map(|_| ComWrapper::new(queue())).collect(), count: Cell::new(0) })
    }

    pub fn clear(&self) {
        self.count.set(0);
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.count.get() == 0
    }

    fn queue(&self, id: ParamID) -> Option<(usize, &ComWrapper<Queue>)> {
        let n = self.count.get();
        if let Some(i) = self.queues[..n].iter().position(|q| q.id.get() == id) {
            return Some((i, &self.queues[i]));
        }
        let q = self.queues.get(n)?;
        q.id.set(id);
        q.count.set(0);
        self.count.set(n + 1);
        Some((n, q))
    }

    pub fn push(&self, id: ParamID, at: i32, v: f64) {
        if let Some((_, q)) = self.queue(id) {
            // SAFETY: no pointers are passed.
            unsafe { q.addPoint(at, v, std::ptr::null_mut()) };
        }
    }

    /// Where each parameter in it ends up.
    pub fn last(&self) -> impl Iterator<Item = Set> + '_ {
        let set = |q: &ComWrapper<Queue>| Some((q.id.get(), q.points[q.count.get().checked_sub(1)?].get().1));
        self.queues[..self.count.get()].iter().filter_map(set)
    }
}

impl Class for Changes {
    type Interfaces = (IParameterChanges,);
}

fn queue_ptr(q: &ComWrapper<Queue>) -> *mut IParamValueQueue {
    q.as_com_ref::<IParamValueQueue>().map_or(std::ptr::null_mut(), |r| r.as_ptr())
}

impl IParameterChangesTrait for Changes {
    unsafe fn getParameterCount(&self) -> int32 {
        self.count.get() as int32
    }

    unsafe fn getParameterData(&self, i: int32) -> *mut IParamValueQueue {
        let q = usize::try_from(i).ok().and_then(|i| self.queues[..self.count.get()].get(i));
        q.map_or(std::ptr::null_mut(), queue_ptr)
    }

    unsafe fn addParameterData(&self, id: *const ParamID, index: *mut int32) -> *mut IParamValueQueue {
        let Some((i, q)) = unsafe { id.as_ref() }.and_then(|id| self.queue(*id)) else { return std::ptr::null_mut() };
        if let Some(x) = unsafe { index.as_mut() } {
            *x = i as int32;
        }
        queue_ptr(q)
    }
}

/// The notes of a block. Used on the audio thread alone.
pub(crate) struct Events(UnsafeCell<Vec<Event>>);

impl Events {
    pub fn new(most: usize) -> ComWrapper<Events> {
        ComWrapper::new(Events(UnsafeCell::new(Vec::with_capacity(most))))
    }

    fn list(&self) -> &[Event] {
        // SAFETY: one thread, and no slice is held while it changes.
        unsafe { &*self.0.get() }
    }

    pub fn clear(&self) {
        // SAFETY: as above.
        unsafe { (*self.0.get()).clear() };
    }

    pub fn push(&self, e: Event) {
        // SAFETY: as above.
        let v = unsafe { &mut *self.0.get() };
        if v.len() < v.capacity() {
            v.push(e);
        }
    }
}

impl Class for Events {
    type Interfaces = (IEventList,);
}

impl IEventListTrait for Events {
    unsafe fn getEventCount(&self) -> int32 {
        self.list().len() as int32
    }

    unsafe fn getEvent(&self, i: int32, e: *mut Event) -> tresult {
        let (Some(out), Some(x)) = (unsafe { e.as_mut() }, usize::try_from(i).ok().and_then(|i| self.list().get(i)))
        else {
            return kInvalidArgument;
        };
        *out = *x;
        kResultOk
    }

    unsafe fn addEvent(&self, e: *mut Event) -> tresult {
        let Some(e) = (unsafe { e.as_ref() }) else { return kInvalidArgument };
        self.push(*e);
        kResultOk
    }
}

/// `i`'s pointer for a plugin that only borrows it, or null.
pub(crate) fn lend<C: Class, I: Interface>(o: &ComWrapper<C>) -> *mut I {
    o.as_com_ref::<I>().map_or(std::ptr::null_mut(), |r| r.as_ptr())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stream_reads_back_what_was_written_and_stops_at_its_end() {
        let s = Stream::new(&[]);
        let p = s.to_com_ptr::<IBStream>().unwrap();
        let mut data = *b"hello";
        let mut n = 0;
        unsafe {
            assert_eq!(p.write(data.as_mut_ptr() as *mut c_void, 5, &mut n), kResultOk);
            let mut at = 0;
            p.seek(1, 0, &mut at);
            assert_eq!((n, at), (5, 1));
            let mut back = [0u8; 8];
            p.read(back.as_mut_ptr() as *mut c_void, 8, &mut n);
            assert_eq!((n, &back[..4]), (4, &b"ello"[..]));
            p.read(back.as_mut_ptr() as *mut c_void, 8, &mut n);
            assert_eq!(n, 0);
            p.seek(100, 2, &mut at);
            assert_eq!(at, 5);
            p.seek(-100, 1, &mut at);
            assert_eq!(at, 0);
        }
    }

    #[test]
    fn a_message_carries_its_attributes() {
        let host = ComWrapper::new(HostSide::new());
        let app = host.to_com_ptr::<IHostApplication>().unwrap();
        unsafe {
            let (mut cid, mut iid) = (IMessage_iid, IMessage_iid);
            let mut p = std::ptr::null_mut();
            assert_eq!(app.createInstance(&mut cid, &mut iid, &mut p), kResultOk);
            let m = ComPtr::from_raw(p as *mut IMessage).unwrap();
            m.setMessageID(c"hi".as_ptr());
            assert_eq!(CStr::from_ptr(m.getMessageID()), c"hi");
            let a = ComRef::from_raw(m.getAttributes()).unwrap();
            assert_eq!(a.setInt(c"n".as_ptr(), 7), kResultOk);
            let mut n = 0;
            assert_eq!(a.getInt(c"n".as_ptr(), &mut n), kResultOk);
            assert_eq!(n, 7);
            let mut f = 0.0;
            assert_ne!(a.getFloat(c"n".as_ptr(), &mut f), kResultOk);
            let text = [104, 105, 0];
            a.setString(c"t".as_ptr(), text.as_ptr());
            let mut out = [9; 2];
            assert_eq!(a.getString(c"t".as_ptr(), out.as_mut_ptr(), 4), kResultOk);
            assert_eq!(out, [104, 0]);
        }
    }

    #[test]
    fn changes_keep_one_list_per_parameter() {
        let c = Changes::new(2);
        c.push(5, 0, 0.1);
        c.push(9, 0, 0.2);
        c.push(5, 8, 0.3);
        c.push(7, 0, 0.9);
        assert_eq!(c.last().collect::<Vec<_>>(), [(5, 0.3), (9, 0.2)], "no room for a third");
        for k in 0..40 {
            c.push(9, k, k as f64);
        }
        assert_eq!(c.last().nth(1), Some((9, 39.0)));
        c.clear();
        assert!(c.is_empty());
    }
}
