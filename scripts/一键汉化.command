#!/bin/bash
# 一键把流亡黯道2（支持 Mac 官网独立版与 Steam 版，含外接硬盘）切换成繁体中文。
set -u
T="$(cd "$(dirname "$0")/../tools" && pwd)"
mkdir -p "$HOME/Library/Logs/PoE2-zh-helper"; LOG="$HOME/Library/Logs/PoE2-zh-helper/最近一次汉化.log"
fail() { echo; echo "❌ $1"; echo "（游戏文件没有被改动。日志：$LOG）"; read -r -p "按回车关闭窗口" _; exit 1; }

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

echo "== 流亡黯道2 繁中汉化 =="
if ps -axo comm= | grep -q -E '(^|/)Path of Exile 2$'; then
  fail "请先完全退出游戏和启动器，再双击运行。"
fi
detect_game "${1:-}" || fail "找不到《流亡黯道2》游戏目录（官网版或 Steam 版）。可把游戏目录作为参数传入。"
echo "检测到 [$MODE]：$G"

if [ "$MODE" = "standalone" ]; then
  echo "检查当前状态……"
  STATE=$(python3 -I "$T/state.py" "$G/Content.ggpk" 2>>"$LOG") || fail "读取 Content.ggpk 失败"
  if [ "$STATE" = "EN" ]; then
    echo "当前是英文（官方原版），先保存一份英文原版副本（APFS 克隆，几乎不占空间）……"
    rm -f "$G/Content.ggpk.official.tmp"
    cp -c "$G/Content.ggpk" "$G/Content.ggpk.official.tmp" || fail "克隆英文原版失败"
    mv -f "$G/Content.ggpk.official.tmp" "$G/Content.ggpk.official"
  else
    [ -f "$G/Content.ggpk.official" ] || fail "当前已经是繁中，但找不到英文原版副本 Content.ggpk.official"
    echo "当前已经是繁中，将基于英文原版副本重新生成一次。"
  fi

  echo "生成繁中测试副本并打补丁……（约 1 分钟）"
  rm -f "$G/Content.ggpk.patchtest"
  cp -c "$G/Content.ggpk.official" "$G/Content.ggpk.patchtest" || fail "克隆测试副本失败"
  if ! python3 -I "$T/patch_tw.py" "$G/Content.ggpk.patchtest" >"$LOG" 2>&1; then
    rm -f "$G/Content.ggpk.patchtest"; fail "打补丁失败（可能是游戏大改版，需要更新汉化工具）"
  fi
  echo "核对补丁……"
  if ! python3 -I "$T/verify_tw.py" "$G/Content.ggpk.patchtest" "$G/Content.ggpk.official" >>"$LOG" 2>&1 \
     || ! grep -q "OVERALL: PASS" "$LOG"; then
    rm -f "$G/Content.ggpk.patchtest"; fail "核对没通过，已放弃这次补丁"
  fi
  mv -f "$G/Content.ggpk.patchtest" "$G/Content.ggpk" || fail "替换 Content.ggpk 失败"
  echo
  echo "✅ 已切换为繁体中文（官网版）。"
  echo "   请用「启动游戏（繁中）.command」启动，不要用官方启动器（它会把汉化还原）。"
else
  BAK="$G/.poe2zh-official"
  STG="$G/.poe2zh.patchtest"
  echo "检查当前状态（Steam 版）……"
  STATE=$(python3 -I "$T/state.py" "$G" 2>>"$LOG") || fail "读取 Steam 游戏索引失败"
  SRC=""
  if [ "$STATE" = "ZH" ]; then
    [ -f "$BAK/manifest.json" ] || fail "当前已经是繁中，但找不到英文原版备份 .poe2zh-official/manifest.json。请先在 Steam 验证游戏文件完整性。"
    SRC="$BAK"
    echo "当前已经是繁中，将基于英文原版备份重新生成一次。"
  else
    echo "当前是英文原版，将在核对通过后备份原版索引与目标分包（约 145 MB，兼容 exFAT）。"
  fi

  echo "生成繁中补丁到临时目录……（约 30～60 秒）"
  rm -rf "$STG"
  if [ -n "$SRC" ]; then
    python3 -I "$T/patch_tw.py" --steam "$G" "$STG" "$SRC" >"$LOG" 2>&1 || { rm -rf "$STG"; fail "打补丁失败"; }
    echo "核对补丁……"
    python3 -I "$T/verify_tw.py" --steam "$G" "$STG" "$SRC" >>"$LOG" 2>&1 || { rm -rf "$STG"; fail "核对没通过，已放弃这次补丁"; }
  else
    python3 -I "$T/patch_tw.py" --steam "$G" "$STG" >"$LOG" 2>&1 || { rm -rf "$STG"; fail "打补丁失败"; }
    echo "核对补丁……"
    python3 -I "$T/verify_tw.py" --steam "$G" "$STG" >>"$LOG" 2>&1 || { rm -rf "$STG"; fail "核对没通过，已放弃这次补丁"; }
  fi
  grep -q "OVERALL: PASS" "$LOG" || { rm -rf "$STG"; fail "核对没通过，已放弃这次补丁"; }

  FILES=$(python3 -c 'import json,sys; print("\n".join(json.load(open(sys.argv[1]))["files"]))' "$STG/manifest.json") || { rm -rf "$STG"; fail "读取补丁清单失败"; }
  if [ "$STATE" = "EN" ]; then
    echo "保存英文原版备份……"
    rm -rf "$BAK"
    while IFS= read -r rel; do
      [ -z "$rel" ] && continue
      mkdir -p "$(dirname "$BAK/$rel")"
      cp "$G/$rel" "$BAK/$rel" || { rm -rf "$BAK" "$STG"; fail "备份 $rel 失败"; }
    done <<< "$FILES"
    cp "$STG/manifest.json" "$BAK/manifest.json" || { rm -rf "$BAK" "$STG"; fail "写入备份清单失败"; }
  fi

  echo "写入繁中文件到 Steam 目录……"
  INDEX_REL=""
  while IFS= read -r rel; do
    [ -z "$rel" ] && continue
    case "$rel" in
      *_.index.bin) INDEX_REL="$rel"; continue ;;
    esac
    cp "$STG/$rel" "$G/$rel.poe2zh.tmp" && mv -f "$G/$rel.poe2zh.tmp" "$G/$rel" || { rm -rf "$STG"; fail "写入 $rel 失败"; }
  done <<< "$FILES"
  if [ -n "$INDEX_REL" ]; then
    cp "$STG/$INDEX_REL" "$G/$INDEX_REL.poe2zh.tmp" && mv -f "$G/$INDEX_REL.poe2zh.tmp" "$G/$INDEX_REL" || { rm -rf "$STG"; fail "写入 $INDEX_REL 失败"; }
  fi
  rm -rf "$STG"
  echo
  echo "✅ 已切换为繁体中文（Steam 版）。"
  echo "   可直接通过 Steam 启动游戏；Steam 更新游戏后重新双击一次本脚本即可。"
fi
read -r -p "按回车关闭窗口" _
