//! Links the Cactus engine into the Android build.
//!
//! `CACTUS_ENGINE_DIR` is a checkout of cactus-compute/engine on which
//! `android/build.sh` has run. Its `libcactus_engine.so` exports only the JNI
//! entry points the Kotlin binding calls, so the C API comes from the static
//! archive instead, together with what the engine's own CMake links it with:
//! the vendored libcurl and mbedtls, Android's liblog and libandroid, and the
//! NDK's static C++ runtime.
//!
//! On every other target nothing is linked: the crate builds there with a
//! stub engine so its measurement logic can be tested on the host.

use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo::rerun-if-env-changed=CACTUS_ENGINE_DIR");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("android") {
        println!("cargo::rustc-env=CACTUS_VERSION=unlinked");
        return;
    }

    let Some(engine) = env::var_os("CACTUS_ENGINE_DIR").map(PathBuf::from) else {
        println!(
            "cargo::error=CACTUS_ENGINE_DIR is not set; point it at a cactus-compute/engine \
             checkout after running its android/build.sh"
        );
        return;
    };

    let archive_dir = engine.join("android");
    if !archive_dir.join("libcactus_engine.a").is_file() {
        println!(
            "cargo::error={} has no libcactus_engine.a; run android/build.sh in the engine \
             checkout first",
            archive_dir.display()
        );
        return;
    }

    // The engine version goes into every result, so a row says which engine ran.
    let version_file = engine.join("CACTUS_VERSION");
    println!("cargo::rerun-if-changed={}", version_file.display());
    println!("cargo::rerun-if-changed={}", archive_dir.join("libcactus_engine.a").display());
    let version = fs::read_to_string(&version_file).unwrap_or_default();
    println!("cargo::rustc-env=CACTUS_VERSION={}", version.trim());

    // Order matters to the linker: each archive before the ones it calls into.
    println!("cargo::rustc-link-search=native={}", archive_dir.display());
    println!(
        "cargo::rustc-link-search=native={}",
        engine.join("cactus-engine/libs/curl/android/arm64-v8a").display()
    );
    println!(
        "cargo::rustc-link-search=native={}",
        engine.join("android/mbedtls/arm64-v8a/lib").display()
    );
    for lib in ["cactus_engine", "curl", "mbedtls", "mbedx509", "mbedcrypto"] {
        println!("cargo::rustc-link-lib=static={lib}");
    }
    // Found by the NDK clang driver in the sysroot, so no kind and no search path.
    for lib in ["c++_static", "c++abi", "log", "android", "z"] {
        println!("cargo::rustc-link-lib={lib}");
    }
}
