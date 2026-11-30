//! `pipette-cactus`: measure `end_to_end_latency` cells on Cactus, on the
//! device it runs on (an Android phone or emulator, started over `adb shell`).
//!
//! Prints one JSON document to stdout, logs every attempt to stderr.

use std::{path::PathBuf, time::Duration};

use clap::Parser;
use serde_json::json;
use tracing_subscriber::EnvFilter;

use pipette_plan_types::EndToEndLatencyBenchmark;
use pipette_readiness::ThermalGate;

#[derive(Debug, Parser)]
#[command(about = "Pipette end-to-end latency on the Cactus engine")]
struct Args {
    /// Cactus model bundle: the directory holding config.txt and components/.
    #[arg(long)]
    model: PathBuf,

    /// Prompt tokens per request. Comma-separated to run a ladder.
    #[arg(long, value_delimiter = ',', default_value = "1024")]
    prefill: Vec<u32>,

    /// Generated tokens per request.
    #[arg(long, default_value_t = 256)]
    decode: u32,

    /// Waive the readiness gate's thermal criterion (the load criterion still
    /// applies). Results are then not comparable with gated runs.
    #[arg(long)]
    skip_thermal: bool,

    /// Readiness deadline per rep, seconds. Default: the platform's.
    #[arg(long)]
    max_wait_secs: Option<u64>,

    /// Also write the JSON document here.
    #[arg(long)]
    output: Option<PathBuf>,

    /// Diagnostic: print the token ids Cactus gives this file's text, as a
    /// JSON array, and exit. For checking the tokenizer against a reference.
    #[arg(long)]
    tokenize_file: Option<PathBuf>,
}

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")))
        .init();
    let args = Args::parse();

    // Resolved once and reused for every rep of every cell.
    let readiness = pipette_readiness::resolve_readiness(
        args.max_wait_secs.map(Duration::from_secs),
        if args.skip_thermal { ThermalGate::Skip } else { ThermalGate::Unset },
    );
    let gate = || pipette_readiness::wait_until_ready(&readiness).map_err(anyhow::Error::from);

    let mut model = load(&args.model)?;
    if let Some(path) = &args.tokenize_file {
        let text = std::fs::read_to_string(path)?;
        let ids = pipette_cactus::engine::Engine::tokenize(&mut model, &text)?;
        println!("{}", serde_json::to_string(&ids)?);
        return Ok(());
    }
    let mut cells = Vec::new();
    for &prefill in &args.prefill {
        let benchmark: EndToEndLatencyBenchmark = serde_json::from_value(json!({
            "benchmark_id": format!("end_to_end_latency_{prefill}_{}", args.decode),
            "parameter_prefill_tokens": prefill,
            "parameter_decode_tokens": args.decode,
        }))?;
        let run = pipette_cactus::measure::end_to_end_latency(&mut model, &benchmark, &gate)?;
        cells.push(json!({ "benchmark": benchmark, "run": run }));
    }

    let document = json!({
        "client": concat!("pipette-cactus ", env!("CARGO_PKG_VERSION")),
        "runtime": "cactus",
        "runtime_version": pipette_cactus::CACTUS_VERSION,
        "model": args.model.file_name().map(|n| n.to_string_lossy().into_owned()),
        "device": device(),
        "readiness": format!("{readiness:?}"),
        "cells": cells,
    });
    let text = serde_json::to_string_pretty(&document)?;
    println!("{text}");
    if let Some(path) = &args.output {
        std::fs::write(path, &text)?;
    }
    Ok(())
}

#[cfg(target_os = "android")]
fn load(path: &std::path::Path) -> anyhow::Result<pipette_cactus::ffi::CactusModel> {
    // Model load is setup, outside every timed window.
    let started = std::time::Instant::now();
    let model = pipette_cactus::ffi::CactusModel::load(path)?;
    tracing::info!(load_ms = started.elapsed().as_secs_f64() * 1000.0, "model loaded");
    Ok(model)
}

#[cfg(not(target_os = "android"))]
fn load(_path: &std::path::Path) -> anyhow::Result<pipette_cactus::engine::Unlinked> {
    anyhow::bail!("this build has no Cactus engine linked; build for aarch64-linux-android")
}

/// What the result needs to say about where it ran.
fn device() -> serde_json::Value {
    let prop = |name: &str| {
        std::process::Command::new("getprop")
            .arg(name)
            .output()
            .ok()
            .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_owned())
            .filter(|value| !value.is_empty())
    };
    json!({
        "manufacturer": prop("ro.product.manufacturer"),
        "model": prop("ro.product.model"),
        "android_release": prop("ro.build.version.release"),
        "sdk": prop("ro.build.version.sdk"),
        "abi": prop("ro.product.cpu.abi"),
        // Set on the Android emulator: these numbers are not a phone's.
        "emulator": prop("ro.boot.qemu").or_else(|| prop("ro.kernel.qemu")).is_some_and(|v| v == "1"),
        // Not `available_parallelism`, which reads 1 under Android's cgroups
        // while the process may run on every core.
        "cpus_online": std::fs::read_to_string("/sys/devices/system/cpu/online")
            .ok()
            .map(|cpus| cpus.trim().to_owned()),
    })
}
