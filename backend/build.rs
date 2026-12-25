//! Embeds the commit this binary is built from as `LOFT_COMMIT`, so the update status can say what is running.
use std::process::Command;

fn main() {
    // The voice engine is whisper.cpp where the feature is on, and never on a Mac (the feature adds nothing there).
    println!("cargo:rustc-check-cfg=cfg(whisper_engine)");
    if std::env::var_os("CARGO_FEATURE_WHISPER").is_some() && std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os != "macos") {
        println!("cargo:rustc-cfg=whisper_engine");
    }
    // Memory search by meaning (memory.rs) needs ONNX Runtime, which `ort` downloads ready-made at build time: only
    // for the platforms it has builds for. Elsewhere recall is keyword-only, and the build still works. Keep this list
    // in step with the `fastembed` target in Cargo.toml.
    println!("cargo:rustc-check-cfg=cfg(embedding_engine)");
    let var = |k: &str| std::env::var(k).unwrap_or_default();
    let (os, arch, env) = (var("CARGO_CFG_TARGET_OS"), var("CARGO_CFG_TARGET_ARCH"), var("CARGO_CFG_TARGET_ENV"));
    let has_ort = match os.as_str() {
        "macos" => arch == "x86_64" || arch == "aarch64",
        "linux" => env == "gnu" && (arch == "x86_64" || arch == "aarch64"),
        "windows" => env == "msvc" && arch == "x86_64",
        _ => false,
    };
    if std::env::var_os("CARGO_FEATURE_EMBEDDINGS").is_some() && has_ort {
        println!("cargo:rustc-cfg=embedding_engine");
    }
    let git = |args: &[&str]| Command::new("git").args(args).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
    println!("cargo:rustc-env=LOFT_COMMIT={}", git(&["rev-parse", "HEAD"]).unwrap_or_default());
    // Rebuild when HEAD moves (a checkout, a pull), including from a worktree.
    if let Some(p) = git(&["rev-parse", "--git-path", "HEAD"]) {
        println!("cargo:rerun-if-changed={p}");
    }
    if let Some(p) = git(&["rev-parse", "--git-path", "refs/heads"]) {
        println!("cargo:rerun-if-changed={p}");
    }
}
