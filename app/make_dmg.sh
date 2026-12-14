#!/bin/bash
# 编译并打包 DMG 到 dist/流放之路2汉化助手.dmg
set -e; cd "$(dirname "$0")"; ./build.sh
D=$(mktemp -d); cp -R "build/流放之路2汉化助手.app" "$D/"; ln -s /Applications "$D/应用程序"
cp ../docs/安装说明.txt "$D/"
mkdir -p ../dist; rm -f ../dist/流放之路2汉化助手.dmg
hdiutil create -volname "流放之路2汉化助手" -srcfolder "$D" -ov -format UDZO ../dist/流放之路2汉化助手.dmg >/dev/null
rm -rf "$D"; echo "OK: dist/流放之路2汉化助手.dmg"
