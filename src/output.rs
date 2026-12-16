//! Where program output goes: the terminal for the `sorrel` command, or the
//! web page when Sorrel runs in a browser as WebAssembly.

#[cfg(target_arch = "wasm32")]
#[link(wasm_import_module = "env")]
extern "C" {
    /// Provided by the page: stream 0 is output, 1 is errors.
    fn sorrel_emit(stream: u32, ptr: *const u8, len: usize);
}

#[cfg(target_arch = "wasm32")]
fn emit(stream: u32, s: &str) {
    // SAFETY: the page only reads `len` bytes starting at `ptr`, during the call.
    unsafe { sorrel_emit(stream, s.as_ptr(), s.len()) }
}

/// Write program output (from `print`).
pub fn out(s: &str) {
    #[cfg(target_arch = "wasm32")]
    emit(0, s);
    #[cfg(not(target_arch = "wasm32"))]
    {
        use std::io::Write;
        let _ = std::io::stdout().lock().write_all(s.as_bytes());
    }
}

/// Write an error message.
pub fn err(s: &str) {
    #[cfg(target_arch = "wasm32")]
    emit(1, s);
    #[cfg(not(target_arch = "wasm32"))]
    {
        use std::io::Write;
        let _ = std::io::stdout().flush();
        let _ = std::io::stderr().lock().write_all(s.as_bytes());
    }
}

/// Make sure everything written so far is shown.
pub fn flush() {
    #[cfg(not(target_arch = "wasm32"))]
    {
        use std::io::Write;
        let _ = std::io::stdout().flush();
    }
}
