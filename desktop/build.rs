#[cfg(windows)]
#[path = "src/brand.rs"]
mod brand;

fn main() {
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
        println!("cargo:rerun-if-changed=src/oled_windows.cpp");
        println!("cargo:rerun-if-changed=../src/windows_outputs.hpp");
        println!("cargo:rustc-link-lib=dxva2");
        println!("cargo:rustc-link-lib=dwmapi");
        println!("cargo:rustc-link-lib=gdi32");
        println!("cargo:rustc-link-lib=user32");
        println!("cargo:rustc-link-lib=wtsapi32");
        println!("cargo:rustc-link-lib=advapi32");
        cc::Build::new().cpp(true).std("c++20").include("../src")
            .file("src/control_windows.cpp").file("src/oled_windows.cpp").compile("pressense_control");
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
