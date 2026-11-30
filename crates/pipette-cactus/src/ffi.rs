//! The Cactus C API (`cactus-engine/cactus_engine.h`), the six calls this
//! crate makes. Declared here rather than taken from the engine's
//! `bindings/rust/cactus.rs`, which has no `cactus_benchmark_tokens`.

use std::{
    ffi::{CStr, CString, c_char, c_int, c_void},
    path::Path,
    ptr::NonNull,
};

use crate::engine::Engine;

unsafe extern "C" {
    fn cactus_init(model_path: *const c_char, corpus_dir: *const c_char, cache_index: bool) -> *mut c_void;
    fn cactus_destroy(model: *mut c_void);
    fn cactus_tokenize(
        model: *mut c_void,
        text: *const c_char,
        token_buffer: *mut u32,
        token_buffer_len: usize,
        out_token_len: *mut usize,
    ) -> c_int;
    fn cactus_benchmark_tokens(
        model: *mut c_void,
        prompt_tokens: *const u32,
        prompt_token_len: usize,
        decode_token_len: usize,
        response_buffer: *mut c_char,
        buffer_size: usize,
    ) -> c_int;
    fn cactus_get_last_error() -> *const c_char;
    fn cactus_log_set_level(level: c_int);
}

/// Cactus log level 2: warnings and errors only.
const LOG_WARN: c_int = 2;

/// A loaded model. Destroyed on drop.
pub struct CactusModel {
    handle: NonNull<c_void>,
}

impl CactusModel {
    /// Load the bundle at `path` (the directory with `config.txt` and
    /// `components/manifest.json`). Outside any timed window.
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let c_path = CString::new(path.as_os_str().as_encoded_bytes())?;
        // SAFETY: takes a plain integer and touches only Cactus's own logger.
        unsafe { cactus_log_set_level(LOG_WARN) };
        // SAFETY: the path is a valid C string for the call, and the corpus is
        // null, which the header allows (no RAG corpus).
        let raw = unsafe { cactus_init(c_path.as_ptr(), std::ptr::null(), false) };
        let handle = NonNull::new(raw)
            .ok_or_else(|| anyhow::anyhow!("cactus_init failed: {}", last_error()))?;
        Ok(Self { handle })
    }
}

impl Drop for CactusModel {
    fn drop(&mut self) {
        // SAFETY: the handle came from cactus_init and is destroyed once.
        unsafe { cactus_destroy(self.handle.as_ptr()) }
    }
}

impl Engine for CactusModel {
    fn tokenize(&mut self, text: &str) -> anyhow::Result<Vec<u32>> {
        let c_text = CString::new(text)?;
        // One call, not a size query and then a fill: this runs inside the
        // timed window. A byte-level BPE token covers at least one byte, so
        // the byte length plus room for added special tokens always fits.
        let mut tokens = vec![0_u32; text.len() + 16];
        let mut len = 0_usize;
        // SAFETY: the buffer holds `tokens.len()` u32s and outlives the call.
        let rc = unsafe {
            cactus_tokenize(
                self.handle.as_ptr(),
                c_text.as_ptr(),
                tokens.as_mut_ptr(),
                tokens.len(),
                &raw mut len,
            )
        };
        if rc != 0 {
            anyhow::bail!("cactus_tokenize returned {rc}: {}", last_error());
        }
        tokens.truncate(len);
        Ok(tokens)
    }

    fn benchmark_tokens(&mut self, prompt: &[u32], decode_tokens: usize) -> anyhow::Result<String> {
        // The reply lists every completion token id, up to 11 bytes each.
        let mut reply = vec![0_u8; 64 * 1024 + decode_tokens * 12];
        // SAFETY: `prompt` and `reply` are valid for their lengths during the call.
        let rc = unsafe {
            cactus_benchmark_tokens(
                self.handle.as_ptr(),
                prompt.as_ptr(),
                prompt.len(),
                decode_tokens,
                reply.as_mut_ptr().cast(),
                reply.len(),
            )
        };
        // On failure the buffer holds a `{"success":false,"error":...}` reply,
        // which `BenchmarkReply::parse` turns into the error.
        let text = CStr::from_bytes_until_nul(&reply)
            .map_err(|_| anyhow::anyhow!("cactus_benchmark_tokens returned {rc} with no reply"))?;
        Ok(text.to_string_lossy().into_owned())
    }
}

fn last_error() -> String {
    // SAFETY: no arguments; returns null or a pointer to Cactus's own string.
    let ptr = unsafe { cactus_get_last_error() };
    if ptr.is_null() {
        return "no error message".to_owned();
    }
    // SAFETY: non-null and NUL-terminated, owned by Cactus and valid until the
    // next call into it; copied out before any other call.
    unsafe { CStr::from_ptr(ptr) }.to_string_lossy().into_owned()
}
