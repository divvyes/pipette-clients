//! The two engine calls one end-to-end attempt makes, behind a trait so the
//! measurement can run against a fake engine in host tests.

use serde::Deserialize;

/// What a measurement needs from Cactus.
pub trait Engine {
    /// The token ids `text` encodes to, with the tokenizer inference uses.
    /// Cactus's `cactus_tokenize` adds no chat template and no special tokens.
    fn tokenize(&mut self, text: &str) -> anyhow::Result<Vec<u32>>;

    /// `cactus_benchmark_tokens`: reset the KV cache, prefill `prompt`, then
    /// generate exactly `decode_tokens` tokens greedily without stopping at
    /// end-of-generation. Returns the engine's JSON reply unparsed, so the
    /// caller can stop its clock before parsing.
    fn benchmark_tokens(&mut self, prompt: &[u32], decode_tokens: usize) -> anyhow::Result<String>;
}

/// The engine where none is linked (every target but Android). It has no
/// values, so code that would call it type-checks and can never run.
#[cfg(not(target_os = "android"))]
pub enum Unlinked {}

#[cfg(not(target_os = "android"))]
impl Engine for Unlinked {
    fn tokenize(&mut self, _text: &str) -> anyhow::Result<Vec<u32>> {
        match *self {}
    }

    fn benchmark_tokens(&mut self, _prompt: &[u32], _decode_tokens: usize) -> anyhow::Result<String> {
        match *self {}
    }
}

/// The fields of the `cactus_benchmark_tokens` reply this crate reads.
#[derive(Debug, Clone, Deserialize)]
pub struct BenchmarkReply {
    pub success: bool,
    #[serde(default)]
    pub error: Option<String>,
    /// The engine's own clock, from just inside the call: no tokenizing, no
    /// FFI crossing, no reply formatting. Logged beside the client's reading.
    pub total_time_ms: f64,
    pub time_to_first_token_ms: f64,
    pub prompt_tokens: u32,
    pub completion_tokens: u32,
    /// Whether the prefill pass sampled the first token itself. Either way
    /// the engine runs `decode_tokens - 1` decode steps after the prefill.
    #[serde(default)]
    pub first_token_from_prefill: bool,
    #[serde(default)]
    pub peak_ram_usage_mb: f64,
}

impl BenchmarkReply {
    pub fn parse(raw: &str) -> anyhow::Result<Self> {
        let reply: Self = serde_json::from_str(raw)
            .map_err(|err| anyhow::anyhow!("unreadable cactus_benchmark_tokens reply: {err}"))?;
        if !reply.success {
            anyhow::bail!(
                "cactus_benchmark_tokens failed: {}",
                reply.error.as_deref().unwrap_or("no error message")
            );
        }
        Ok(reply)
    }
}
