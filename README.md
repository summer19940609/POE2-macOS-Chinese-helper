# 流放之路 2 汉化助手（macOS）

把 **Mac 版《流放之路 2》（Path of Exile 2，支持 Steam 版与 GGG 官网独立版）** 切换为 **PC 版官方繁体中文 1:1 译文** 或 **OpenCC 等长繁转简（简体中文）**，并提供备份校验、过滤器中文化、画面预设、`.ini` 增强开关与剧情路线辅助。

Mac 版客户端资源包内本身就带有完整的官方繁中译文表，只是程序限制无法在界面里选择。本工具把这些官方译文安全地换到英文资源位上（简中模式通过内置 OpenCC 等长词典转换并保留指针完整性），不是机翻。

![汉化效果](docs/showcase.png)

## 核心功能

### 汉化与安全
- **繁中 / 简中双目标切换**：支持 1:1 官方繁体中文，以及内置 `OpenCC` 等长繁转简的简体中文（启用游戏自带 `Noto Sans SC` 字体并保留 `Noto Sans CJK TC` 回退）。
- **简中补丁可选项**：加粗字体（`NotoSansSC-SemiBold`）、主线任务 `★★` 前置标注（仅 `type=0`）、常用术语微调词典（等长替换少量台译）、任务追踪字号（标准 / 偏大 / 大号）。
- **Steam 版与外接硬盘原生支持**：自动解析 `libraryfolders.vdf`，同时支持 **APFS 与 exFAT 外接硬盘**；仅备份和替换 `Bundles2/_.index.bin` 与单个目标分包（备份约 145 MB），全部校验通过后才原子写入。
- **官网独立版支持**：通过 APFS 克隆备份 `Content.ggpk.official`，在 `.patchtest` 副本打补丁并核对通过后替换；启动时带 `--nopatch` 参数跳过更新核对。
- **极速状态识别与汉化流水线**：
  - `tools/state.py` 通过 20 字节对齐哈希定位直接读取两个关键文件，启动状态识别约 **0.22–0.24 秒**（较全量索引解析提速约 23×）。
  - Steam 模式采用「顺序读压缩包 + 4 线程内存并行解压 `libooz`」与按需路径解码，完整生成 + 全面校验约 **33 秒**（实测同参数从 `59.2s` 降至 `33.0s`，结果 SHA-256 逐字节一致）。
- **预检、备份校验与更新守卫**：
  - 汉化前自动执行只读兼容性预检（目录、工具、Python、磁盘空间、备份状态），也可手动点击「预检」查看。
  - 备份时记录 `backup_meta.json` 与版本信息；支持「校验备份」只读核对完整性，以及游戏更新覆盖汉化后的「一键重新汉化」提醒。
  - 首帧直接读取本地版本与磁盘缓存（`gamever_cache.json`），后台并行联网检测 GGG 官方补丁服务器，版本未变时跳过重复 `HEAD` 请求。
- **应用内自动更新**：启动时查询 GitHub Releases，支持一键下载 `poe2zh-macos-arm64.zip`、校验 `SHA256SUMS.txt` 并重启更新，也可手动下载 DMG。

### 控制台与 `.ini` 设置
- **淡蓝白双栏控制台（`1000×750`）**：
  - 顶部通栏 **2 行终端输出条**，配备统一线框图标（日志体检、取消、复制、展开），点击 `⤢` 可弹出大尺寸实时同步终端弹框（`Esc` 或点遮罩关闭）。
  - 左栏集中汉化控制（状态、繁/简切换、一键汉化/还原/进入游戏、简中补丁选项、常用站点快捷入口）；右栏集中 `.ini` 设置（画面预设、双语/界面开关、Tab 地图参数）。
- **Mac 画面预设（自动备份、可一键恢复）**：默认高亮 `M4 保帧优化`（1080p + MetalFX Quality、关全局光照/低阴影/低光源/低水面、动态分辨率保 60、材质中 + 8x 过滤、低声音通道/关混响、关震屏/镜头旋转、bloom 0.25、过滤物品完全隐藏、大号粉色光标、低血闪烁、时钟），另提供 `保 60 帧 (1080p)`、`清晰 2K`、`恢复备份`。
- **双语、界面与体验开关**：
  - 物品英文原名、技能英文原名、精简 F1 面板（`single` 单行模式）。
  - 6 项独立体验开关 + `一键推荐`：头顶血蓝条、血球数值、常驻插槽、光环图标、切后台静音、三重缓冲（默认开启）。
  - **高对比 Tab 地图 + 自定义参数**：提供「地形」「地图」两个 `0–1` 数值输入框（回车或点「应用」写入），按实测游戏内映射对齐：
    - `minimap_geometry_alpha` = **地形透明度**（推荐 `0.15`）
    - `minimap_walkability_alpha` = **地图透明度**（推荐 `1`）
- **其他工具开关**：仓库中也包含个人定位标记颜色/尺寸调整脚本（`patch_marker_gold.py`、`patch_marker_size.py`，均独立备份可还原）及一个未在运行中游戏验证、存在服务条款风险的实验性着色器脚本（`patch_fullmap.py`，默认关闭）。

### 官方物品过滤器（`.filter`）
- 支持一键下载 **NeverSink 0-SOFT ～ 6-UBER-PLUS-STRICT** 或导入本地 `.filter` 文件到 `Preferences/ItemFilters/`。
- **自动中文化适配**：`tools/translate_filter.py` 读取英文原版备份与当前汉化包（优先 `.datcl64` UTF-32LE 表），自动转换过滤器里的 `BaseType` / `Class` 等匹配词，避免因中文客户端校验失败报错。
- **NeverSink 版本检测**：记录本地 Release tag 与日期，远程最新版缓存 6 小时；已是最新显示绿色，有更新或未记录显示黄色。

### 剧情助手（第 1–6 幕）
- 数据参考 [domistae/poe2-leveling](https://github.com/domistae/poe2-leveling)（MIT），结合官方简体中文区域名。
- 只读监听 `Cache/Logs/Client.txt` 自动识别当前区域，支持章节切换、`仅永久奖励` 筛选、`跟随区域`、`定位当前`（自动居中）、勾选进度与 `重置本幕`。
- 单层全高滚动布局（切换至「剧情」页自动隐藏顶部终端条），首行固定幕数切换与筛选按钮。

> 注：早期 `docs/screenshots/` 中保留了旧版界面截图，仅供参考；当前版本（`v1.0.59`）已切换为淡蓝白紧凑双栏布局。

## 系统要求与安装

- **系统要求**：Apple Silicon Mac，macOS 12 或更高版本，已安装 Steam 版或 GGG 官网独立版《流放之路 2》（Steam 版支持 APFS / exFAT 外接硬盘）。
- **安装步骤**：
  1. 到 [Releases](https://github.com/summer19940609/POE2-macOS-Chinese-helper/releases) 下载 `流放之路2汉化助手.dmg`。
  2. 双击打开，将「流放之路2汉化助手」拖入「应用程序」。
  3. 首次打开若 macOS 提示"Apple 无法验证……"（未购买苹果公证签名），点「完成」后任选其一放行（只需一次）：
     - 「系统设置」→「隐私与安全性」→ 底部点 **「仍要打开」**。
     - 或在终端执行：`xattr -dr com.apple.quarantine "/Applications/流放之路2汉化助手.app"`
  4. 汉化依赖 macOS 命令行开发者工具里的 `python3`。若首次弹出安装提示，点「安装」，装完点助手右上角「重新检测」。

## 使用方法

1. **完全退出游戏**（Steam 版无需退出 Steam；修改 `.ini` 预设与开关也需先退出游戏，否则游戏退出时会覆盖）。
2. 打开助手，在左栏选目标语言（`繁中` / `简中`）与简中可选项。
3. 点击 **一键汉化**，等待终端输出出现 `✅`（Steam 版约 33 秒）。
4. 点击 **进入游戏** 启动。登录界面的语言请保持 **English**（汉化替换的正是英文资源位）。

**游戏更新后**：Steam 或官网更新还原成英文后，助手会自动提示，再点一次「一键重新汉化」即可。若从中文版升级前需要还原，点「还原英文」即可恢复。

## 工作原理

1. Mac 版与 PC 版共享 `data/balance/traditional chinese/` 下的官方繁中文本表（当前版本共 478 张）以及 `data/statdescriptions/*.csd`。
2. **官网独立版**用 APFS 克隆备份 `Content.ggpk.official` 并在 `.patchtest` 副本上修改；**Steam 版**直接输出到 `.poe2zh.patchtest`，核对全部通过后备份原版 2 个文件至 `.poe2zh-official/` 再原子替换进 `Bundles2/`。
3. 补丁流程依次完成：替换英文表（简中模式执行 OpenCC 等长繁转简并跳过会破坏指针的二进制字段）→ 按官方繁中 `uisettings` 合并字体配置（可选加粗与任务追踪字号）→ 替换 `.csd` 文本 → 修正 ASCII 后的全角标点防方框 → 用 raw bundle 打包并回填索引。
4. `verify_tw.py` 独立核对路径与文件数、全部表内容、0 指针损坏、主线 `★★` 标注、`uisettings.xml` 字体继承规则、随机 12 个未改动分包逐字节一致性以及分包可解压性；只有输出 `OVERALL: PASS` 才会替换正式文件。

## 常见问题

| 提示 / 现象 | 原因与处理 |
|---|---|
| 缺少「命令行开发者工具」 | 在弹窗点「安装」或运行 `xcode-select --install`，完成后点右上角刷新。 |
| 没有权限读取游戏文件 | 外接硬盘权限：系统设置 → 隐私与安全性 → 文件与文件夹，允许本软件访问「可移除的宗卷」。 |
| 过滤器加载报错（找不到某基础类型） | 游戏被汉化为中文后需使用中文名匹配；到「过滤器」页重新下载 NeverSink 或点击对应过滤器的「转中文」。 |
| 修改 `.ini` 后进游戏没生效 | 修改时游戏仍在运行，或改错了滑块映射；请确认已退出游戏再应用，且 **`地形` = `minimap_geometry_alpha`、`地图` = `minimap_walkability_alpha`**。 |
| 游戏玩一会儿闪退 | 常见为官方 Mac 客户端问题（如 `MetalKit` 场景切换崩溃或 `Network::DeserialisationFailure`）。网络反序列化问题可尝试 `/dnd` 并关闭世界/交易频道；磁盘损坏可先用 Steam 验证完整性。 |
| 打补丁失败 / 核对未通过 | 未通过校验前不会改动游戏文件；请保存 `~/Library/Logs/PoE2-zh-helper/最近一次汉化.log` 反馈到 Issues。 |

## 从源码构建

需要 Xcode 命令行工具（`clang`）和 Go `1.27.3` 或更高版本。

```bash
git clone https://github.com/summer19940609/POE2-macOS-Chinese-helper.git
cd POE2-macOS-Chinese-helper
./app/build.sh       # 编译 ooz 解压库（-O0）与 .app → app/build/流放之路2汉化助手.app
./app/make_dmg.sh    # 编译并打包 DMG → dist/流放之路2汉化助手.dmg
```

常用测试命令：

```bash
python3 -m py_compile tools/*.py
cd app && go vet ./... && go test ./...
```

如果不使用图形界面，也可以运行 `scripts/` 下的 `.command` 脚本（`一键汉化.command`、`启动游戏（繁中）.command`、`还原英文.command`）。

## 目录结构

```text
app/                        图形界面与后端服务（Go 1.27.3 + mygo WebView）
  main.go                   路径识别、状态检查、版本缓存、汉化/还原/启动编排
  extras.go                 补丁选项、.ini 预设/开关/Tab 地图参数、过滤器与日志体检
  guard.go                  游戏更新检测、备份元数据与校验、兼容性预检
  campaign.go               剧情进度数据与只读 Client.txt 区域追踪
  updater.go                GitHub Releases 检查与应用内自更新
  build.sh / make_dmg.sh    编译 .app 与打包 DMG
  web/
    index.html              淡蓝白双栏界面、终端弹框、过滤器与剧情视图
    campaign.json           第 1–6 幕剧情路线数据（参考 poe2-leveling）
    fonts/ img/ snd/        上游保留的静态资源目录
tools/                      Python 工具（仅依赖标准库 + libooz.dylib）
  patch_tw.py               生成繁中/简中补丁（仅写入 .patchtest）
  verify_tw.py              只读全面核对补丁安全性与完整性
  state.py                  快速读取游戏当前语言状态（EN / ZH / ZHS）
  poeidx.py / poeget.py     GGPK / Bundles2 索引与分包读取
  uimerge.py                合并官方繁中 uisettings.xml 字体配置
  opencc_t2s.py / opencc/   OpenCC 等长繁转简转换器与词典（Apache-2.0）
  translate_filter.py       物品过滤器自动繁/简中文化（优先 .datcl64）
  patch_marker_gold.py      个人小地图标记亮金色补丁（独立备份）
  patch_marker_size.py      个人小地图标记放大补丁（独立备份）
  patch_fullmap.py          仓库内既有实验性着色器脚本（未验证，有 ToS 风险）
  fsb2ogg.py                上游音效提取工具
ooz/                        Oodle Kraken 解压源码（GPL-3.0，必须保持 -O0）
scripts/                    命令行版 .command 快捷脚本
docs/                       展示图、安装说明与历史截图
.github/workflows/          Release 自动打包与上游 tools 同步工作流
```

## 致谢

- 上游项目：[amesterdamcat/POE2-macOS-Chinese-helper](https://github.com/amesterdamcat/POE2-macOS-Chinese-helper)
- [ooz](https://github.com/powzix/ooz)（Powzix，GPL-3.0）：Oodle Kraken 解压实现（必须以 `-O0` 编译，开启优化会静默输出错误数据）。
- [mygo](https://github.com/egoist/mygo)：Go 桌面 WebView 框架。
- [OpenCC](https://github.com/BYVoid/OpenCC)（Apache-2.0）：繁转简词典数据。
- [domistae/poe2-leveling](https://github.com/domistae/poe2-leveling)（MIT）：第 1–6 幕剧情路线参考数据。
- [NeverSink-PoE2litefilter](https://github.com/NeverSinkDev/NeverSink-PoE2litefilter)：官方物品过滤器来源。

## 免责声明

本项目是玩家制作的非官方工具，与 Grinding Gear Games（GGG）及其代理商无任何关联，也未经其认可。

- 修改本地游戏资源包或着色器可能违反游戏服务条款。使用者须自行判断并承担一切风险，包括但不限于账号处分、游戏异常和数据损失。
- 本软件按"现状"提供，不作任何明示或暗示的保证。作者不对因使用或无法使用本软件造成的任何直接或间接损失负责。
- 游戏译文、字体、美术等素材版权归 GGG 及其他原权利人所有。

## 许可证

代码以 [GPL-3.0](LICENSE) 发布（因包含 GPL-3.0 的 `ooz`）。游戏素材不在此许可证范围内，OpenCC 词典遵循 Apache-2.0。
