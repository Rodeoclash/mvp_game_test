//! The only `extern "C"` surface of the crate.
//!
//! Hosts copy inputs into memory obtained from [`sim_alloc`] and release it with
//! [`sim_free`]. Functions returning a status give 0 on success or a
//! [`SimError`] code. Output is read from [`sim_out_ptr`] and [`sim_out_len`]
//! and stays valid until the next call.

use std::cell::RefCell;
use std::mem::MaybeUninit;
use std::ptr;

use crate::error::SimError;

const ABI_VERSION: u32 = 1;

thread_local! {
    static OUTPUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

#[unsafe(no_mangle)]
pub extern "C" fn sim_abi_version() -> u32 {
    ABI_VERSION
}

/// Returns `len` uninitialised bytes owned by the caller.
#[unsafe(no_mangle)]
pub extern "C" fn sim_alloc(len: usize) -> *mut u8 {
    Box::into_raw(Box::<[u8]>::new_uninit_slice(len)).cast()
}

/// # Safety
///
/// `ptr` must come from [`sim_alloc`] called with the same `len`, and must not
/// have been freed already.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sim_free(ptr: *mut u8, len: usize) {
    let slice = ptr::slice_from_raw_parts_mut(ptr.cast::<MaybeUninit<u8>>(), len);
    // SAFETY: the caller guarantees this is a live `sim_alloc` allocation.
    drop(unsafe { Box::from_raw(slice) });
}

/// # Safety
///
/// Each pointer must be valid for reads of its length.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sim_init(
    _config_ptr: *const u8,
    _config_len: usize,
    _map_ptr: *const u8,
    _map_len: usize,
) -> u32 {
    SimError::NotInitialised.code()
}

#[unsafe(no_mangle)]
pub extern "C" fn sim_initial_state(_player_count: u32) -> u32 {
    SimError::NotInitialised.code()
}

/// # Safety
///
/// `plan_ptr` must be valid for reads of `plan_len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sim_validate_plan(_plan_ptr: *const u8, _plan_len: usize) -> u32 {
    SimError::NotInitialised.code()
}

/// # Safety
///
/// Each pointer must be valid for reads of its length.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sim_resolve(
    _state_ptr: *const u8,
    _state_len: usize,
    _plans_ptr: *const u8,
    _plans_len: usize,
) -> u32 {
    SimError::NotInitialised.code()
}

#[unsafe(no_mangle)]
pub extern "C" fn sim_out_ptr() -> *const u8 {
    OUTPUT.with_borrow(|output| output.as_ptr())
}

#[unsafe(no_mangle)]
pub extern "C" fn sim_out_len() -> usize {
    OUTPUT.with_borrow(Vec::len)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allocations_hold_their_full_length() {
        for len in [0, 1, 4096] {
            let ptr = sim_alloc(len);
            assert!(!ptr.is_null());
            // SAFETY: `ptr` is a live allocation of `len` bytes, freed once.
            unsafe {
                ptr.write_bytes(0xa5, len);
                let bytes = std::slice::from_raw_parts(ptr, len);
                assert!(bytes.iter().all(|byte| *byte == 0xa5));
                sim_free(ptr, len);
            }
        }
    }

    #[test]
    fn calls_before_init_report_not_initialised() {
        let bytes = [0u8; 2];
        let (ptr, len) = (bytes.as_ptr(), bytes.len());
        assert_eq!(sim_initial_state(1), 1);
        // SAFETY: `ptr` is valid for `len` bytes.
        unsafe {
            assert_eq!(sim_validate_plan(ptr, len), 1);
            assert_eq!(sim_resolve(ptr, len, ptr, len), 1);
        }
        assert_eq!(sim_out_len(), 0);
    }
}
