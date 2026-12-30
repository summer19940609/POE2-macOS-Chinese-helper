# 流放之路 2 汉化助手（macOS）

将 macOS 版《流放之路 2》（Steam 版与 GGG 官网独立版）切换为**官方繁体中文**或 **OpenCC 简体中文**，并提供画面优化、物品过滤器中文化与剧情路线辅助。

> 客户端资源包内本就带有完整官方繁中译文，本工具仅将其安全替换到英文资源位（简中通过内置 OpenCC 等长转换），非机翻；修改前自动备份并逐项校验，可随时还原。

## 主要功能

- **繁简汉化与安全还原**：支持官方繁体中文与简体中文（可选字体加粗、任务字号、主线 `★★` 标注及术语微调）；支持 APFS / exFAT 外接硬盘，写入前自动预检与校验，游戏更新后可一键重新汉化或还原英文。
- **画面与 `.ini` 设置**：内置 `M4 保帧优化` / `清晰 2K` 画面预设、物品/技能双语原名、常用体验开关、Tab 地图参数（`地形` / `地图` 透明度）与定位标记调整，自动备份可恢复；实验性风险功能默认关闭。
- **物品过滤器中文化**：一键下载 NeverSink 过滤器或导入本地 `.filter`，自动将匹配词转为中文，避免客户端校验报错。
- **剧情助手与兼容**：第 1–6 幕路线辅助（只读监听 `Client.txt` 自动识别区域，支持主线与永久奖励筛选）；提供已知 Mac 闪退兼容开关。

## 安装与使用

**系统要求**：Apple Silicon Mac，macOS 12+，已安装 Steam 版或官网独立版《流放之路 2》。

1. **安装**：从 [Releases](https://github.com/summer19940609/POE2-macOS-Chinese-helper/releases) 下载 `poe2zh-macos-arm64.dmg`，拖入「应用程序」。首次打开若提示未公证，点「完成」后在 **系统设置 → 隐私与安全性** 点 **「仍要打开」**，或执行：
   ```bash
   xattr -dr com.apple.quarantine "/Applications/流放之路2汉化助手.app"
   ```
2. **汉化**：完全退出游戏 → 选择 `繁中` / `简中` 与可选项 → 点击 **一键汉化**，等待出现 `✅`（Steam 版约 33 秒）。
3. **启动**：点击 **进入游戏** 启动（登录界面语言保持 **English**）。游戏更新还原成英文后，按提示点 **一键重新汉化** 即可；修改 `.ini` 预设或开关也需先完全退出游戏。

## 常见问题

| 现象 | 处理方式 |
|---|---|
| 无法读取外接硬盘 | **系统设置 → 隐私与安全性 → 文件与文件夹**，允许本应用访问「可移除的宗卷」。 |
| 过滤器加载报错 | 到「过滤器」页重新下载 NeverSink 或点击对应过滤器的 **转中文**。 |
| `.ini` 修改未生效 | 确认修改前已退出游戏；`地形` = `minimap_geometry_alpha`，`地图` = `minimap_walkability_alpha`。 |
| 游戏闪退 | 可开启「闪退兼容」开关；其余多为官方 Mac 客户端或网络问题（可尝试 `/dnd` 关频道或 Steam 验证完整性）。 |
| 补丁或校验失败 | 校验未过不会改动游戏文件，请携带 `~/Library/Logs/PoE2-zh-helper/最近一次汉化.log` 反馈到 Issues。 |

## 从源码构建

需要 Xcode 命令行工具（`clang`）与 Rust stable：

```bash
git clone https://github.com/summer19940609/POE2-macOS-Chinese-helper.git
cd POE2-macOS-Chinese-helper
./rust-app/build.sh
```

## 致谢与声明

- **致谢**：[amesterdamcat/POE2-macOS-Chinese-helper](https://github.com/amesterdamcat/POE2-macOS-Chinese-helper)（上游）、[ooz](https://github.com/powzix/ooz)（GPL-3.0）、[GPUI](https://github.com/zed-industries/zed)、[OpenCC](https://github.com/BYVoid/OpenCC)（Apache-2.0）、[domistae/poe2-leveling](https://github.com/domistae/poe2-leveling)（MIT）、[NeverSink-PoE2litefilter](https://github.com/NeverSinkDev/NeverSink-PoE2litefilter)。
- **免责声明**：本工具为玩家自制非官方工具，与 GGG 无关。修改本地游戏资源可能违反服务条款，一切风险由使用者自行承担；软件按“现状”提供，游戏素材版权归原权利人所有。
- **许可证**：代码以 [GPL-3.0](LICENSE) 发布（游戏素材除外，OpenCC 词典遵循 Apache-2.0）。
