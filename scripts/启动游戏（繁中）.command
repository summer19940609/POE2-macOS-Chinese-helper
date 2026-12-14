#!/bin/bash
# 启动繁中版游戏（官网独立版跳过更新核对；Steam 版直接通过 Steam 协议启动）。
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
  echo "游戏或启动器已经在运行。"; read -r -p "按回车关闭窗口" _; exit 0
fi
detect_game "${1:-}" || { echo "找不到《流亡黯道2》游戏目录。"; read -r -p "按回车关闭窗口" _; exit 1; }

if [ "$MODE" = "steam" ]; then
  STATE=$(python3 -I "$T/state.py" "$G" 2>/dev/null)
  if [ "$STATE" != "ZH" ]; then
    echo "当前不是繁中（可能刚被 Steam 更新还原了）。请先双击「一键汉化.command」。"
    read -r -p "按回车关闭窗口" _; exit 1
  fi
  echo "正在通过 Steam 启动繁中版……"
  open "steam://rungameid/2694490"
  exit 0
fi

STATE=$(python3 -I "$T/state.py" "$G/Content.ggpk" 2>/dev/null)
if [ "$STATE" != "ZH" ]; then
  echo "当前不是繁中（可能刚被启动器更新还原了）。"
  echo "请先双击「一键汉化.command」，再用本脚本启动。"
  read -r -p "按回车关闭窗口" _; exit 1
fi
echo "正在启动（繁中）……出现 Connecting… 时点右下角 Launch。这个窗口可以最小化，不要关闭。"
exec "$G/Path of Exile 2.app/Contents/MacOS/Path of Exile 2" --nopatch
