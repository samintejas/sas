//! Waiting for a number in shared memory to change, across processes,
//! without spinning a core away: the engine and a host hand each block over
//! this way.
//!
//! Linux has the futex for it. Windows gets a pair of named events next to
//! the region. Elsewhere the waiter naps in short steps.

use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// How long a waiter spins before it sleeps: most plugins answer within it.
const SPIN: Duration = Duration::from_micros(30);

/// One direction of waking: from the engine to a host, or back.
pub struct Bell {
    #[cfg(windows)]
    event: windows_sys::Win32::Foundation::HANDLE,
    #[cfg(not(windows))]
    _none: (),
}

// SAFETY: a Windows event handle may be used from any thread.
unsafe impl Send for Bell {}
unsafe impl Sync for Bell {}

impl Bell {
    /// The bell both processes know as `name`.
    #[cfg(windows)]
    pub fn new(name: &str) -> std::io::Result<Bell> {
        let wide: Vec<u16> = format!("Local\\{name}").encode_utf16().chain([0]).collect();
        // SAFETY: a nul-terminated name; opens the event if it exists.
        let event =
            unsafe { windows_sys::Win32::System::Threading::CreateEventW(std::ptr::null(), 0, 0, wide.as_ptr()) };
        if event.is_null() { Err(std::io::Error::last_os_error()) } else { Ok(Bell { event }) }
    }

    /// The bell both processes know as `name`.
    #[cfg(not(windows))]
    pub fn new(_name: &str) -> std::io::Result<Bell> {
        Ok(Bell { _none: () })
    }

    /// Wakes whoever waits on `n`, which was just changed.
    pub fn ring(&self, n: &AtomicU32) {
        #[cfg(target_os = "linux")]
        // SAFETY: `n` is a live, aligned u32; waking touches nothing else.
        unsafe {
            libc::syscall(libc::SYS_futex, n.as_ptr(), libc::FUTEX_WAKE, i32::MAX);
        }
        #[cfg(windows)]
        // SAFETY: our own event.
        unsafe {
            windows_sys::Win32::System::Threading::SetEvent(self.event);
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        let _ = n;
    }

    /// Waits until `n` is no longer `old`, or `most` has gone by. Returns
    /// whether it changed.
    pub fn wait(&self, n: &AtomicU32, old: u32, most: Duration) -> bool {
        let start = Instant::now();
        loop {
            for _ in 0..32 {
                if n.load(Ordering::Acquire) != old {
                    return true;
                }
                std::hint::spin_loop();
            }
            let gone = start.elapsed();
            if gone >= most {
                return false;
            }
            if gone >= SPIN {
                self.sleep(n, old, most - gone);
            }
        }
    }

    /// Sleeps until woken, or for up to `most`; may wake for nothing.
    #[cfg(target_os = "linux")]
    fn sleep(&self, n: &AtomicU32, old: u32, most: Duration) {
        let t = libc::timespec { tv_sec: most.as_secs() as _, tv_nsec: most.subsec_nanos() as _ };
        // SAFETY: `n` is a live, aligned u32 and `t` a valid timeout.
        unsafe {
            libc::syscall(libc::SYS_futex, n.as_ptr(), libc::FUTEX_WAIT, old, &t as *const libc::timespec);
        }
    }

    #[cfg(windows)]
    fn sleep(&self, _n: &AtomicU32, _old: u32, most: Duration) {
        let ms = most.as_millis().clamp(1, 1000) as u32;
        // SAFETY: our own event.
        unsafe {
            windows_sys::Win32::System::Threading::WaitForSingleObject(self.event, ms);
        }
    }

    #[cfg(not(any(target_os = "linux", windows)))]
    fn sleep(&self, _n: &AtomicU32, _old: u32, most: Duration) {
        std::thread::sleep(most.min(Duration::from_micros(100)));
    }
}

#[cfg(windows)]
impl Drop for Bell {
    fn drop(&mut self) {
        // SAFETY: our own event, not used again.
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.event);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_waiter_wakes_when_the_number_changes_and_gives_up_in_time() {
        let n = std::sync::Arc::new(AtomicU32::new(0));
        let name = format!("sat-bell-test-{}", std::process::id());
        let bell = std::sync::Arc::new(Bell::new(&name).unwrap());
        assert!(!bell.wait(&n, 0, Duration::from_millis(5)));
        let (m, b) = (n.clone(), bell.clone());
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            m.store(1, Ordering::Release);
            b.ring(&m);
        });
        let start = Instant::now();
        assert!(bell.wait(&n, 0, Duration::from_secs(5)));
        assert!(start.elapsed() < Duration::from_secs(1));
        t.join().unwrap();
    }
}
