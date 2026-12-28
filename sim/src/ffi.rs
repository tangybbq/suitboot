// SPDX-License-Identifier: Apache-2.0

//! The boundary with C, and the only unsafe code.
//!
//! The declarations here are written by hand. The tests at the end, together
//! with `c/check.c`, check that they match the headers.
//!
//! A panic cannot unwind through C, so nothing that C calls may panic. The
//! simulated flash is set to record violations, and mistakes that C makes at
//! this boundary are recorded in the [`Context`]. Both are raised once C has
//! returned.

#![allow(unsafe_code)]

pub mod internals;
mod psa;

use std::cell::Cell;
use std::ffi::c_void;
use std::ptr;

#[cfg(feature = "rollback-counter")]
use suitboot::counter::SecurityCounter;
use suitboot::flash::{Error, Flash};
use suitboot::hash::{PAGE_HASH_SIZE, PageHash};
use suitboot::layout::Slot;
use suitboot::swap::Direction;
use suitboot::table::Sizes;

use crate::config::Slots;
use crate::implementation::{Implementation, Trailer, Trailers};
use crate::trust::{Start, TrustAnchor};

pub use psa::{CryptoFailure, crypto_has_failed, with_crypto_failure};

/// The declarations from the C headers, with the same names.
#[allow(non_camel_case_types)]
mod c {
    use std::ffi::{c_uint, c_void};
    use std::ptr;

    /// `enum sb_error`. This is not a Rust enum, as C could return a value
    /// that is not in it.
    pub type sb_error = c_uint;

    /// `enum sb_direction`.
    pub type sb_direction = c_uint;

    #[repr(C)]
    pub struct sb_flash {
        pub context: *mut c_void,
        pub size: unsafe extern "C" fn(*mut c_void) -> u32,
        pub erase_size: unsafe extern "C" fn(*mut c_void) -> u32,
        pub write_size: unsafe extern "C" fn(*mut c_void) -> u32,
        pub erased_value: unsafe extern "C" fn(*mut c_void, *mut u8) -> bool,
        pub has_ecc: unsafe extern "C" fn(*mut c_void) -> bool,
        pub can_read_erased: unsafe extern "C" fn(*mut c_void) -> bool,
        pub read: unsafe extern "C" fn(*mut c_void, u32, *mut u8, usize) -> sb_error,
        pub read_unstable: unsafe extern "C" fn(*mut c_void, u32, *mut u8, usize) -> sb_error,
        /// This can be null.
        pub looks_erased:
            Option<unsafe extern "C" fn(*mut c_void, u32, u32, *mut bool) -> sb_error>,
        pub write: unsafe extern "C" fn(*mut c_void, u32, *const u8, usize) -> sb_error,
        pub erase: unsafe extern "C" fn(*mut c_void, u32, u32) -> sb_error,
    }

    #[repr(C)]
    #[derive(Default)]
    pub struct sb_slot {
        pub device: usize,
        pub offset: u32,
        pub size: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    pub struct sb_layout {
        pub primary: sb_slot,
        pub upgrade: sb_slot,
        pub page_size: u32,
        pub primary_write_size: u32,
        pub upgrade_write_size: u32,
        pub upgrade_needs_erase: bool,
    }

    #[repr(C)]
    #[derive(Default)]
    pub struct sb_trailer {
        pub pages: u32,
        pub image_end: u32,
        pub shared: bool,
    }

    #[repr(C)]
    #[derive(Default)]
    pub struct sb_table_space {
        pub offset: u32,
        pub size: u32,
        pub own_pages: bool,
    }

    #[repr(C)]
    #[derive(Default)]
    pub struct sb_trailers {
        pub primary: sb_trailer,
        pub upgrade: sb_trailer,
        pub largest_count: u32,
        pub table: sb_table_space,
    }

    /// Its contents belong to PSA, and depend on how that is configured. So
    /// this only has room for it, and C checks that there is enough.
    #[repr(C, align(16))]
    pub struct sb_hasher {
        room: [u8; 512],
    }

    impl Default for sb_hasher {
        fn default() -> Self {
            sb_hasher { room: [0; 512] }
        }
    }

    /// The part of `struct sb_digest` that is a union has only one member.
    #[cfg(any(
        feature = "front-end-test",
        feature = "front-end-mcuboot",
        feature = "front-end-suit"
    ))]
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct sb_digest {
        pub function: c_uint,
        pub sha256: [u8; 32],
    }

    #[cfg(feature = "front-end-test")]
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct sb_trust_anchor {
        pub digest: sb_digest,
        pub size: u32,
        pub start: u32,
        pub counter: u64,
        pub counter_error: sb_error,
    }

    /// The same goes for the union in this.
    #[cfg(all(
        any(feature = "front-end-mcuboot", feature = "front-end-suit"),
        not(feature = "front-end-test")
    ))]
    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct sb_public_key {
        pub algorithm: c_uint,
        pub ecdsa_p256: [u8; 65],
    }

    #[cfg(all(feature = "front-end-mcuboot", not(feature = "front-end-test")))]
    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct sb_trust_anchor {
        pub key: sb_public_key,
        pub hash: sb_digest,
    }

    #[cfg(all(
        feature = "front-end-suit",
        not(any(feature = "front-end-test", feature = "front-end-mcuboot"))
    ))]
    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct sb_trust_anchor {
        pub key: sb_public_key,
        pub key_id: sb_digest,
        pub header_size: u32,
    }

    /// Without an image format, C never defines this.
    #[cfg(not(any(
        feature = "front-end-test",
        feature = "front-end-mcuboot",
        feature = "front-end-suit"
    )))]
    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct sb_trust_anchor {
        pub unused: u8,
    }

    #[repr(C)]
    #[derive(Default)]
    pub struct sb_start {
        pub device: usize,
        pub offset: u32,
    }

    #[cfg(feature = "rollback-counter")]
    #[repr(C)]
    pub struct sb_security_counter {
        pub context: *mut c_void,
        pub read: unsafe extern "C" fn(*mut c_void, *mut u64) -> sb_error,
        pub raise: unsafe extern "C" fn(*mut c_void, u64) -> sb_error,
        pub highest: unsafe extern "C" fn(*mut c_void) -> u64,
    }

    #[repr(C)]
    pub struct sb_buffer {
        pub data: *mut u8,
        pub len: usize,
        pub used: usize,
        pub piece: usize,
    }

    impl Default for sb_buffer {
        fn default() -> Self {
            sb_buffer {
                data: ptr::null_mut(),
                len: 0,
                used: 0,
                piece: 0,
            }
        }
    }

    #[repr(C)]
    #[derive(Default)]
    pub struct sb_pages {
        pub primary: sb_slot,
        pub upgrade: sb_slot,
        pub page_size: u32,
        pub largest_count: u32,
        pub last_len: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct sb_sizes {
        pub old_image: u32,
        pub new_image: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    pub struct sb_table {
        pub pages: sb_pages,
        pub offset: u32,
        pub sizes: sb_sizes,
    }

    // Repeat any change here in c/check.c, which checks it.
    unsafe extern "C" {
        pub fn sb_flash_size(flash: *const sb_flash) -> u32;
        pub fn sb_flash_erase_size(flash: *const sb_flash) -> u32;
        pub fn sb_flash_write_size(flash: *const sb_flash) -> u32;
        pub fn sb_flash_erased_value(flash: *const sb_flash, value: *mut u8) -> bool;
        pub fn sb_flash_has_ecc(flash: *const sb_flash) -> bool;
        pub fn sb_flash_can_read_erased(flash: *const sb_flash) -> bool;
        pub fn sb_flash_read(
            flash: *const sb_flash,
            offset: u32,
            buf: *mut u8,
            len: usize,
        ) -> sb_error;
        pub fn sb_flash_read_unstable(
            flash: *const sb_flash,
            offset: u32,
            buf: *mut u8,
            len: usize,
        ) -> sb_error;
        pub fn sb_flash_looks_erased(
            flash: *const sb_flash,
            offset: u32,
            len: u32,
            erased: *mut bool,
        ) -> sb_error;
        pub fn sb_flash_write(
            flash: *mut sb_flash,
            offset: u32,
            data: *const u8,
            len: usize,
        ) -> sb_error;
        pub fn sb_flash_erase(flash: *mut sb_flash, offset: u32, len: u32) -> sb_error;
        pub fn sb_slot_init(slot: *mut sb_slot, device: usize, offset: u32, size: u32);
        pub fn sb_slot_deinit(slot: *mut sb_slot);
        pub fn sb_layout_init(
            layout: *mut sb_layout,
            devices: *const sb_flash,
            count: usize,
            primary: *const sb_slot,
            upgrade: *const sb_slot,
        ) -> sb_error;
        pub fn sb_layout_deinit(layout: *mut sb_layout);
        pub fn sb_trailers_init(trailers: *mut sb_trailers, layout: *const sb_layout) -> sb_error;
        pub fn sb_trailers_deinit(trailers: *mut sb_trailers);
        pub fn sb_trailers_primary(trailers: *const sb_trailers) -> *const sb_trailer;
        pub fn sb_trailers_upgrade(trailers: *const sb_trailers) -> *const sb_trailer;
        pub fn sb_trailer_pages(trailer: *const sb_trailer) -> u32;
        pub fn sb_trailer_image_end(trailer: *const sb_trailer, end: *mut u32) -> bool;
        pub fn sb_hasher_init(hasher: *mut sb_hasher) -> sb_error;
        pub fn sb_hasher_deinit(hasher: *mut sb_hasher);
        pub fn sb_hasher_update(hasher: *mut sb_hasher, data: *const u8, len: usize) -> sb_error;
        pub fn sb_hasher_finish(hasher: *mut sb_hasher, hash: *mut u8) -> sb_error;
        pub fn sb_page_hash_equals(hash: *const u8, other: *const u8) -> bool;
        pub fn sb_buffer_minimum_size(layout: *const sb_layout) -> u32;
        pub fn sb_buffer_init(
            buffer: *mut sb_buffer,
            layout: *const sb_layout,
            data: *mut u8,
            len: usize,
        ) -> sb_error;
        pub fn sb_buffer_deinit(buffer: *mut sb_buffer);
        pub fn sb_table_open(
            table: *mut sb_table,
            devices: *const sb_flash,
            layout: *const sb_layout,
            buffer: *mut sb_buffer,
        ) -> sb_error;
        pub fn sb_table_deinit(table: *mut sb_table);
        pub fn sb_table_sizes(table: *const sb_table) -> *const sb_sizes;
        pub fn sb_table_write(
            devices: *mut sb_flash,
            layout: *const sb_layout,
            sizes: *const sb_sizes,
            buffer: *mut sb_buffer,
        ) -> sb_error;
        pub fn sb_swap(
            devices: *mut sb_flash,
            table: *const sb_table,
            direction: sb_direction,
            buffer: *mut sb_buffer,
        ) -> sb_error;
        #[cfg(feature = "rollback-counter")]
        pub fn sb_boot_with_counter(
            devices: *mut sb_flash,
            layout: *const sb_layout,
            anchors: *const sb_trust_anchor,
            count: usize,
            counter: *mut sb_security_counter,
            buffer: *mut sb_buffer,
            start: *mut sb_start,
            counter_error: *mut sb_error,
        ) -> sb_error;
        #[cfg(not(feature = "rollback-counter"))]
        pub fn sb_boot(
            devices: *mut sb_flash,
            layout: *const sb_layout,
            anchors: *const sb_trust_anchor,
            count: usize,
            buffer: *mut sb_buffer,
            start: *mut sb_start,
        ) -> sb_error;
        pub fn sb_start_device(start: *const sb_start) -> usize;
        pub fn sb_start_offset(start: *const sb_start) -> u32;
        #[cfg(feature = "front-end-test")]
        pub fn sb_digest_init_sha256(digest: *mut sb_digest, bytes: *const u8);
        #[cfg(feature = "front-end-test")]
        pub fn sb_trust_anchor_init(
            anchor: *mut sb_trust_anchor,
            digest: *const sb_digest,
            size: u32,
            start: u32,
        );
        #[cfg(feature = "front-end-test")]
        pub fn sb_trust_anchor_with_counter(
            anchor: *const sb_trust_anchor,
            counter: u64,
        ) -> sb_trust_anchor;
        #[cfg(feature = "front-end-test")]
        pub fn sb_trust_anchor_with_failing_counter(
            anchor: *const sb_trust_anchor,
            error: sb_error,
        ) -> sb_trust_anchor;
        #[cfg(all(feature = "front-end-mcuboot", not(feature = "front-end-test")))]
        pub fn sb_trust_anchor_from_spki(
            anchor: *mut sb_trust_anchor,
            der: *const u8,
            len: usize,
            valid: *mut bool,
        ) -> sb_error;
        #[cfg(all(
            feature = "front-end-suit",
            not(any(feature = "front-end-test", feature = "front-end-mcuboot"))
        ))]
        pub fn sb_trust_anchor_from_spki(
            anchor: *mut sb_trust_anchor,
            der: *const u8,
            len: usize,
            header_size: u32,
            valid: *mut bool,
        ) -> sb_error;
        #[cfg(all(
            any(feature = "front-end-mcuboot", feature = "front-end-suit"),
            not(feature = "front-end-test")
        ))]
        pub fn sb_trust_anchor_deinit(anchor: *mut sb_trust_anchor);
        pub fn sb_clean_up(
            devices: *mut sb_flash,
            layout: *const sb_layout,
            buffer: *mut sb_buffer,
        ) -> sb_error;
        pub fn sb_request(
            devices: *mut sb_flash,
            layout: *const sb_layout,
            buffer: *mut sb_buffer,
        ) -> sb_error;
        pub fn sb_confirm(
            devices: *mut sb_flash,
            layout: *const sb_layout,
            buffer: *mut sb_buffer,
        ) -> sb_error;
    }
}

const OK: c::sb_error = 0;

/// Every error, in the order of the values in C.
const ERRORS: [Error; 20] = [
    Error::PowerLoss,
    Error::Ecc,
    Error::Device,
    Error::UnknownDevice,
    Error::SlotAlignment,
    Error::SlotBounds,
    Error::EraseSizeMismatch,
    Error::SlotOverlap,
    Error::SlotTooSmall,
    Error::BufferTooSmall,
    Error::ImageSize,
    Error::NotErased,
    Error::InvalidTable,
    Error::PageMismatch,
    Error::UpgradeInProgress,
    Error::NotAuthenticated,
    Error::CommandRefused,
    Error::ImageBounds,
    Error::Crypto,
    Error::TooOld,
];

/// The value in C for an error. A new variant does not compile until it is
/// added here, and it then has to be added to [`ERRORS`] as well.
fn error_to_c(error: Error) -> c::sb_error {
    match error {
        Error::PowerLoss => 1,
        Error::Ecc => 2,
        Error::Device => 3,
        Error::UnknownDevice => 4,
        Error::SlotAlignment => 5,
        Error::SlotBounds => 6,
        Error::EraseSizeMismatch => 7,
        Error::SlotOverlap => 8,
        Error::SlotTooSmall => 9,
        Error::BufferTooSmall => 10,
        Error::ImageSize => 11,
        Error::NotErased => 12,
        Error::InvalidTable => 13,
        Error::PageMismatch => 14,
        Error::UpgradeInProgress => 15,
        Error::NotAuthenticated => 16,
        Error::CommandRefused => 17,
        Error::ImageBounds => 18,
        Error::Crypto => 19,
        Error::TooOld => 20,
    }
}

fn result_to_c(result: Result<(), Error>) -> c::sb_error {
    result.map_or_else(error_to_c, |()| OK)
}

/// Convert what C returned. This may panic, so it is only for use once C has
/// returned.
fn result_from_c(value: c::sb_error) -> Result<(), Error> {
    if value == OK {
        return Ok(());
    }
    let error = ERRORS.into_iter().find(|&error| error_to_c(error) == value);
    Err(error.unwrap_or_else(|| panic!("C returned {value}, which is not a known error")))
}

fn direction_to_c(direction: Direction) -> c::sb_direction {
    match direction {
        Direction::Install => 0,
        Direction::Revert => 1,
    }
}

/// What the context pointer of a `struct sb_flash` refers to.
struct Context<'a> {
    flash: &'a mut dyn Flash,
    /// The first mistake that C made in calling this device.
    fault: Option<String>,
}

impl Context<'_> {
    /// Check that C may still change the flash, and record it if not. Once a call
    /// to PSA has failed, it may only read.
    fn check_change(&mut self, call: &str) -> Result<(), Error> {
        if !psa::has_failed_in_call() {
            return Ok(());
        }
        self.fault
            .get_or_insert_with(|| format!("C called {call} after PSA failed"));
        Err(Error::Device)
    }

    /// Check memory that C passed, and record it if it is wrong.
    fn check_buffer(&mut self, call: &str, buf: *const u8, len: usize) -> Result<(), Error> {
        let (start, end) = BUFFER.get();
        let problem = if buf.is_null() && len != 0 {
            "a null pointer"
        } else if len > self.flash.size() as usize {
            // No call that is valid can be this long, and believing it could
            // go outside the real buffer.
            "a length greater than the device"
        } else if (start..end).contains(&buf.addr()) && len > end - buf.addr() {
            "a length past the end of the buffer"
        } else {
            return Ok(());
        };
        self.fault
            .get_or_insert_with(|| format!("C passed {problem} to {call} (length {len})"));
        Err(Error::Device)
    }

    /// Read into a buffer from C, with either of the read operations.
    ///
    /// # Safety
    ///
    /// Unless it is null, `buf` must be valid for writing `len` bytes.
    unsafe fn read(
        &mut self,
        call: &str,
        buf: *mut u8,
        len: usize,
        read: impl FnOnce(&dyn Flash, &mut [u8]) -> Result<(), Error>,
    ) -> Result<(), Error> {
        self.check_buffer(call, buf, len)?;
        // The buffer may be uninitialized, so there cannot be a reference to
        // it.
        let mut data = vec![0; len];
        read(self.flash, &mut data)?;
        if len != 0 {
            // SAFETY: the caller promises that `buf` is valid, and it is not
            // null. It cannot overlap a new allocation.
            unsafe { ptr::copy_nonoverlapping(data.as_ptr(), buf, len) };
        }
        Ok(())
    }
}

/// Use the context that C passed to a callback.
///
/// # Safety
///
/// `context` must be the one from the `struct sb_flash` that the callback
/// belongs to, and [`with_devices`] must not have returned yet.
unsafe fn with_context<R>(context: *mut c_void, call: impl FnOnce(&mut Context<'_>) -> R) -> R {
    if context.is_null() {
        // There is nowhere to record this, and it cannot panic.
        eprintln!("sim: C passed a null context to a flash callback");
        std::process::abort();
    }
    // SAFETY: the pointer came from a `Context` in `with_devices`, which is
    // still there. Nothing else is using it, as C is running and callbacks
    // do not call each other.
    call(unsafe { &mut *context.cast::<Context<'_>>() })
}

// The callbacks. They all have the same requirements.
//
// SAFETY: C passes the context of the device that the callback belongs to,
// as `with_context` needs, and a buffer that is valid for the length it
// gives. The simulated flash records violations instead of panicking.

unsafe extern "C" fn size(context: *mut c_void) -> u32 {
    unsafe { with_context(context, |context| context.flash.size()) }
}

unsafe extern "C" fn erase_size(context: *mut c_void) -> u32 {
    unsafe { with_context(context, |context| context.flash.erase_size()) }
}

unsafe extern "C" fn write_size(context: *mut c_void) -> u32 {
    unsafe { with_context(context, |context| context.flash.write_size()) }
}

unsafe extern "C" fn erased_value(context: *mut c_void, value: *mut u8) -> bool {
    let call = |context: &mut Context<'_>| {
        if context.check_buffer("erased_value", value, 1).is_err() {
            return false;
        }
        let Some(erased) = context.flash.erased_value() else {
            return false;
        };
        unsafe { value.write(erased) };
        true
    };
    unsafe { with_context(context, call) }
}

unsafe extern "C" fn has_ecc(context: *mut c_void) -> bool {
    unsafe { with_context(context, |context| context.flash.has_ecc()) }
}

unsafe extern "C" fn can_read_erased(context: *mut c_void) -> bool {
    unsafe { with_context(context, |context| context.flash.can_read_erased()) }
}

unsafe extern "C" fn read(
    context: *mut c_void,
    offset: u32,
    buf: *mut u8,
    len: usize,
) -> c::sb_error {
    let call = |context: &mut Context<'_>| unsafe {
        context.read("read", buf, len, |flash, data| flash.read(offset, data))
    };
    result_to_c(unsafe { with_context(context, call) })
}

unsafe extern "C" fn read_unstable(
    context: *mut c_void,
    offset: u32,
    buf: *mut u8,
    len: usize,
) -> c::sb_error {
    let call = |context: &mut Context<'_>| unsafe {
        context.read("read_unstable", buf, len, |flash, data| {
            flash.read_unstable(offset, data)
        })
    };
    result_to_c(unsafe { with_context(context, call) })
}

unsafe extern "C" fn looks_erased(
    context: *mut c_void,
    offset: u32,
    len: u32,
    erased: *mut bool,
) -> c::sb_error {
    let call = |context: &mut Context<'_>| {
        context.check_buffer("looks_erased", erased.cast(), 1)?;
        let found = context.flash.looks_erased(offset, len)?;
        unsafe { erased.write(found) };
        Ok(())
    };
    result_to_c(unsafe { with_context(context, call) })
}

unsafe extern "C" fn write(
    context: *mut c_void,
    offset: u32,
    data: *const u8,
    len: usize,
) -> c::sb_error {
    let call = |context: &mut Context<'_>| {
        context.check_change("write")?;
        context.check_buffer("write", data, len)?;
        let data = if len == 0 {
            &[]
        } else {
            unsafe { std::slice::from_raw_parts(data, len) }
        };
        context.flash.write(offset, data)
    };
    result_to_c(unsafe { with_context(context, call) })
}

unsafe extern "C" fn erase(context: *mut c_void, offset: u32, len: u32) -> c::sb_error {
    let call = |context: &mut Context<'_>| {
        context.check_change("erase")?;
        context.flash.erase(offset, len)
    };
    result_to_c(unsafe { with_context(context, call) })
}

/// What the context pointer of a `struct sb_security_counter` refers to.
#[cfg(feature = "rollback-counter")]
struct CounterContext<'a> {
    counter: &'a mut dyn SecurityCounter,
    /// The first mistake that C made in calling it.
    fault: Option<&'static str>,
}

/// Use the context that C passed to a callback of the counter.
///
/// # Safety
///
/// `context` must be the one from the `struct sb_security_counter` that the callback
/// belongs to, and [`with_counter`] must not have returned yet.
#[cfg(feature = "rollback-counter")]
unsafe fn with_counter_context<R>(
    context: *mut c_void,
    call: impl FnOnce(&mut CounterContext<'_>) -> R,
) -> R {
    if context.is_null() {
        // There is nowhere to record this, and it cannot panic.
        eprintln!("sim: C passed a null context to a callback of the counter");
        std::process::abort();
    }
    // SAFETY: as in `with_context`.
    call(unsafe { &mut *context.cast::<CounterContext<'_>>() })
}

// SAFETY, for the callbacks of the counter: C passes their context, and somewhere for the
// value.

#[cfg(feature = "rollback-counter")]
unsafe extern "C" fn read_counter(context: *mut c_void, value: *mut u64) -> c::sb_error {
    let call = |context: &mut CounterContext<'_>| {
        if value.is_null() {
            context.fault.get_or_insert("C read the counter to nowhere");
            return Err(Error::Device);
        }
        let found = context.counter.read()?;
        unsafe { value.write(found) };
        Ok(())
    };
    result_to_c(unsafe { with_counter_context(context, call) })
}

#[cfg(feature = "rollback-counter")]
unsafe extern "C" fn raise_counter(context: *mut c_void, value: u64) -> c::sb_error {
    let call = |context: &mut CounterContext<'_>| {
        if psa::has_failed_in_call() {
            (context.fault).get_or_insert("C raised the counter after PSA failed");
            return Err(Error::Device);
        }
        context.counter.raise(value)
    };
    result_to_c(unsafe { with_counter_context(context, call) })
}

#[cfg(feature = "rollback-counter")]
unsafe extern "C" fn highest_counter(context: *mut c_void) -> u64 {
    unsafe { with_counter_context(context, |context| context.counter.highest()) }
}

/// Give `call` the counter as C sees it. It is only valid until that returns.
///
/// # Panics
///
/// If C made a mistake in calling it, once `call` has returned.
#[cfg(feature = "rollback-counter")]
fn with_counter<R>(
    counter: &mut dyn SecurityCounter,
    call: impl FnOnce(*mut c::sb_security_counter) -> R,
) -> R {
    let mut context = CounterContext {
        counter,
        fault: None,
    };
    let mut value = c::sb_security_counter {
        context: ptr::from_mut(&mut context).cast(),
        read: read_counter,
        raise: raise_counter,
        highest: highest_counter,
    };
    let result = call(&mut value);
    if let Some(fault) = context.fault {
        panic!("{fault}");
    }
    result
}

/// Convert what C gave to start.
fn start_from_c(
    value: c::sb_error,
    start: &c::sb_start,
    counter_error: c::sb_error,
) -> Result<Start, Error> {
    // SAFETY: C always sets it.
    let start = unsafe {
        Start {
            device: c::sb_start_device(start),
            offset: c::sb_start_offset(start),
            counter_error: result_from_c(counter_error).err(),
        }
    };
    let result = result_from_c(value);
    if result.is_err() {
        // There is nothing here that could be started by mistake.
        assert_eq!((start.device, start.offset), (usize::MAX, u32::MAX));
        assert_eq!(start.counter_error, None);
    }
    result.map(|()| start)
}

/// Give `call` the devices as C sees them, as an array and its length. They
/// are only valid until it returns.
///
/// # Panics
///
/// If C passed something invalid to a callback, or left something open in PSA,
/// once `call` has returned.
fn with_devices<R>(
    devices: &mut [&mut dyn Flash],
    call: impl FnOnce(*mut c::sb_flash, usize) -> R,
) -> R {
    psa::start_call();
    let mut contexts: Vec<Context<'_>> = devices
        .iter_mut()
        .map(|flash| Context {
            flash: &mut **flash,
            fault: None,
        })
        .collect();
    let mut array: Vec<c::sb_flash> = contexts
        .iter_mut()
        .map(|context| c::sb_flash {
            context: ptr::from_mut(context).cast(),
            size,
            erase_size,
            write_size,
            erased_value,
            has_ecc,
            can_read_erased,
            read,
            read_unstable,
            looks_erased: Some(looks_erased),
            write,
            erase,
        })
        .collect();
    let result = call(array.as_mut_ptr(), array.len());
    if let Some(fault) = contexts.iter().find_map(|context| context.fault.as_ref()) {
        panic!("{fault}");
    }
    psa::check_call();
    result
}

#[cfg(feature = "front-end-test")]
impl TrustAnchor {
    /// Give C its own form of this.
    fn to_c(&self) -> c::sb_trust_anchor {
        let suitboot::digest::Digest::Sha256(bytes) = self.digest;
        let mut digest = c::sb_digest::default();
        // What was there before must not matter.
        let mut anchor = c::sb_trust_anchor {
            counter: u64::MAX,
            counter_error: error_to_c(Error::Device),
            ..Default::default()
        };
        // SAFETY: the pointers are to a digest of the right size, and to
        // somewhere for each result.
        unsafe {
            c::sb_digest_init_sha256(&mut digest, bytes.as_ptr());
            c::sb_trust_anchor_init(&mut anchor, &digest, self.size, self.start);
            // Otherwise this is what C says that it is.
            match self.counter {
                Ok(0) => (),
                Ok(counter) => anchor = c::sb_trust_anchor_with_counter(&anchor, counter),
                Err(error) => {
                    let error = error_to_c(error);
                    anchor = c::sb_trust_anchor_with_failing_counter(&anchor, error);
                }
            }
        }
        anchor
    }
}

#[cfg(all(
    any(feature = "front-end-mcuboot", feature = "front-end-suit"),
    not(feature = "front-end-test")
))]
impl TrustAnchor {
    /// Give C its own form of this. The key has to be valid.
    fn to_c(&self) -> c::sb_trust_anchor {
        // This is not part of what the caller does with C, so it does not fail
        // along with that.
        psa::without_failure(|| {
            internals::AnchorInC::new(self)
                .expect("PSA should not fail")
                .expect("the key should be valid")
                .anchor
        })
    }
}

#[cfg(not(any(
    feature = "front-end-test",
    feature = "front-end-mcuboot",
    feature = "front-end-suit"
)))]
impl TrustAnchor {
    fn to_c(&self) -> c::sb_trust_anchor {
        match *self {}
    }
}

thread_local! {
    /// The start and the end of the buffer that C was given, to check that it
    /// stays within that.
    static BUFFER: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
}

/// The implementation in C.
#[derive(Clone, Copy, Debug)]
pub struct CCode;

impl CCode {
    /// Validate the slots in C, and give `call` the devices and the layout.
    fn with_layout<R>(
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        call: impl FnOnce(*mut c::sb_flash, *const c::sb_layout) -> R,
    ) -> Result<R, Error> {
        let slot = |slot: Slot| {
            let mut value = c::sb_slot::default();
            // SAFETY: the pointer is to a slot.
            unsafe { c::sb_slot_init(&mut value, slot.device(), slot.offset(), slot.size()) };
            value
        };
        let mut primary = slot(slots.primary());
        let mut upgrade = slot(slots.upgrade());
        let result = with_devices(devices, |array, count| {
            let mut layout = c::sb_layout::default();
            // SAFETY: the array has `count` devices, and the other pointers
            // are to initialized slots, and to somewhere for the layout.
            result_from_c(unsafe {
                c::sb_layout_init(&mut layout, array, count, &primary, &upgrade)
            })?;
            let result = call(array, &layout);
            // SAFETY: the layout was initialized, and is not used again.
            unsafe { c::sb_layout_deinit(&mut layout) };
            Ok(result)
        });
        // SAFETY: both were initialized, and neither is used again.
        unsafe {
            c::sb_slot_deinit(&mut upgrade);
            c::sb_slot_deinit(&mut primary);
        }
        result
    }

    /// The same, with a buffer that uses `data`.
    fn with_buffer<R>(
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        data: &mut [u8],
        call: impl FnOnce(*mut c::sb_flash, *const c::sb_layout, *mut c::sb_buffer) -> R,
    ) -> Result<R, Error> {
        Self::with_layout(devices, slots, |array, layout| {
            let mut buffer = c::sb_buffer::default();
            // SAFETY: the layout is initialized, and the data is valid for its
            // own length. If this succeeds, so is the buffer, until it is no
            // longer used.
            unsafe {
                let error = c::sb_buffer_init(&mut buffer, layout, data.as_mut_ptr(), data.len());
                result_from_c(error)?;
                let addresses = data.as_ptr_range();
                BUFFER.set((addresses.start.addr(), addresses.end.addr()));
                let result = call(array, layout, &mut buffer);
                BUFFER.set((0, 0));
                c::sb_buffer_deinit(&mut buffer);
                Ok(result)
            }
        })?
    }

    /// The same, with the table that is in the upgrade slot.
    fn with_table<R>(
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        data: &mut [u8],
        call: impl FnOnce(*mut c::sb_flash, *const c::sb_table, *mut c::sb_buffer) -> R,
    ) -> Result<R, Error> {
        Self::with_buffer(devices, slots, data, |array, layout, buffer| {
            let mut table = c::sb_table::default();
            // SAFETY: the devices are those of the layout, which is
            // initialized, as is the buffer. If this succeeds, so is the
            // table, until it is no longer used.
            unsafe {
                result_from_c(c::sb_table_open(&mut table, array, layout, buffer))?;
                let result = call(array, &table, buffer);
                c::sb_table_deinit(&mut table);
                Ok(result)
            }
        })?
    }
}

impl Implementation for CCode {
    fn name(&self) -> &'static str {
        "C"
    }

    fn trailers(&self, devices: &mut [&mut dyn Flash], slots: &Slots) -> Result<Trailers, Error> {
        /// # Safety
        ///
        /// `trailer` must be from an initialized `sb_trailers`.
        unsafe fn convert(trailer: *const c::sb_trailer) -> Trailer {
            let mut end = 0;
            // SAFETY: the caller promises that `trailer` is valid.
            unsafe {
                Trailer {
                    pages: c::sb_trailer_pages(trailer),
                    image_end: c::sb_trailer_image_end(trailer, &mut end).then_some(end),
                }
            }
        }

        Self::with_layout(devices, slots, |_, layout| {
            let mut trailers = c::sb_trailers::default();
            // SAFETY: the layout is initialized. If this succeeds, so are the
            // trailers, until they are no longer used.
            unsafe {
                result_from_c(c::sb_trailers_init(&mut trailers, layout))?;
                let result = Trailers {
                    primary: convert(c::sb_trailers_primary(&trailers)),
                    upgrade: convert(c::sb_trailers_upgrade(&trailers)),
                };
                c::sb_trailers_deinit(&mut trailers);
                Ok(result)
            }
        })?
    }

    fn minimum_buffer(&self, devices: &mut [&mut dyn Flash], slots: &Slots) -> Result<u32, Error> {
        // SAFETY: the layout is initialized.
        Self::with_layout(devices, slots, |_, layout| unsafe {
            c::sb_buffer_minimum_size(layout)
        })
    }

    fn write_table(
        &self,
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        sizes: Sizes,
        buffer: &mut [u8],
    ) -> Result<(), Error> {
        let sizes = c::sb_sizes {
            old_image: sizes.old_image(),
            new_image: sizes.new_image(),
        };
        // SAFETY: the devices are those of the layout, which is initialized, as
        // is the buffer.
        let value = Self::with_buffer(devices, slots, buffer, |array, layout, buffer| unsafe {
            c::sb_table_write(array, layout, &sizes, buffer)
        })?;
        result_from_c(value)
    }

    fn check_table(
        &self,
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        buffer: &mut [u8],
    ) -> Result<Sizes, Error> {
        // SAFETY: the table is initialized, and has the sizes.
        let sizes = Self::with_table(devices, slots, buffer, |_, table, _| unsafe {
            *c::sb_table_sizes(table)
        })?;
        Ok(Sizes::new(sizes.old_image, sizes.new_image))
    }

    fn swap(
        &self,
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        direction: Direction,
        buffer: &mut [u8],
    ) -> Result<(), Error> {
        let direction = direction_to_c(direction);
        // SAFETY: the devices are those that the table was opened with, and it
        // is initialized, as is the buffer.
        let value = Self::with_table(devices, slots, buffer, |array, table, buffer| unsafe {
            c::sb_swap(array, table, direction, buffer)
        })?;
        result_from_c(value)
    }

    #[cfg(not(feature = "rollback-counter"))]
    fn boot(
        &self,
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        accepted: &[TrustAnchor],
        buffer: &mut [u8],
    ) -> Result<Start, Error> {
        let anchors: Vec<_> = accepted.iter().map(TrustAnchor::to_c).collect();
        let mut start = c::sb_start::default();
        // SAFETY: as for `write_table`, and the anchors are initialized.
        let value = Self::with_buffer(devices, slots, buffer, |array, layout, buffer| unsafe {
            c::sb_boot(
                array,
                layout,
                anchors.as_ptr(),
                anchors.len(),
                buffer,
                &mut start,
            )
        })?;
        start_from_c(value, &start, OK)
    }

    #[cfg(feature = "rollback-counter")]
    fn boot_with_counter(
        &self,
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        accepted: &[TrustAnchor],
        counter: &mut dyn SecurityCounter,
        buffer: &mut [u8],
    ) -> Result<Start, Error> {
        let anchors: Vec<_> = accepted.iter().map(TrustAnchor::to_c).collect();
        let mut start = c::sb_start::default();
        // C has to set this, whatever happens.
        let mut counter_error = error_to_c(Error::Crypto);
        let value = Self::with_buffer(devices, slots, buffer, |array, layout, buffer| {
            // SAFETY: as for `boot`, and the counter is valid during the call.
            with_counter(counter, |counter| unsafe {
                c::sb_boot_with_counter(
                    array,
                    layout,
                    anchors.as_ptr(),
                    anchors.len(),
                    counter,
                    buffer,
                    &mut start,
                    &mut counter_error,
                )
            })
        })?;
        start_from_c(value, &start, counter_error)
    }

    fn request(
        &self,
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        buffer: &mut [u8],
    ) -> Result<(), Error> {
        // SAFETY: as for `write_table`.
        let value = Self::with_buffer(devices, slots, buffer, |array, layout, buffer| unsafe {
            c::sb_request(array, layout, buffer)
        })?;
        result_from_c(value)
    }

    fn confirm(
        &self,
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        buffer: &mut [u8],
    ) -> Result<(), Error> {
        // SAFETY: as for `write_table`.
        let value = Self::with_buffer(devices, slots, buffer, |array, layout, buffer| unsafe {
            c::sb_confirm(array, layout, buffer)
        })?;
        result_from_c(value)
    }

    fn clean_up(
        &self,
        devices: &mut [&mut dyn Flash],
        slots: &Slots,
        buffer: &mut [u8],
    ) -> Result<(), Error> {
        // SAFETY: as for `write_table`.
        let value = Self::with_buffer(devices, slots, buffer, |array, layout, buffer| unsafe {
            c::sb_clean_up(array, layout, buffer)
        })?;
        result_from_c(value)
    }
}

/// The hash that C uses for a page with this data. Each part is added
/// separately.
pub fn page_hash_in_c(parts: &[&[u8]]) -> Result<PageHash, Error> {
    psa::start_call();
    let mut hasher = c::sb_hasher::default();
    let mut hash = [0; PAGE_HASH_SIZE];
    // SAFETY: the hasher is initialized first, and is not used again after
    // that fails. Each part is valid for its own length, and there is room for
    // the result.
    let result = unsafe {
        result_from_c(c::sb_hasher_init(&mut hasher)).and_then(|()| {
            let result = parts
                .iter()
                .try_for_each(|part| {
                    result_from_c(c::sb_hasher_update(&mut hasher, part.as_ptr(), part.len()))
                })
                .and_then(|()| result_from_c(c::sb_hasher_finish(&mut hasher, hash.as_mut_ptr())));
            c::sb_hasher_deinit(&mut hasher);
            result
        })
    };
    psa::check_call();
    result.map(|()| hash)
}

/// Whether C finds two hashes to be the same.
pub fn page_hashes_equal_in_c(hash: &PageHash, other: &PageHash) -> bool {
    // SAFETY: both have the size that C expects.
    unsafe { c::sb_page_hash_equals(hash.as_ptr(), other.as_ptr()) }
}

/// Run Rust code on devices that it reaches through C: every operation is a
/// call to the C interface, which calls back into Rust.
///
/// This tests the interface itself, without the rest of the C.
pub fn through_c<R>(
    devices: &mut [&mut dyn Flash],
    call: impl FnOnce(&mut [&mut dyn Flash]) -> R,
) -> R {
    with_devices(devices, |array, count| {
        let mut remote: Vec<Remote> = (0..count)
            // SAFETY: the array has `count` devices.
            .map(|index| Remote(unsafe { array.add(index) }))
            .collect();
        let mut remote: Vec<&mut dyn Flash> = remote
            .iter_mut()
            .map(|flash| flash as &mut dyn Flash)
            .collect();
        call(&mut remote)
    })
}

/// A device that is reached through C. The pointer is valid for as long as
/// this exists, because it does not leave [`through_c`].
struct Remote(*mut c::sb_flash);

// SAFETY, for every call here: the pointer is valid, as described above, and
// buffers are passed with their own length.
impl Flash for Remote {
    fn size(&self) -> u32 {
        unsafe { c::sb_flash_size(self.0) }
    }

    fn erase_size(&self) -> u32 {
        unsafe { c::sb_flash_erase_size(self.0) }
    }

    fn write_size(&self) -> u32 {
        unsafe { c::sb_flash_write_size(self.0) }
    }

    fn erased_value(&self) -> Option<u8> {
        let mut value = 0;
        unsafe { c::sb_flash_erased_value(self.0, &mut value) }.then_some(value)
    }

    fn has_ecc(&self) -> bool {
        unsafe { c::sb_flash_has_ecc(self.0) }
    }

    fn can_read_erased(&self) -> bool {
        unsafe { c::sb_flash_can_read_erased(self.0) }
    }

    fn read(&self, offset: u32, buf: &mut [u8]) -> Result<(), Error> {
        let (data, len) = (buf.as_mut_ptr(), buf.len());
        result_from_c(unsafe { c::sb_flash_read(self.0, offset, data, len) })
    }

    fn read_unstable(&self, offset: u32, buf: &mut [u8]) -> Result<(), Error> {
        let (data, len) = (buf.as_mut_ptr(), buf.len());
        result_from_c(unsafe { c::sb_flash_read_unstable(self.0, offset, data, len) })
    }

    fn looks_erased(&self, offset: u32, len: u32) -> Result<bool, Error> {
        let mut erased = false;
        result_from_c(unsafe { c::sb_flash_looks_erased(self.0, offset, len, &mut erased) })?;
        Ok(erased)
    }

    fn write(&mut self, offset: u32, data: &[u8]) -> Result<(), Error> {
        result_from_c(unsafe { c::sb_flash_write(self.0, offset, data.as_ptr(), data.len()) })
    }

    fn erase(&mut self, offset: u32, len: u32) -> Result<(), Error> {
        result_from_c(unsafe { c::sb_flash_erase(self.0, offset, len) })
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::mem::{align_of, offset_of, size_of};
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use simflash::{Board, Params, Policy, SimFlash, Unstable};
    use suitboot::hash::HASH_FUNCTION;

    use super::*;

    unsafe extern "C" {
        fn sb_check_abi(index: usize, value: *mut usize) -> usize;
    }

    /// The numbers that `sb_check_abi` gives, as Rust sees them, in the same
    /// order.
    fn expected() -> Vec<(String, usize)> {
        let mut list = Vec::new();
        macro_rules! add_type {
            ($type:ty $(, $field:ident)*) => {
                let name = stringify!($type);
                list.push((format!("size of {name}"), size_of::<$type>()));
                list.push((format!("alignment of {name}"), align_of::<$type>()));
                $(
                    let name = concat!(stringify!($type), ".", stringify!($field));
                    list.push((format!("offset of {name}"), offset_of!($type, $field)));
                    let size = field_size(|value: *const $type| unsafe {
                        &raw const (*value).$field
                    });
                    list.push((format!("size of {name}"), size));
                )*
            };
        }
        add_type!(c::sb_error);
        list.push(("SB_OK".into(), OK as usize));
        for error in ERRORS {
            list.push((format!("{error:?}"), error_to_c(error) as usize));
        }
        add_type!(
            c::sb_flash,
            context,
            size,
            erase_size,
            write_size,
            erased_value,
            has_ecc,
            can_read_erased,
            read,
            read_unstable,
            looks_erased,
            write,
            erase
        );
        add_type!(c::sb_slot, device, offset, size);
        add_type!(
            c::sb_layout,
            primary,
            upgrade,
            page_size,
            primary_write_size,
            upgrade_write_size,
            upgrade_needs_erase
        );
        add_type!(c::sb_trailer, pages, image_end, shared);
        add_type!(c::sb_trailers, primary, upgrade, largest_count, table);
        add_type!(c::sb_table_space, offset, size, own_pages);
        list.push(("SB_PAGE_HASH_SIZE".into(), PAGE_HASH_SIZE));
        list.push(("SB_HASH_FUNCTION".into(), HASH_FUNCTION.into()));
        add_type!(c::sb_hasher);
        add_type!(c::sb_buffer, data, len, used, piece);
        add_type!(c::sb_start, device, offset);
        #[cfg(feature = "rollback-counter")]
        add_type!(c::sb_security_counter, context, read, raise, highest);
        internals::add_types(&mut list);
        #[cfg(any(
            feature = "front-end-test",
            feature = "front-end-mcuboot",
            feature = "front-end-suit"
        ))]
        add_type!(c::sb_digest, function, sha256);
        #[cfg(feature = "front-end-test")]
        add_type!(
            c::sb_trust_anchor,
            digest,
            size,
            start,
            counter,
            counter_error
        );
        #[cfg(all(
            any(feature = "front-end-mcuboot", feature = "front-end-suit"),
            not(feature = "front-end-test")
        ))]
        add_type!(c::sb_public_key, algorithm, ecdsa_p256);
        #[cfg(all(feature = "front-end-mcuboot", not(feature = "front-end-test")))]
        add_type!(c::sb_trust_anchor, key, hash);
        #[cfg(all(
            feature = "front-end-suit",
            not(any(feature = "front-end-test", feature = "front-end-mcuboot"))
        ))]
        add_type!(c::sb_trust_anchor, key, key_id, header_size);
        add_type!(
            c::sb_pages,
            primary,
            upgrade,
            page_size,
            largest_count,
            last_len
        );
        add_type!(c::sb_sizes, old_image, new_image);
        add_type!(c::sb_table, pages, offset, sizes);
        add_type!(c::sb_direction);
        for direction in [Direction::Install, Direction::Revert] {
            let value = direction_to_c(direction) as usize;
            list.push((format!("{direction:?}"), value));
        }
        list
    }

    /// The size of the field that `project` points to. It is only used for
    /// its type, and never called.
    pub(super) fn field_size<T, F>(_project: impl Fn(*const T) -> *const F) -> usize {
        size_of::<F>()
    }

    #[test]
    fn matches_the_headers() {
        let expected = expected();
        for (index, (name, rust)) in expected.iter().enumerate() {
            let mut value = usize::MAX;
            // SAFETY: the declaration matches check.c, and the pointer is
            // valid.
            let count = unsafe { sb_check_abi(index, &mut value) };
            assert_eq!(count, expected.len(), "the lists differ in length");
            assert_eq!(value, *rust, "{name} differs: C has {value}, Rust {rust}");
        }
    }

    #[test]
    fn errors_survive_the_boundary() {
        assert_eq!(result_from_c(result_to_c(Ok(()))), Ok(()));
        for error in ERRORS {
            assert_eq!(result_from_c(result_to_c(Err(error))), Err(error));
        }
        assert!(catch_unwind(|| result_from_c(1000)).is_err());
    }

    fn device(board: &Board) -> SimFlash {
        SimFlash::new(Params::new(128, 64, 8).unwrap(), board)
    }

    fn board() -> Board {
        let policy = Policy::Record {
            calls_after_loss: 0,
        };
        Board::new(1, Unstable::Varying, policy)
    }

    /// Check that a call to C is caught, but only after C has returned.
    fn assert_fault(call: impl FnOnce(*mut c::sb_flash) -> c::sb_error, expected: &str) {
        let board = board();
        let mut flash = device(&board);
        let mut returned = None;
        let panic = catch_unwind(AssertUnwindSafe(|| {
            with_devices(&mut [&mut flash], |array, _| returned = Some(call(array)));
        }))
        .unwrap_err();
        assert_eq!(returned, Some(error_to_c(Error::Device)));
        let message = panic.downcast_ref::<String>().unwrap();
        assert!(message.contains(expected), "{message}");
        // It did not get as far as the flash.
        assert_eq!(board.violations(), 0);
        assert_eq!(board.points(), 0);
    }

    #[test]
    fn rejects_bad_buffers() {
        let mut buf = [0; 8];
        let buf = buf.as_mut_ptr();
        let null = ptr::null_mut();
        // SAFETY: the bad pointers and lengths are what is being tested. They
        // are rejected before they are used.
        unsafe {
            assert_fault(|f| c::sb_flash_read(f, 0, null, 8), "null pointer to read");
            assert_fault(
                |f| c::sb_flash_read_unstable(f, 0, null, 8),
                "null pointer to read_unstable",
            );
            assert_fault(
                |f| c::sb_flash_write(f, 0, null, 8),
                "null pointer to write",
            );
            assert_fault(
                |f| c::sb_flash_looks_erased(f, 0, 8, ptr::null_mut()),
                "null pointer to looks_erased",
            );
            assert_fault(
                |f| c::sb_flash_read(f, 0, buf, usize::MAX),
                "greater than the device to read",
            );
            assert_fault(
                |f| c::sb_flash_read_unstable(f, 0, buf, 129),
                "greater than the device to read_unstable",
            );
            assert_fault(
                |f| c::sb_flash_write(f, 0, buf, 129),
                "greater than the device to write",
            );
        }
    }

    #[test]
    fn allows_null_if_empty() {
        let mut flash = device(&board());
        with_devices(&mut [&mut flash], |array, _| {
            // SAFETY: there are no bytes, so the pointers are not used.
            unsafe {
                assert_eq!(c::sb_flash_read(array, 0, ptr::null_mut(), 0), OK);
                assert_eq!(c::sb_flash_write(array, 0, ptr::null(), 0), OK);
            }
        });
    }

    #[test]
    fn flash_works_through_c() {
        let board = board();
        let params = Params::new(256, 64, 8)
            .unwrap()
            .with_erased_value(0xa5)
            .with_unreadable_erased();
        let mut first = device(&board);
        let mut second = SimFlash::new(params, &board);
        through_c(&mut [&mut first, &mut second], |devices| {
            assert!(!devices[0].has_ecc());
            assert!(devices[0].can_read_erased());
            assert_eq!(devices[0].looks_erased(0, 128), Ok(true));
            let flash = &mut *devices[1];
            assert_eq!(flash.size(), 256);
            assert_eq!(flash.erase_size(), 64);
            assert_eq!(flash.write_size(), 8);
            assert_eq!(flash.erased_value(), Some(0xa5));
            assert!(flash.has_ecc());

            flash.write(8, &[1, 2, 3, 4, 5, 6, 7, 8]).unwrap();
            let mut buf = [0; 4];
            flash.read(10, &mut buf).unwrap();
            assert_eq!(buf, [3, 4, 5, 6]);
            flash.read_unstable(12, &mut buf).unwrap();
            assert_eq!(buf, [5, 6, 7, 8]);
            assert!(!flash.can_read_erased());
            assert_eq!(flash.looks_erased(0, 16), Ok(false));
            flash.erase(0, 64).unwrap();
            assert_eq!(flash.read_unstable(10, &mut buf), Err(Error::Ecc));
            assert_eq!(flash.looks_erased(0, 16), Ok(true));
        });
        assert_eq!(first.inspect(0, 128), Ok(vec![0xff; 128]));
        assert_eq!(board.first_violation(), None);
    }

    /// A driver that only says whether erased flash can be read, and leaves the check
    /// to the library. It keeps the reads, and one of them can fail.
    struct Plain {
        flash: SimFlash,
        can_read: bool,
        reads: RefCell<Vec<(u32, usize)>>,
        fault: Option<(usize, Error)>,
    }

    impl Flash for Plain {
        fn size(&self) -> u32 {
            self.flash.size()
        }

        fn erase_size(&self) -> u32 {
            self.flash.erase_size()
        }

        fn write_size(&self) -> u32 {
            self.flash.write_size()
        }

        fn erased_value(&self) -> Option<u8> {
            self.flash.erased_value()
        }

        fn has_ecc(&self) -> bool {
            self.flash.has_ecc()
        }

        fn can_read_erased(&self) -> bool {
            self.can_read
        }

        fn read(&self, _offset: u32, _buf: &mut [u8]) -> Result<(), Error> {
            Err(Error::Device)
        }

        fn read_unstable(&self, offset: u32, buf: &mut [u8]) -> Result<(), Error> {
            let mut reads = self.reads.borrow_mut();
            reads.push((offset, buf.len()));
            match self.fault {
                Some((number, error)) if number + 1 == reads.len() => Err(error),
                _ => self.flash.read_unstable(offset, buf),
            }
        }

        fn write(&mut self, _offset: u32, _data: &[u8]) -> Result<(), Error> {
            Err(Error::Device)
        }

        fn erase(&mut self, _offset: u32, _len: u32) -> Result<(), Error> {
            Err(Error::Device)
        }
    }

    /// Both languages have the same check for a driver without its own.
    #[test]
    fn the_check_can_be_left_to_the_library() {
        let check = |params: &Params, can_read, fault, (offset, len): (u32, u32), expected| {
            let mut plain = Plain {
                flash: SimFlash::new(params.clone(), &board()),
                can_read,
                reads: RefCell::default(),
                fault,
            };
            // The units before this one are blank.
            plain.flash.load(96, &[7; 8]);
            let rust = plain.looks_erased(offset, len);
            let reads = plain.reads.take();
            let c = with_devices(&mut [&mut plain], |array, _| {
                // SAFETY: the array has one device, and the result has room.
                unsafe {
                    (*array).looks_erased = None;
                    let mut erased = false;
                    result_from_c(c::sb_flash_looks_erased(array, offset, len, &mut erased))
                        .map(|()| erased)
                }
            });
            let what = format!("{offset}, {len}, {fault:?}");
            assert_eq!(rust, expected, "{what}");
            assert_eq!(c, expected, "{what}");
            assert_eq!(plain.reads.take(), reads, "{what}");
            reads
        };
        for erased in [0, 0xff] {
            let params = Params::new(128, 64, 8).unwrap().with_erased_value(erased);
            let reads = check(&params, true, None, (8, 80), Ok(true));
            assert_eq!(reads, [(8, 32), (40, 32), (72, 16)]);
            check(&params, true, None, (0, 96), Ok(true));
            check(&params, true, None, (0, 104), Ok(false));
            check(&params, true, None, (96, 8), Ok(false));
            check(&params, true, None, (104, 24), Ok(true));
            // Bad ECC is not erased, but any other error is passed up.
            for number in 0..3 {
                let bad = Some((number, Error::Ecc));
                check(&params, true, bad, (8, 80), Ok(false));
                let failed = Some((number, Error::Device));
                check(&params, true, failed, (8, 80), Err(Error::Device));
            }
            // This driver has to do it, as a read cannot.
            let reads = check(&params, false, None, (8, 80), Err(Error::Device));
            assert_eq!(reads, []);
        }
        let no_erase = Params::without_erase(128, 64, 8).unwrap();
        check(&no_erase, true, None, (8, 80), Err(Error::Device));
    }

    #[test]
    fn violations_and_losses_return_through_c() {
        let board = board();
        let mut flash = device(&board);
        through_c(&mut [&mut flash], |devices| {
            assert_eq!(devices[0].erase(1, 64), Err(Error::Device));
            board.restart(Some(0));
            assert_eq!(devices[0].erase(0, 64), Err(Error::PowerLoss));
        });
        assert!(board.first_violation().unwrap().contains("not aligned"));
    }
}
