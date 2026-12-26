#!/bin/bash
# 编译并打包纯原生 Rust/egui 版「流放之路2汉化助手.app」到 rust-app/build/
# 所有补丁/解压/繁转简/过滤器引擎已原生静态编入 poe2zh 二进制，无需携带 Python 脚本或外部 dylib。
set -euo pipefail
cd "$(dirname "$0")"

export PATH="$HOME/.cargo/bin:$PATH"

V="${POE2ZH_VERSION:-$(/usr/libexec/PlistBuddy -c "Print CFBundleShortVersionString" ../app/Info.plist)}"
cargo build --release

A="build/流放之路2汉化助手.app"
rm -rf "$A"
mkdir -p "$A/Contents/MacOS" "$A/Contents/Resources"

cp ../app/Info.plist "$A/Contents/Info.plist"
/usr/libexec/PlistBuddy -c "Set :CFBundleShortVersionString $V" "$A/Contents/Info.plist"
cp target/release/poe2zh "$A/Contents/MacOS/poe2zh"
cp ../app/AppIcon.icns "$A/Contents/Resources/"

codesign --force --deep -s - "$A"
echo "OK: rust-app/$A (v$V · zero-python native binary)"
