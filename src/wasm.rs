//! The WebAssembly interface used by the browser playground.
//!
//! The page copies the program into memory from `sorrel_alloc`, calls
//! `sorrel_run`, and receives output through its `sorrel_emit` import. The
//! clock and random seed come from the `sorrel_now` and `sorrel_entropy` imports.

use crate::diag::Source;

#[no_mangle]
pub extern "C" fn sorrel_alloc(len: usize) -> *mut u8 {
    let mut v = Vec::<u8>::with_capacity(len);
    let p = v.as_mut_ptr();
    std::mem::forget(v);
    p
}

/// # Safety
/// `ptr` must come from `sorrel_alloc(len)`, with `len` bytes written to it.
#[no_mangle]
pub unsafe extern "C" fn sorrel_run(ptr: *mut u8, len: usize, mode: u32) -> i32 {
    let bytes = Vec::from_raw_parts(ptr, len, len);
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let mut src = Source::new("main.sor", text);
    let mode = match mode {
        0 => crate::Mode::Run,
        1 => crate::Mode::Check,
        _ => crate::Mode::Test(String::new()),
    };
    crate::run_source(&mut src, None, &[], mode, false)
}

/// Format the code (like `sorrel fmt`): the result is written to output
/// stream 0. Returns 1, with the reason on stream 1, if it can't be formatted.
///
/// # Safety
/// `ptr` must come from `sorrel_alloc(len)`, with `len` bytes written to it.
#[no_mangle]
pub unsafe extern "C" fn sorrel_fmt(ptr: *mut u8, len: usize) -> i32 {
    let bytes = Vec::from_raw_parts(ptr, len, len);
    let text = String::from_utf8_lossy(&bytes).into_owned();
    if let Err(d) = crate::parser::parse_program(&text, 0) {
        crate::report(&[d], &Source::new("main.sor", text), false);
        crate::output::err("the code wasn't formatted, because of the error above\n");
        return 1;
    }
    match crate::fmt::format(&text) {
        Some(formatted) => {
            crate::output::out(&formatted);
            0
        }
        None => {
            crate::output::err("the formatter couldn't format this code safely, so it left it alone\n");
            1
        }
    }
}
