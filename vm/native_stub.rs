//! Stand-in for the Linux-only `native` module (ELF linker, bionic, NDK glue)
//! on Windows and macOS. The desktop/webview engine does not need the Android
//! NDK or the ELF dynamic linker there, so these are honest no-ops and a
//! pure-Rust MUTF-8 encoder. On Linux the real `native` module is used instead.
//!
//! Referenced by the runtime: `native::mutf8`, `native::gil::is_vm_thread`,
//! `native::bionic_abi::release_flocks`, and the `Vm` methods
//! `ndk_main_thread`/`ndk_tick`/`surface_ready`/`native_activity_lifecycle`/
//! `native_touch`/`fd17_dispatch` (the last two replace `fd17`, which is
//! Linux-only because it uses `/proc/self/fd`).

use crate::{Outcome, Vm, VmError};

/// MUTF-8 (Java modified UTF-8) encoder: NUL as 0xC0 0x80, BMP as 1-3 bytes,
/// surrogates each as a separate 3-byte sequence (CESU-8), as bionic does.
pub(crate) fn mutf8(units: &[u16]) -> Vec<u8> {
    let mut v: Vec<u8> = Vec::with_capacity(units.len());
    for &u in units {
        if u == 0 {
            v.extend_from_slice(&[0xC0u8, 0x80]);
        } else if u < 0x80 {
            v.push(u as u8);
        } else if u < 0x800 {
            v.push(0xC0u8 | (u >> 6) as u8);
            v.push(0x80u8 | (u & 0x3F) as u8);
        } else {
            v.push(0xE0u8 | (u >> 12) as u8);
            v.push(0x80u8 | ((u >> 6) & 0x3F) as u8);
            v.push(0x80u8 | (u & 0x3F) as u8);
        }
    }
    v
}

pub mod gil {
    /// No Linux GIL on Windows/macOS; the VM driver is single here.
    pub fn is_vm_thread() -> bool {
        false
    }
    pub fn enter() -> Guard {
        Guard
    }
    pub struct Guard;
    impl Guard {
        pub fn new() -> Guard {
            Guard
        }
    }
    impl std::ops::Deref for Guard {
        type Target = Guard;
        fn deref(&self) -> &Guard {
            self
        }
    }
    pub fn set_identity(_id: Option<u64>) {}
    pub fn identity() -> Option<u64> {
        None
    }
    pub fn owner_for(_start: usize) -> Option<u64> {
        None
    }
    pub fn inherit(_id: Option<u64>) {}
    pub fn set_displaced(_key: u32) -> u32 {
        0
    }
    pub fn is_guest() -> bool {
        false
    }
    pub fn back_in_jni() {}
    pub fn set_guest() {}
    pub fn set_detached(_on: bool) {}
    pub fn release_all() -> usize {
        0
    }
    pub fn reacquire(_depth: usize) {}
    pub fn safepoint() {}
    pub fn idle_sleep(_d: std::time::Duration) {}
    pub fn unlocked<R>(f: impl FnOnce() -> R) -> R {
        f()
    }
    pub fn baton_release() {}
    pub fn baton_acquire() {}
}

pub mod bionic_abi {
    /// No flock tracking outside Linux; nothing to release.
    pub fn release_flocks() -> usize {
        0
    }
}

impl Vm {
    pub(crate) fn ndk_main_thread(&self) {}
    pub(crate) fn ndk_tick(&mut self) -> bool {
        false
    }
    pub(crate) fn surface_ready(&mut self, _holder: u32) -> bool {
        true
    }
    pub(crate) fn native_activity_lifecycle(
        &mut self,
        _act: u32,
        _method: &str,
    ) -> Result<(), VmError> {
        Ok(())
    }
    pub(crate) fn native_touch(&mut self, _phase: u8, _x: i32, _y: i32) -> bool {
        false
    }
    pub(crate) fn fd17_dispatch(
        &mut self,
        _declaring: &str,
        _args: &[u32],
        _sig: &str,
        _name: &str,
    ) -> Option<Result<Outcome, VmError>> {
        None
    }
}