#[cfg(windows)]
#[path = "src/brand.rs"]
mod brand;

mod developer_events_build;

#[cfg(windows)]
const DISPOSABLE_PIN_ENV: &str = "PRESSENSE_FROZEN_DESKTOP_NATIVE_PINS";
#[cfg(windows)]
const DISPOSABLE_PIN_NAMES: [&str; 4] = [
    "PRESSENSE_COMMISSIONED_ALPHA_ISSUER_SHA256",
    "PRESSENSE_COMMISSIONED_ALPHA_VERIFIER_SHA256",
    "PRESSENSE_DISPOSABLE_ALPHA_ISSUER_SHA256",
    "PRESSENSE_DISPOSABLE_ALPHA_VERIFIER_SHA256",
];

#[cfg(windows)]
fn disposable_native_pins(input: &str) -> Option<[&str; 4]> {
    let values: [&str; 4] = input.split(':').collect::<Vec<_>>().try_into().ok()?;
    values.iter().enumerate().all(|(i, value)| {
        value.len() == 64
            && value.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            && value.bytes().any(|byte| byte != b'0')
            && !values[..i].contains(value)
    }).then_some(values)
}

fn bundle_contributors() {
    const OPT_IN: &str = "PRESSENSE_BUNDLE_GENERATED_CONTRIBUTORS";
    const BUNDLED: &str = "assets/contributors.snapshot";
    const GENERATED: &str = "../build/contributor-snapshot/snapshot.bin";
    println!("cargo:rerun-if-env-changed={OPT_IN}");
    let input = if std::env::var(OPT_IN).as_deref() == Ok("1") { GENERATED } else { BUNDLED };
    println!("cargo:rerun-if-changed={input}");
    let bytes = std::fs::read(input).expect("read contributor snapshot");
    assert!(!bytes.is_empty() && bytes.len() <= 10 + 16 * 1024 + 32 * 48 * 48 * 4,
        "invalid contributor snapshot size");
    let output = std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("Cargo build output directory"))
        .join("contributors.snapshot");
    if !std::fs::read(&output).is_ok_and(|old| old == bytes) {
        std::fs::write(output, bytes).expect("embed contributor snapshot");
    }
}

fn main() {
    bundle_contributors();
    developer_events_build::emit();
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos")
        && std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("aarch64")
        && std::env::var_os("CARGO_FEATURE_MANUAL_APP_DOWNLOAD").is_some()
    {
        println!("cargo:rerun-if-changed=src/macos_fallback_quarantine.mm");
        println!("cargo:rustc-link-lib=framework=Foundation");
        println!("cargo:rustc-link-lib=framework=CoreServices");
        cc::Build::new().cpp(true).std("c++20").flag("-fobjc-arc")
            .file("src/macos_fallback_quarantine.mm")
            .compile("pressense_mac_download_quarantine");
    }
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos")
        && std::env::var_os("CARGO_FEATURE_MACOS_SPARKLE_QUALIFICATION").is_some()
    {
        sparkle_qualification();
    }
    println!("cargo:rustc-check-cfg=cfg(pressense_hdr_playback)");
    let hdr_playback = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && (std::env::var_os("CARGO_FEATURE_WINDOWS_HDR_PLAYBACK_QUALIFICATION").is_some()
            || ["CARGO_FEATURE_DEVELOPER_WEBHOOKS_TRANSPORT", "CARGO_FEATURE_VERIFIED_APP_UPDATES",
                "CARGO_FEATURE_WINDOWS_TRANSIENT_SETTINGS"]
                .iter().all(|feature| std::env::var_os(feature).is_some()));
    if hdr_playback { println!("cargo:rustc-cfg=pressense_hdr_playback"); }
    println!("cargo:rustc-check-cfg=cfg(pressense_transient)");
    println!("cargo:rustc-check-cfg=cfg(pressense_protected_predecessor_birth)");
    if std::env::var_os("CARGO_FEATURE_WINDOWS_TRANSIENT_SETTINGS").is_some()
        && std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
    {
        println!("cargo:rustc-cfg=pressense_transient");
    }
    println!("cargo:rerun-if-env-changed=PRESSENSE_BUILD_ID");
    println!("cargo:rerun-if-changed=src/brand.rs");
    println!("cargo:rerun-if-changed=../src/calibrated_presence.hpp");
    println!("cargo:rerun-if-changed=../src/calibrated_wire.hpp");
    println!("cargo:rerun-if-changed=../src/calibrated_wire.cpp");
    println!("cargo:rerun-if-changed=../src/radar.hpp");
    cc::Build::new().cpp(true).std("c++20").include("../src")
        .file("../src/calibrated_wire.cpp").compile("pressense_calibration");
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=../src/windows_request.hpp");
        println!("cargo:rerun-if-changed=src/control_windows.cpp");
        println!("cargo:rerun-if-changed=src/view_process_windows.cpp");
        if std::env::var_os("CARGO_FEATURE_WINDOWS_TRANSIENT_SETTINGS").is_some()
            || std::env::var_os("CARGO_FEATURE_VERIFIED_APP_UPDATES").is_some()
        {
            println!("cargo:rerun-if-changed=src/update_verifier_windows.cpp");
            println!("cargo:rerun-if-env-changed=PRESSENSE_UPDATE_VERIFIER_SHA256");
            println!("cargo:rerun-if-env-changed=PRESSENSE_UPDATE_METADATA_SHA256");
            println!("cargo:rerun-if-env-changed=PRESSENSE_UPDATE_ARTIFACT_SHA256");
            cc::Build::new().cpp(true).std("c++20")
                .define("NOMINMAX", None).define("WIN32_LEAN_AND_MEAN", None)
                .define("_WIN32_WINNT", "0x0A00")
                .file("src/update_verifier_windows.cpp").compile("pressense_update_child");
        }
        println!("cargo:rerun-if-env-changed={DISPOSABLE_PIN_ENV}");
        let sealed_pins = std::env::var_os(DISPOSABLE_PIN_ENV);
        if sealed_pins.is_some() {
            assert!(std::env::var_os("CARGO_FEATURE_VERIFIED_APP_UPDATES").is_some()
                && std::env::var("PROFILE").as_deref() == Ok("release")
                && std::env::var("TARGET").as_deref() == Ok("x86_64-pc-windows-msvc"),
                "Frozen Desktop native pins require the protected MSVC x64 Release build");
        }
        if std::env::var_os("CARGO_FEATURE_VERIFIED_APP_UPDATES").is_some() {
            println!("cargo:rerun-if-changed=src/update_desktop_bridge.hpp");
            println!("cargo:rerun-if-changed=src/update_desktop_owner_abi_windows.hpp");
            println!("cargo:rerun-if-changed=src/update_desktop_continuation_windows.hpp");
            println!("cargo:rerun-if-changed=src/update_desktop_bridge.cpp");
            let files = [
                "update_desktop_bridge.cpp", "update_desktop_bridge_presend.cpp",
                "update_bootstrap_windows.cpp", "update_held_candidate_windows.cpp",
                "update_enrollment_windows.cpp", "update_prior_owner_windows.cpp", "update_transaction_windows.cpp",
                "update_ready_windows.cpp", "update_terminal_windows.cpp", "update_owner_enable_windows.cpp", "update_desktop_owner_abi_windows.cpp",
                "update_disposable_desktop_windows.cpp", "update_disposable_desktop_unprovisioned_windows.cpp",
                "update_normal_enable_receipt_windows.cpp", "update_runtime_broker_wake_windows.cpp", "update_runtime_broker_projection_windows.cpp", "update_active_broker_windows.cpp", "update_committed_desktop_bootstrap_windows.cpp", "update_committed_desktop_unprovisioned_windows.cpp",
            ];
            let mut bridge = cc::Build::new();
            bridge.cpp(true).std("c++20").define("NOMINMAX", None)
                .define("WIN32_LEAN_AND_MEAN", None).define("_WIN32_WINNT", "0x0A00");
            for source in files {
                println!("cargo:rerun-if-changed=src/{source}");
                let header = format!("src/{}", source.replace(".cpp", ".hpp"));
                if std::path::Path::new(&header).is_file() {
                    println!("cargo:rerun-if-changed={header}");
                }
                if sealed_pins.is_none() || source != "update_disposable_desktop_unprovisioned_windows.cpp" {
                    bridge.file(format!("src/{source}"));
                }
            }
            let measured_disposable = "src/update_measured_disposable_pins_windows.cpp";
            for source in [measured_disposable, "src/update_measured_first_ingress_windows.hpp",
                "src/update_native_first_issuer_pins.hpp"] {
                println!("cargo:rerun-if-changed={source}");
            }
            if sealed_pins.is_none() {
                bridge.file(measured_disposable);
            }
            if let Some(ref sealed) = sealed_pins {
                let values = disposable_native_pins(sealed.to_str().expect("ASCII frozen Desktop pins"))
                    .expect("Four distinct, canonical, nonzero frozen Desktop native pins");
                let mut provider = cc::Build::new();
                provider.cpp(true).std("c++20").define("NOMINMAX", None)
                    .define("WIN32_LEAN_AND_MEAN", None).define("_WIN32_WINNT", "0x0A00");
                for (name, digest) in DISPOSABLE_PIN_NAMES.into_iter().zip(values) {
                    provider.define(name, format!("\"{digest}\"").as_str());
                }
                provider.file("src/update_disposable_desktop_unprovisioned_windows.cpp")
                    .file(measured_disposable)
                    .compile("pressense_desktop_disposable_provider");
            }
            bridge.compile("pressense_desktop_update_bridge");
            println!("cargo:rustc-link-lib=bcrypt");
        }
        println!("cargo:rerun-if-changed=src/view_peer_windows.cpp");
        println!("cargo:rerun-if-changed=src/oled_windows.cpp");
        println!("cargo:rerun-if-changed=src/oled_playback_cover.hpp");
        println!("cargo:rerun-if-changed=../src/windows_outputs.hpp");
        println!("cargo:rerun-if-changed=src/oled_playback_windows.cpp");
        println!("cargo:rerun-if-changed=src/oled_playback_windows.hpp");
        println!("cargo:rustc-link-lib=windowsapp");
        cc::Build::new().cpp(true).std("c++20")
            .define("NOMINMAX", None).define("WIN32_LEAN_AND_MEAN", None)
            .define("_WIN32_WINNT", "0x0A00")
            .file("src/oled_playback_windows.cpp").compile("pressense_oled_playback");
        println!("cargo:rustc-link-lib=dxva2");
        println!("cargo:rustc-link-lib=dwmapi");
        println!("cargo:rustc-link-lib=gdi32");
        println!("cargo:rustc-link-lib=user32");
        println!("cargo:rustc-link-lib=wtsapi32");
        println!("cargo:rustc-link-lib=advapi32");
        println!("cargo:rustc-link-lib=cfgmgr32");
        for source in ["windows_exact_health.hpp", "windows_exact_health.cpp", "windows_exact_serial.hpp",
            "windows_exact_serial.cpp", "windows_serial_transport.hpp", "windows_health_write.hpp",
            "calibrated_capture_proof.hpp", "calibrated_health.hpp", "presence.hpp", "windows_exact_tune.cpp",
            "windows_exact_tune.hpp", "windows_exact_tune_wire.hpp", "windows_verified_preview.hpp",
            "windows_exact_holdout.cpp", "windows_exact_holdout.hpp"] {
            println!("cargo:rerun-if-changed=../src/{source}");
        }
        cc::Build::new().cpp(true).std("c++20").include("../src")
            .file("src/control_windows.cpp").file("src/oled_windows.cpp").file("src/view_process_windows.cpp").file("src/view_peer_windows.cpp").compile("pressense_control");
        cc::Build::new().cpp(true).std("c++20").include("../src")
            .define("NOMINMAX", None).define("WIN32_LEAN_AND_MEAN", None)
            .define("_WIN32_WINNT", "0x0A00")
            .file("../src/windows_exact_health.cpp").file("../src/windows_exact_serial.cpp")
            .file("../src/windows_exact_tune.cpp").file("../src/windows_exact_holdout.cpp")
            .compile("pressense_setup_health");
        embed_icon();
    }
}

#[cfg(windows)]
fn embed_icon() {
    use std::{env, fs, path::PathBuf};

    let directory = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo build output directory"));
    let icon = directory.join("pressense.ico");
    let source = directory.join("pressense.rc");
    let size: u32 = 32;
    let rgba = brand::render(size, [151, 239, 193], false, true);
    let mask_bytes = size * 4;
    let image_bytes = size * size * 4;
    let resource_bytes = 40 + image_bytes + mask_bytes;

    // An ICO contains BGRA pixels in bottom-up order and a one-bit transparency mask.
    let mut bytes = Vec::new();
    bytes.extend([0, 0, 1, 0, 1, 0, size as u8, size as u8, 0, 0, 1, 0, 32, 0]);
    for value in [resource_bytes, 22, 40, size, size * 2] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend([1, 0, 32, 0]);
    for value in [0, image_bytes + mask_bytes, 0, 0, 0, 0] {
        bytes.extend(value.to_le_bytes());
    }
    let mut masks = Vec::with_capacity(mask_bytes as usize);
    for row in rgba.chunks_exact(size as usize * 4).rev() {
        let mut transparent: u32 = 0;
        for (x, pixel) in row.chunks_exact(4).enumerate() {
            bytes.extend([pixel[2], pixel[1], pixel[0], pixel[3]]);
            if pixel[3] == 0 { transparent |= 1 << (31 - x); }
        }
        masks.extend(transparent.to_be_bytes());
    }
    bytes.extend(masks);
    fs::write(&icon, bytes).expect("write the generated PresSense icon");
    let path = icon.to_string_lossy().replace('\\', "/");
    fs::write(&source, format!("1 ICON \"{path}\"\n")).expect("write Windows icon resource");
    embed_resource::compile(&source, embed_resource::NONE).manifest_required().expect("embed the PresSense launcher icon");
}

fn sparkle_qualification() {
    println!("cargo:rerun-if-env-changed=PRESSENSE_SPARKLE_ARCHIVE");
    println!("cargo:rerun-if-changed=../tools/macos-sparkle/stage_disabled.py");
    println!("cargo:rerun-if-changed=src/sparkle_bridge_macos.m");
    let archive = std::env::var_os("PRESSENSE_SPARKLE_ARCHIVE")
        .map(std::path::PathBuf::from)
        .filter(|path| path.is_absolute())
        .expect("Sparkle qualification requires the exact official archive at an absolute path");
    println!("cargo:rerun-if-changed={}", archive.display());
    let out_dir = std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    let stage = std::process::Command::new("/usr/bin/python3")
        .arg("../tools/macos-sparkle/stage_disabled.py")
        .arg(archive)
        .arg(&out_dir)
        .output()
        .expect("launch pinned Sparkle staging with Apple python3");
    assert!(stage.status.success(), "Sparkle staging failed: {}", String::from_utf8_lossy(&stage.stderr));
    let framework = std::path::PathBuf::from(std::str::from_utf8(&stage.stdout).expect("stage path").trim());
    assert!(framework.starts_with(out_dir.canonicalize().expect("held build root")));
    cc::Build::new()
        .file("src/sparkle_bridge_macos.m")
        .flag("-fobjc-arc")
        .flag(&format!("-F{}", framework.display()))
        .compile("pressense_sparkle_disabled");
    println!("cargo:rustc-link-search=framework={}", framework.display());
    for name in ["Sparkle", "AppKit", "Foundation"] {
        println!("cargo:rustc-link-lib=framework={name}");
    }
    println!("cargo:rustc-link-arg-bin=pressense-desktop=-Wl,-rpath,@loader_path/../Frameworks");
}
