//! The WebAssembly interface used by the browser playground.
//!
//! The page copies the program into memory from `tarn_alloc`, calls
//! `tarn_run`, and receives output through its `tarn_emit` import. The
//! clock and random seed come from the `tarn_now` and `tarn_entropy` imports.

use crate::diag::Source;

#[no_mangle]
pub extern "C" fn tarn_alloc(len: usize) -> *mut u8 {
    let mut v = Vec::<u8>::with_capacity(len);
    let p = v.as_mut_ptr();
    std::mem::forget(v);
    p
}

/// # Safety
/// `ptr` must come from `tarn_alloc(len)`, with `len` bytes written to it.
#[no_mangle]
pub unsafe extern "C" fn tarn_run(ptr: *mut u8, len: usize, check_only: u32) -> i32 {
    let bytes = Vec::from_raw_parts(ptr, len, len);
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let mut src = Source::new("main.tn", text);
    crate::run_source(&mut src, None, &[], check_only != 0, false)
}
