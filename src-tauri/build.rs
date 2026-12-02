use std::fs;
use std::path::PathBuf;

fn main() {
    // The target triple names the bundled Node sidecar in dev builds.
    let target = std::env::var("TARGET").unwrap_or_default();
    println!("cargo:rustc-env=TARGET_TRIPLE={target}");

    // The shell hides YouTube settings when the Mixchat bundle is built with
    // PUBLIC_TWITCH_ONLY=true. Read the same desktop profile the server build
    // uses so both halves of the build agree.
    println!("cargo:rerun-if-env-changed=PUBLIC_TWITCH_ONLY");
    let manifest_dir = PathBuf::from(
        std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR is set by Cargo"),
    );
    let desktop_env = manifest_dir.parent().map(|root| root.join(".env.desktop"));
    if let Some(path) = &desktop_env {
        println!("cargo:rerun-if-changed={}", path.display());
    }
    let value = desktop_env
        .and_then(|path| fs::read_to_string(path).ok())
        .and_then(|text| parse_value(&text, "PUBLIC_TWITCH_ONLY"))
        .or_else(|| std::env::var("PUBLIC_TWITCH_ONLY").ok())
        .map(|value| value.trim() == "true")
        .unwrap_or(false);
    println!("cargo:rustc-env=MIXCHAT_TWITCH_ONLY={value}");

    tauri_build::build()
}

fn parse_value(text: &str, key: &str) -> Option<String> {
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").unwrap_or(line).trim();
        let Some((name, value)) = line.split_once('=') else {
            continue;
        };
        if name.trim() != key {
            continue;
        }
        let mut value = value.trim();
        if (value.starts_with('"') && value.ends_with('"'))
            || (value.starts_with('\'') && value.ends_with('\''))
        {
            value = &value[1..value.len() - 1];
        }
        return Some(value.to_string());
    }
    None
}
