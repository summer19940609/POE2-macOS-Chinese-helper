#!/bin/bash
# 编译并打包「流放之路2汉化助手.app」到 app/build/
set -e; cd "$(dirname "$0")"
if [ ! -f ../lib/libooz.dylib ] || [ "${REBUILD_OOZ:-0}" = "1" ]; then
  ../ooz/build.sh
fi
V="${POE2ZH_VERSION:-$(/usr/libexec/PlistBuddy -c "Print CFBundleShortVersionString" Info.plist)}"
go build -trimpath -ldflags "-s -w -X main.version=$V" -o build/poe2zh .
A="build/流放之路2汉化助手.app"
rm -rf "$A"; mkdir -p "$A/Contents/MacOS" "$A/Contents/Resources/tools" "$A/Contents/Resources/lib"
cp Info.plist "$A/Contents/Info.plist"
/usr/libexec/PlistBuddy -c "Set :CFBundleShortVersionString $V" "$A/Contents/Info.plist"
cp build/poe2zh "$A/Contents/MacOS/poe2zh"
cp AppIcon.icns "$A/Contents/Resources/"
cp ../tools/*.py "$A/Contents/Resources/tools/"
cp -R ../tools/opencc "$A/Contents/Resources/tools/opencc"
cp ../lib/libooz.dylib "$A/Contents/Resources/lib/"
codesign --force --deep -s - "$A"
echo "OK: app/$A (v$V)"
