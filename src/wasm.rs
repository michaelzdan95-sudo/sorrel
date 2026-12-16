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

/// Run a program made of several files: the buffer holds
/// `name\0code\0name\0code...`, the first file being the one to run.
/// The others can be loaded with `use`.
///
/// # Safety
/// `ptr` must come from `sorrel_alloc(len)`, with `len` bytes written to it.
#[no_mangle]
pub unsafe extern "C" fn sorrel_run_files(ptr: *mut u8, len: usize, mode: u32) -> i32 {
    let bytes = Vec::from_raw_parts(ptr, len, len);
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let mut parts = text.split('\0');
    let mut files = std::collections::HashMap::new();
    let mut main = None;
    while let (Some(name), Some(code)) = (parts.next(), parts.next()) {
        if main.is_none() {
            main = Some((name.to_string(), code.to_string()));
        }
        files.insert(name.to_string(), code.to_string());
    }
    let Some((name, code)) = main else { return 1 };
    crate::modules::use_files(Some(files));
    let mut src = Source::new(name.clone(), code);
    let mode = match mode {
        0 => crate::Mode::Run,
        1 => crate::Mode::Check,
        _ => crate::Mode::Test(String::new()),
    };
    let result = crate::run_source(&mut src, Some(std::path::Path::new(&name)), &[], mode, false);
    crate::modules::use_files(None);
    result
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
