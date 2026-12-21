#!/usr/bin/env bash
# Builds libbemu_droid.so for the app's ABIs into app/src/main/jniLibs (what the Gradle build
# runs before packaging; see ../README.md).
#
#   bemu-droid/rust/build-android.sh [--debug] [ABI...]     (ABIs: arm64-v8a x86_64 armeabi-v7a x86)
#
# BEMU_TARGET_CPU tunes the arm64 library for one CPU (rustc's -C target-cpu, added to the features
# of .cargo/config.toml), e.g. oryon-1 for the Snapdragon 8 Elite's Oryon cores (Realme GT 8 Pro):
# it may crash on other phones. Give it its own CARGO_TARGET_DIR, or it rebuilds the generic one.
#
# Needs cargo-ndk (cargo install cargo-ndk), the Rust targets of the ABIs (rustup target add
# aarch64-linux-android x86_64-linux-android) and the NDK (ANDROID_NDK_HOME, or ANDROID_HOME's ndk/).
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
profile=release
abis=()
for arg in "$@"; do
    case "$arg" in
        --debug) profile=debug ;;
        *) abis+=("$arg") ;;
    esac
done
[ ${#abis[@]} -eq 0 ] && abis=(arm64-v8a x86_64)

if [ -z "${ANDROID_HOME:-}" ]; then
    # Gradle's SDK location when the environment has none
    sdk=$(sed -n 's/^sdk.dir=//p' "$here/../local.properties" 2>/dev/null | head -n 1)
    [ -n "$sdk" ] && export ANDROID_HOME="$sdk"
fi
# The NDK CI tests (newer ones, e.g. Homebrew's, break the bindgen builds), when installed
pinned="${ANDROID_HOME:-}/ndk/27.2.12479018"
[ -d "$pinned" ] && export ANDROID_NDK_HOME="$pinned"
if [ -z "${ANDROID_NDK_HOME:-}" ] && [ -n "${ANDROID_HOME:-}" ] && [ -d "$ANDROID_HOME/ndk" ]; then
    ANDROID_NDK_HOME="$ANDROID_HOME/ndk/$(ls "$ANDROID_HOME/ndk" | sort -V | tail -n 1)"
    export ANDROID_NDK_HOME
fi

cd "$here"
target_dir="${CARGO_TARGET_DIR:-$here/target}"
flags=()
[ "$profile" = release ] && flags+=(--release)
targets=()
for abi in "${abis[@]}"; do targets+=(-t "$abi"); done
if [ -n "${BEMU_TARGET_CPU:-}" ]; then
    # (an array given with --config is appended to the config file's)
    flags+=(--config "target.aarch64-linux-android.rustflags=[\"-C\", \"target-cpu=$BEMU_TARGET_CPU\"]")
fi

cargo ndk "${targets[@]}" -P 26 -o "$here/../app/src/main/jniLibs" build "${flags[@]}"

# Only the app's library (cargo-ndk copies the cdylibs of dependencies too), and the C++ runtime
# that the C++ code of dependencies links to.
sysroot=$(find "$ANDROID_NDK_HOME/toolchains/llvm/prebuilt" -maxdepth 2 -type d -name sysroot | head -n 1)
strip="$(dirname "$sysroot")/bin/llvm-strip"
[ -x "$strip" ] || { echo "NDK llvm-strip not found: $strip" >&2; exit 1; }
for abi in "${abis[@]}"; do
    out="$here/../app/src/main/jniLibs/$abi"
    find "$out" -name '*.so' ! -name libbemu_droid.so -delete
    case "$abi" in
        arm64-v8a) triple=aarch64-linux-android ;;
        armeabi-v7a) triple=arm-linux-androideabi ;;
        x86_64) triple=x86_64-linux-android ;;
        x86) triple=i686-linux-android ;;
    esac
    symbols="$target_dir/android-symbols/$abi"
    mkdir -p "$symbols"
    # cargo-ndk strips the library it copies: the symbols come from cargo's own output
    cp "$target_dir/$triple/$profile/libbemu_droid.so" "$symbols/libbemu_droid.so"
    "$strip" --strip-unneeded "$out/libbemu_droid.so"
    cp "$sysroot/usr/lib/$triple/libc++_shared.so" "$out/"
done
