#!/bin/bash
# Native ARM64 source-only compile/link check. No installer or release artifact.
set -euo pipefail
[[ "$(uname -m)" == arm64 && "$GITHUB_EVENT_NAME" == push &&
   "$GITHUB_REF" == refs/heads/qa/macos-fallback-native-module-check &&
   "$GITHUB_REPOSITORY" == JediRhymeTrix/PresSense ]]
[[ "$GITHUB_SHA" =~ ^[0-9a-f]{40}$ && "$(git rev-parse HEAD)" == "$GITHUB_SHA" ]]
root=desktop/src
[[ "$(git hash-object "$root/app_update_fallback_archive.rs")" == f9dba5c3f1e988d861a58c4c7310f333a21de3a2 ]]
[[ "$(git hash-object "$root/app_update_fallback_archive/macos.rs")" == e3a06be9fe9b45fce71b253061ebec7e52e013f4 ]]
[[ "$(git hash-object "$root/macos_fallback_quarantine.mm")" == 758e966bd9354bde5b68c445250f8a9914b86575 ]]
sdk=$(xcrun --sdk macosx --show-sdk-path)
[[ -d "$sdk" ]]
export MACOSX_DEPLOYMENT_TARGET=12.0
rustup toolchain install 1.88.0 --profile minimal
[[ "$(rustc +1.88.0 -vV | sed -n 's/^host: //p')" == aarch64-apple-darwin ]]
work=$(mktemp -d "$RUNNER_TEMP/pressense-darwin-module.XXXXXXXX")
mkdir "$work/src"
cp "$root/app_update_fallback_archive.rs" "$work/src/lib.rs"
cp "$root/app_update_fallback_archive/macos.rs" "$work/src/macos.rs"
cp .github/fixtures/macos-module.Cargo.lock "$work/Cargo.lock"

xcrun --sdk macosx clang++ -arch arm64 -mmacosx-version-min=12.0 -isysroot "$sdk" \
    -std=c++20 -fobjc-arc -Werror=return-type -c "$root/macos_fallback_quarantine.mm" \
    -o "$work/quarantine.o"
xcrun ar crs "$work/libpressense_quarantine.a" "$work/quarantine.o"

cat >"$work/Cargo.toml" <<'TOML'
[package]
name="pressense-mac-fallback-model"
version="0.0.0"
edition="2021"
[features]
mac_model=[]
linux_model=[]
[dependencies]
tar={version="=0.4.47",default-features=false}
flate2="=1.1.11"
sha2="=0.10.9"
tempfile="=3.27.0"
rustix={version="=1.1.6",features=["fs","process"]}
hex="=0.4.3"
TOML
cat >"$work/build.rs" <<'RS'
fn main() {
    let root = std::env::var("CARGO_MANIFEST_DIR").expect("fixture path");
    println!("cargo:rustc-link-search=native={root}");
    println!("cargo:rustc-link-lib=static=pressense_quarantine");
    println!("cargo:rustc-link-lib=dylib=c++");
    println!("cargo:rustc-link-lib=framework=Foundation");
    println!("cargo:rustc-link-lib=framework=CoreServices");
}
RS
cat >>"$work/src/lib.rs" <<'RS'

#[cfg(test)]
mod hosted_arm64_probe {
    use std::ffi::{c_char,c_int,c_void};

    unsafe extern "C" {
        fn ps_fallback_mac_quarantine(parent:c_int,item:c_int,leaf:*const c_char,
            tag:*const c_char,verify_only:c_int,live:unsafe extern "C" fn(*mut c_void)->c_int,
            context:*mut c_void) -> c_int;
    }

    unsafe extern "C" fn active(_: *mut c_void)->c_int { 1 }

    #[test]
    fn real_manual_bridge_links_and_denies_no_held_target() {
        let mut dummy=0u8;
        // No file exists or can change; exercise the actual linked native ABI
        // in verify-only mode, not the downloaded-app runtime.
        let result=unsafe{ps_fallback_mac_quarantine(-1,-1,c"PresSense.app".as_ptr(),
            c"v0.2.0-alpha.18".as_ptr(),1,active,(&mut dummy as *mut u8).cast())};
        assert_eq!(result,0);
    }
}
RS
cargo +1.88.0 test --locked --manifest-path "$work/Cargo.toml" \
    --target aarch64-apple-darwin hosted_arm64_probe:: -- --nocapture
echo "Source-only native denial passed; collecting positive synthetic archive and held object readback."
cargo +1.88.0 test --locked --manifest-path "$work/Cargo.toml" \
    --target aarch64-apple-darwin quarantines_ -- --ignored --nocapture --test-threads=1 \
    | tee "$work/positive.stdout"
grep -Fx 'test macos::quarantines_held_synthetic_files_without_changing_executability ... ok' "$work/positive.stdout"
grep -Fx 'test tests::quarantines_synthetic_strict_mac_archive ... ok' "$work/positive.stdout"
echo "Both source-only synthetic native quarantine probes passed; not full-app or package qualification."
