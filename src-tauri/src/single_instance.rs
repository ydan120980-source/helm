#![cfg(windows)]

use std::{
    ffi::{c_void, OsStr},
    os::windows::ffi::OsStrExt,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Mutex,
    },
    thread::{self, JoinHandle},
};
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0},
        System::Threading::{
            CreateEventW, OpenEventW, SetEvent, WaitForMultipleObjects, EVENT_MODIFY_STATE,
            INFINITE,
        },
    },
};

pub const WAKE_EVENT: &str = "Local\\QuotaDock.SingleInstance.Wake.v1\0";

fn to_wide(name: &str) -> Vec<u16> {
    let trimmed = name.trim_end_matches('\0');
    OsStr::new(trimmed)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

pub fn signal(name: &str) -> bool {
    let wide = to_wide(name);
    let Ok(handle) = (unsafe { OpenEventW(EVENT_MODIFY_STATE, false, PCWSTR(wide.as_ptr())) })
    else {
        return false;
    };
    let signaled = unsafe { SetEvent(handle) }.is_ok();
    unsafe {
        let _ = CloseHandle(handle);
    }
    signaled
}

pub struct Listener {
    stop_handle: AtomicUsize,
    stopped: AtomicBool,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl Listener {
    pub fn empty() -> Self {
        Self {
            stop_handle: AtomicUsize::new(0),
            stopped: AtomicBool::new(true),
            thread: Mutex::new(None),
        }
    }

    pub fn start(name: &str, on_wake: impl Fn() + Send + 'static) -> Self {
        let wide = to_wide(name);
        let Ok(wake) = (unsafe { CreateEventW(None, false, false, PCWSTR(wide.as_ptr())) }) else {
            return Self::empty();
        };
        let Ok(stop) = (unsafe { CreateEventW(None, true, false, PCWSTR::null()) }) else {
            unsafe {
                let _ = CloseHandle(wake);
            }
            return Self::empty();
        };
        let wake_raw = wake.0 as usize;
        let stop_raw = stop.0 as usize;
        let Ok(handle) = thread::Builder::new()
            .name("single-instance-wake".to_owned())
            .spawn(move || {
                let wake = HANDLE(wake_raw as *mut c_void);
                let stop = HANDLE(stop_raw as *mut c_void);
                loop {
                    let wait = unsafe { WaitForMultipleObjects(&[wake, stop], false, INFINITE) };
                    if wait == WAIT_OBJECT_0 {
                        on_wake();
                    } else {
                        break;
                    }
                }
                unsafe {
                    let _ = CloseHandle(wake);
                }
            })
        else {
            unsafe {
                let _ = CloseHandle(wake);
                let _ = CloseHandle(stop);
            }
            return Self::empty();
        };
        Self {
            stop_handle: AtomicUsize::new(stop_raw),
            stopped: AtomicBool::new(false),
            thread: Mutex::new(Some(handle)),
        }
    }

    pub fn close(&self) {
        if self.stopped.swap(true, Ordering::AcqRel) {
            return;
        }
        let thread = self.thread.lock().ok().and_then(|mut slot| slot.take());
        let raw = self.stop_handle.load(Ordering::Acquire);
        if raw != 0 {
            unsafe {
                let _ = SetEvent(HANDLE(raw as *mut c_void));
            }
        }
        if let Some(handle) = thread {
            let _ = handle.join();
        }
        let raw = self.stop_handle.swap(0, Ordering::AcqRel);
        if raw != 0 {
            unsafe {
                let _ = CloseHandle(HANDLE(raw as *mut c_void));
            }
        }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        sync::Arc,
        time::{Duration, Instant},
    };

    #[test]
    fn single_instance_event_wakes_listener_and_stops_cleanly() {
        let name = format!("Local\\QuotaDock.Test.Wake.{}\0", std::process::id());
        let hits = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&hits);
        let listener = Listener::start(&name, move || {
            counter.fetch_add(1, Ordering::AcqRel);
        });
        assert!(signal(&name));
        let deadline = Instant::now() + Duration::from_secs(2);
        while hits.load(Ordering::Acquire) < 1 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(hits.load(Ordering::Acquire), 1);
        listener.close();
        listener.close();
        assert!(!signal(&name));
    }
}
