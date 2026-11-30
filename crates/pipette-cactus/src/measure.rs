//! End-to-end latency on Cactus, under Pipette's methodology
//! (`docs/methodology/end-to-end-latency.md`).
//!
//! Everything that makes it Pipette's measurement is reused, not rewritten:
//! the warm-up, the five reps, the readiness gate before each rep, the
//! token-count checks and the mean and sample standard deviation come from
//! `pipette_ops::measurement::end_to_end`; the exact-token prompt comes from
//! `pipette_ops::prompt_seed`. This module only supplies one attempt.
//!
//! One attempt is timed on the client's clock around two engine calls:
//!
//! 1. `cactus_tokenize(prompt_text)`, so tokenizing stays inside the window
//!    as the methodology requires of a text prompt;
//! 2. `cactus_benchmark_tokens(ids, decode)`, which resets the KV cache (no
//!    prefix reuse between reps), prefills, and generates exactly `decode`
//!    tokens greedily without stopping at end-of-generation.
//!
//! The clock stops when the second call returns, before its reply is parsed,
//! as a server engine's clock stops when the final chunk arrives.

use std::{num::NonZeroUsize, time::Instant};

use anyhow::Context;
use serde::Serialize;

use pipette_ops::{
    measurement::{
        self as shared, AttemptError, EndToEndMeasurementPerPromptReading,
        EndToEndMeasurementReading, MeasurementObserver, MeasurementWarmup,
    },
    prompt_seed,
    readiness::ReadinessGate,
};
use pipette_plan_types::{BatchSize, BenchmarkResultData, EndToEndLatencyBenchmark};

use crate::engine::{BenchmarkReply, Engine};

/// One attempt as the log and the result file record it.
#[derive(Debug, Clone, Serialize)]
pub struct AttemptRecord {
    /// `warm-up`, or the 1-based rep number.
    pub attempt: String,
    /// The reported reading: client clock, tokenize through reply.
    pub client_total_ms: f64,
    /// The `cactus_tokenize` share of `client_total_ms`. Diagnostic only.
    pub tokenize_ms: f64,
    /// The engine's own clock inside `cactus_benchmark_tokens`.
    pub engine_total_ms: f64,
    pub engine_ttft_ms: f64,
    pub prompt_tokens: u32,
    pub completion_tokens: u32,
    pub first_token_from_prefill: bool,
    pub peak_ram_usage_mb: f64,
    /// The engine's whole reply but the generated token ids, for auditing a
    /// reading later (prefill chunking, padding, cache-prime timings).
    pub engine_reply: serde_json::Value,
}

/// A measured cell: the result Pipette submits, plus every attempt behind it.
#[derive(Debug, Clone, Serialize)]
pub struct EndToEndLatencyRun {
    pub result: BenchmarkResultData,
    pub prompt_chars: usize,
    pub attempts: Vec<AttemptRecord>,
}

struct Cell<'e, E> {
    engine: &'e mut E,
    prompt: String,
    decode_tokens: usize,
    attempts: Vec<AttemptRecord>,
}

/// Run one `end_to_end_latency` cell against a loaded model.
pub fn end_to_end_latency<E: Engine>(
    engine: &mut E,
    benchmark: &EndToEndLatencyBenchmark,
    readiness_gate: ReadinessGate<'_>,
) -> anyhow::Result<EndToEndLatencyRun> {
    // One KV cache, one sequence: like the in-process iOS and Android
    // engines, refuse a batched entry rather than file serial runs under an
    // id that promises a measurement under load.
    if benchmark.parameter_batch_size != BatchSize::one() {
        anyhow::bail!(
            "Cactus runs one sequence at a time; {} asks for a batch of {}",
            benchmark.benchmark_id,
            benchmark.parameter_batch_size.as_u32()
        );
    }
    let prefill_tokens = u32::try_from(benchmark.parameter_prefill_tokens.into_inner())?;
    if prefill_tokens == 0 {
        anyhow::bail!("cactus_benchmark_tokens needs at least one prompt token");
    }
    let decode_tokens = usize::try_from(benchmark.parameter_decode_tokens.into_inner())?;

    // Outside the window: search for text that tokenizes to exactly the
    // requested count under the same tokenizer the attempt calls.
    let prompt = prompt_seed::build_prompt_text(prefill_tokens, |text| Ok(engine.tokenize(text)?.len()))
        .context("building the exact-token prompt")?;
    tracing::info!(prefill_tokens, chars = prompt.len(), "built the prompt");

    let mut cell = Cell {
        engine,
        prompt,
        decode_tokens,
        attempts: Vec::new(),
    };
    let result = shared::end_to_end(
        benchmark,
        NonZeroUsize::try_from(shared::REPS)?,
        readiness_gate,
        // The attempt-timeout clock belongs to the pipette CLI's dispatch;
        // this binary runs without one.
        MeasurementObserver::QUIET,
        MeasurementWarmup::Once,
        &mut cell,
        |cell| attempt(cell).map_err(AttemptError::from),
    )?;
    Ok(EndToEndLatencyRun {
        result,
        prompt_chars: cell.prompt.len(),
        attempts: cell.attempts,
    })
}

fn attempt<E: Engine>(cell: &mut &mut Cell<'_, E>) -> anyhow::Result<EndToEndMeasurementReading> {
    let started = Instant::now();
    let ids = cell.engine.tokenize(&cell.prompt)?;
    let tokenized = started.elapsed();
    let raw = cell.engine.benchmark_tokens(&ids, cell.decode_tokens)?;
    let client_total_ms = started.elapsed().as_secs_f64() * 1000.0;
    let tokenize_ms = tokenized.as_secs_f64() * 1000.0;

    let reply = BenchmarkReply::parse(&raw)?;
    let mut engine_reply: serde_json::Value = serde_json::from_str(&raw)?;
    if let Some(fields) = engine_reply.as_object_mut() {
        fields.remove("completion_token_ids");
    }
    let label = if cell.attempts.is_empty() {
        "warm-up".to_owned()
    } else {
        cell.attempts.len().to_string()
    };
    tracing::info!(
        attempt = %label,
        client_total_ms,
        tokenize_ms,
        engine_total_ms = reply.total_time_ms,
        engine_ttft_ms = reply.time_to_first_token_ms,
        prompt_tokens = reply.prompt_tokens,
        completion_tokens = reply.completion_tokens,
        "cactus attempt"
    );
    cell.attempts.push(AttemptRecord {
        attempt: label,
        client_total_ms,
        tokenize_ms,
        engine_total_ms: reply.total_time_ms,
        engine_ttft_ms: reply.time_to_first_token_ms,
        prompt_tokens: reply.prompt_tokens,
        completion_tokens: reply.completion_tokens,
        first_token_from_prefill: reply.first_token_from_prefill,
        peak_ram_usage_mb: reply.peak_ram_usage_mb,
        engine_reply,
    });

    // The counts are the engine's, so the shared kernel's check against the
    // benchmark shape is a check on what Cactus actually ran.
    Ok(EndToEndMeasurementReading::PerPrompt(vec![
        EndToEndMeasurementPerPromptReading::from_request(
            reply.prompt_tokens.try_into()?,
            reply.completion_tokens.try_into()?,
            client_total_ms,
        )?,
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One token per whitespace-separated word, and a reply that echoes the
    /// shape it was asked for (or a short one, to test the count check).
    struct FakeEngine {
        short_by: usize,
        benchmark_calls: usize,
    }

    impl Engine for FakeEngine {
        fn tokenize(&mut self, text: &str) -> anyhow::Result<Vec<u32>> {
            Ok(text.split_whitespace().map(|_| 7).collect())
        }

        fn benchmark_tokens(&mut self, prompt: &[u32], decode_tokens: usize) -> anyhow::Result<String> {
            self.benchmark_calls += 1;
            Ok(format!(
                r#"{{"success":true,"total_time_ms":1.5,"time_to_first_token_ms":0.5,
                    "prompt_tokens":{},"completion_tokens":{},"first_token_from_prefill":true}}"#,
                prompt.len(),
                decode_tokens - self.short_by
            ))
        }
    }

    fn benchmark(prefill: u32, decode: u32, batch: u32) -> anyhow::Result<EndToEndLatencyBenchmark> {
        Ok(serde_json::from_value(serde_json::json!({
            "benchmark_id": format!("end_to_end_latency_{prefill}_{decode}"),
            "parameter_prefill_tokens": prefill,
            "parameter_decode_tokens": decode,
            "parameter_batch_size": batch,
        }))?)
    }

    #[test]
    fn runs_a_warm_up_and_five_gated_reps() -> anyhow::Result<()> {
        let mut engine = FakeEngine { short_by: 0, benchmark_calls: 0 };
        let gates = std::cell::Cell::new(0);
        let gate = || {
            gates.set(gates.get() + 1);
            Ok(())
        };
        let run = end_to_end_latency(&mut engine, &benchmark(32, 8, 1)?, &gate)?;
        assert_eq!(engine.benchmark_calls, 6);
        assert_eq!(gates.get(), 5, "the warm-up is not gated, every rep is");
        assert_eq!(run.attempts.len(), 6);
        assert!(run.attempts.iter().all(|a| a.prompt_tokens == 32));
        Ok(())
    }

    #[test]
    fn a_short_generation_fails_the_cell() -> anyhow::Result<()> {
        let mut engine = FakeEngine { short_by: 1, benchmark_calls: 0 };
        let result = end_to_end_latency(&mut engine, &benchmark(32, 8, 1)?, &|| Ok(()));
        assert!(result.is_err());
        assert_eq!(engine.benchmark_calls, 1, "the warm-up's count check stops the cell");
        Ok(())
    }

    #[test]
    fn a_batched_entry_is_refused_before_any_work() -> anyhow::Result<()> {
        let mut engine = FakeEngine { short_by: 0, benchmark_calls: 0 };
        let result = end_to_end_latency(&mut engine, &benchmark(32, 8, 4)?, &|| Ok(()));
        assert!(result.is_err());
        assert_eq!(engine.benchmark_calls, 0);
        Ok(())
    }
}
