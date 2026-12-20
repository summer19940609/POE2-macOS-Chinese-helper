#!/bin/bash
# 编译 Oodle Kraken 解压库（ooz）为 lib/libooz.dylib。
# 注意：必须用 -O0，开启优化后会静默解出错误数据。
set -e; cd "$(dirname "$0")"; mkdir -p ../lib
clang++ -arch arm64 -mmacosx-version-min=13.0 -std=c++17 -O0 -fno-strict-aliasing -fsigned-char -dynamiclib -fPIC kraken_core.cpp stubs.cpp -o ../lib/libooz.dylib
echo "OK: lib/libooz.dylib"
