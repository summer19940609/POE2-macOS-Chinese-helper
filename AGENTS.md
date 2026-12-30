# 构建即发布

用户说「构建」「重新构建」「打包」时，一次做完下面全部步骤。不要只编译，不要停下来问要不要替换、提交、打 tag 或发 Release。

仓库：`summer19940609/POE2-macOS-Chinese-helper`。当前发布分支是 `rust版本`。应用内更新只认标签或标题里带 `rust` 的 Release。标签用 `rust-vX.Y.Z`，不要再推 `vX.Y.Z`，否则 GitHub Actions 会再打一份。

## 1. 版本号加一档

同时改这三处，补丁号加 1（例如 `1.0.67` → `1.0.68`）：

- `rust-app/Cargo.toml` 的 `version`
- `rust-app/Cargo.lock` 里 `name = "poe2zh"` 那一项的 `version`
- `rust-app/Info.plist` 的 `CFBundleShortVersionString`

`CFBundleVersion` 的整数也加 1。

## 2. 编译并打包

在 `rust-app/` 执行 `./build.sh`。成功后再打安装包到 `dist/`（该目录被 git 忽略，不要提交）：

```bash
ditto -c -k --sequesterRsrc --keepParent "rust-app/build/流放之路2汉化助手.app" dist/poe2zh-macos-arm64.zip
# 临时目录放入 .app 和「应用程序」替身，再：
hdiutil create -volname "流放之路2汉化助手" -srcfolder "$D" -ov -format UDZO dist/poe2zh-macos-arm64.dmg
(cd dist && shasum -a 256 poe2zh-macos-arm64.zip poe2zh-macos-arm64.dmg > SHA256SUMS.txt)
```

安装包文件名保持英文：`poe2zh-macos-arm64.dmg`、`poe2zh-macos-arm64.zip`。

## 3. 替换「应用程序」里的副本

不论助手是否正在运行，都换成刚打出来的包：

1. 若 `/Applications/流放之路2汉化助手.app` 正在运行，先退出。
2. 删掉旧的，用 `ditto` 把 `rust-app/build/流放之路2汉化助手.app` 拷进去。
3. 去掉隔离属性后重新打开。

## 4. 提交、推送、打 tag、发 Release

提交信息一行，中文 Conventional Commits，末尾带版本号。只提交源码，不要提交 `dist/` 和 `target/`。

```bash
git push origin HEAD
git tag rust-vX.Y.Z
git push origin rust-vX.Y.Z
gh release create rust-vX.Y.Z \
  dist/poe2zh-macos-arm64.zip \
  dist/poe2zh-macos-arm64.dmg \
  dist/SHA256SUMS.txt \
  --repo summer19940609/POE2-macOS-Chinese-helper \
  --title "流放之路 2 汉化助手 rust vX.Y.Z" \
  --notes-file <说明>
```

Release 说明用中文，写这次实际改了什么，并保留下载说明：下载 `poe2zh-macos-arm64.dmg`，拖入「应用程序」。
