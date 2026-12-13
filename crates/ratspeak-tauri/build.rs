// Hint cargo to rerun when frontend assets change so Tauri's bundler picks up
// fresh JS/CSS without a manual `cargo clean`.
fn main() {
    println!("cargo::rerun-if-changed=../../dashboard/static/");
    println!("cargo::rerun-if-changed=../../dashboard/index.html");
    println!("cargo::rerun-if-changed=../../VERSION");
    // This fork: its own number, read by fork_display_version().
    println!("cargo::rerun-if-changed=../../fork/VERSION");
    println!("cargo::rerun-if-env-changed=RATSPEAK_DISPLAY_VERSION");
    println!("cargo::rerun-if-env-changed=GITHUB_REF_NAME");

    // MockRuntime still links Tauri's Common Controls v6 imports on Windows.
    // Tauri embeds that dependency in app binaries, but not test binaries.
    // Unit tests use MockRuntime too, and `-tests` link args skip the lib's
    // test binary. This package links nothing but tests, so the production
    // shell keeps its own full application manifest (tauri-apps/tauri#13419).
    println!("cargo::rerun-if-changed=tests/windows-test-manifest.xml");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
    {
        let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/windows-test-manifest.xml");
        println!("cargo::rustc-link-arg=/MANIFEST:EMBED");
        println!(
            "cargo::rustc-link-arg=/MANIFESTINPUT:{}",
            manifest.display()
        );
    }

    if let Some(version) = display_version() {
        println!("cargo::rustc-env=RATSPEAK_DISPLAY_VERSION={version}");
    }
}

fn display_version() -> Option<String> {
    std::env::var("RATSPEAK_DISPLAY_VERSION")
        .ok()
        .or_else(|| std::env::var("GITHUB_REF_NAME").ok())
        // This fork: see fork_display_version().
        .or_else(fork_display_version)
        .or_else(|| {
            std::fs::read_to_string(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../VERSION"),
            )
            .ok()
        })
        .and_then(|value| normalize_display_version(&value))
}

// This fork: VERSION plus fork/VERSION, e.g. 1.1.1-tema.2, as
// fork/version.sh prints it. The build scripts also export it as
// RATSPEAK_DISPLAY_VERSION, but the Tauri CLI passes on only TAURI_*,
// CARGO_*, RUST_* and a few other variables to the Rust build it starts
// from Xcode and Gradle, so iPhone and Android apps showed plain 1.1.1.
fn fork_display_version() -> Option<String> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let base = std::fs::read_to_string(root.join("VERSION")).ok()?;
    let fork = std::fs::read_to_string(root.join("fork/VERSION")).ok()?;
    let (base, fork) = (base.trim(), fork.trim());
    (!base.is_empty() && !fork.is_empty()).then(|| format!("{base}-{fork}"))
}

fn normalize_display_version(value: &str) -> Option<String> {
    let trimmed = value.trim();
    let version = trimmed.strip_prefix('v').unwrap_or(trimmed).trim();
    version
        .as_bytes()
        .first()
        .is_some_and(|byte| byte.is_ascii_digit())
        .then(|| version.to_string())
}
