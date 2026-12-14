#!/bin/bash
# 一键还原成官方英文原版（支持 Mac 官网独立版与 Steam 版）。
set -u
T="$(cd "$(dirname "$0")/../tools" && pwd)"

detect_game() {
  if [ -n "${1:-}" ]; then
    if [ -f "$1/Content.ggpk" ] && [ -f "$1/Path of Exile 2.app/Contents/MacOS/Path of Exile 2" ]; then
      G="$1"; MODE="standalone"; return 0
    elif [ -f "$1/Bundles2/_.index.bin" ] && [ -f "$1/PathOfExileClient.app/Contents/MacOS/Path of Exile 2" ]; then
      G="$1"; MODE="steam"; return 0
    fi
    return 1
  fi
  for d in "$HOME/Library/Application Support/Path of Exile 2" "/Applications/Path of Exile 2"; do
    if [ -f "$d/Content.ggpk" ] && [ -f "$d/Path of Exile 2.app/Contents/MacOS/Path of Exile 2" ]; then
      G="$d"; MODE="standalone"; return 0
    fi
  done
  local vdf="$HOME/Library/Application Support/Steam/steamapps/libraryfolders.vdf"
  local libs=("$HOME/Library/Application Support/Steam")
  if [ -f "$vdf" ]; then
    while IFS= read -r p; do
      [ -n "$p" ] && libs+=("$p")
    done < <(python3 -c 'import re,sys; print("\n".join(re.findall(r"\"path\"\s+\"([^\"]+)\"", open(sys.argv[1]).read())))' "$vdf" 2>/dev/null)
  fi
  for lib in "${libs[@]}"; do
    local d="$lib/steamapps/common/Path of Exile 2"
    if [ -f "$d/Bundles2/_.index.bin" ] && [ -f "$d/PathOfExileClient.app/Contents/MacOS/Path of Exile 2" ]; then
      G="$d"; MODE="steam"; return 0
    fi
  done
  return 1
}

if ps -axo comm= | grep -q -E '(^|/)Path of Exile 2$'; then
  echo "请先完全退出游戏和启动器。"; read -r -p "按回车关闭窗口" _; exit 1
fi
detect_game "${1:-}" || { echo "找不到《流亡黯道2》游戏目录。"; read -r -p "按回车关闭窗口" _; exit 1; }

if [ "$MODE" = "standalone" ]; then
  STATE=$(python3 -I "$T/state.py" "$G/Content.ggpk" 2>/dev/null)
  if [ "$STATE" = "EN" ]; then
    echo "当前已经是英文原版，不需要还原。"; read -r -p "按回车关闭窗口" _; exit 0
  fi
  [ -f "$G/Content.ggpk.official" ] || { echo "找不到英文原版副本 Content.ggpk.official，无法还原。"; read -r -p "按回车关闭窗口" _; exit 1; }
  rm -f "$G/Content.ggpk.restore.tmp"
  cp -c "$G/Content.ggpk.official" "$G/Content.ggpk.restore.tmp" && mv -f "$G/Content.ggpk.restore.tmp" "$G/Content.ggpk" \
    && echo "✅ 已还原为英文原版。之后可以正常使用官方启动器。" || echo "❌ 还原失败，原文件未改动。"
else
  STATE=$(python3 -I "$T/state.py" "$G" 2>/dev/null)
  if [ "$STATE" = "EN" ]; then
    echo "当前已经是英文原版，不需要还原。"; read -r -p "按回车关闭窗口" _; exit 0
  fi
  BAK="$G/.poe2zh-official"
  [ -f "$BAK/manifest.json" ] || { echo "找不到英文原版备份 .poe2zh-official/manifest.json（可在 Steam 验证游戏文件完整性还原）。"; read -r -p "按回车关闭窗口" _; exit 1; }
  FILES=$(python3 -c 'import json,sys; print("\n".join(json.load(open(sys.argv[1]))["files"]))' "$BAK/manifest.json") || exit 1
  OK=1
  while IFS= read -r rel; do
    [ -z "$rel" ] && continue
    case "$rel" in
      *_.index.bin) cp "$BAK/$rel" "$G/$rel.poe2zh.tmp" && mv -f "$G/$rel.poe2zh.tmp" "$G/$rel" || OK=0 ;;
    esac
  done <<< "$FILES"
  while IFS= read -r rel; do
    [ -z "$rel" ] && continue
    case "$rel" in
      *_.index.bin) continue ;;
    esac
    cp "$BAK/$rel" "$G/$rel.poe2zh.tmp" && mv -f "$G/$rel.poe2zh.tmp" "$G/$rel" || OK=0
  done <<< "$FILES"
  if [ "$OK" = "1" ]; then
    echo "✅ 已还原为英文原版（Steam 版）。"
  else
    echo "❌ 还原过程中出现错误，建议在 Steam 验证游戏文件完整性。"
  fi
fi
read -r -p "按回车关闭窗口" _
