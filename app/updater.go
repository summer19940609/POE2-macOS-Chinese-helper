package main

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
	"syscall"
	"time"

	"github.com/egoist/mygo"
)

var (
	githubAPIBase = "https://api.github.com"
	githubWebBase = "https://github.com"
)

// Update 是 GitHub 最新 Release 的信息。
type Update struct {
	Current       string `json:"current"`
	Latest        string `json:"latest"`
	Newer         bool   `json:"newer"`
	NoRelease     bool   `json:"noRelease"`
	Title         string `json:"title"`
	Notes         string `json:"notes"`
	Date          string `json:"date"`
	URL           string `json:"url"`           // Release 页面
	DMG           string `json:"dmg"`           // DMG 直链
	DMGName       string `json:"dmgName"`       // DMG 文件名
	Zip           string `json:"zip"`           // ZIP 直链（应用内更新优先）
	ZipName       string `json:"zipName"`       // ZIP 文件名
	SHAURL        string `json:"shaUrl"`        // SHA256SUMS.txt 直链
	CanSelfUpdate bool   `json:"canSelfUpdate"` // 当前是否支持应用内原地更新
}

// UpdateProgress 表示应用内更新的实时进度。
type UpdateProgress struct {
	Busy       bool   `json:"busy"`
	Stage      string `json:"stage"` // downloading / verifying / extracting / installing / restarting / error
	Message    string `json:"message"`
	Downloaded int64  `json:"downloaded"`
	Total      int64  `json:"total"`
	Percent    int    `json:"percent"`
	Err        string `json:"err"`
}

type ghRelease struct {
	TagName     string `json:"tag_name"`
	Name        string `json:"name"`
	Body        string `json:"body"`
	HTMLURL     string `json:"html_url"`
	PublishedAt string `json:"published_at"`
	Assets      []struct {
		Name string `json:"name"`
		URL  string `json:"browser_download_url"`
	} `json:"assets"`
}

// verParts 把 "v1.2.3" 解析成 [1 2 3]。
func verParts(v string) []int {
	var out []int
	for _, p := range strings.Split(strings.TrimPrefix(strings.TrimSpace(v), "v"), ".") {
		n, _ := strconv.Atoi(strings.TrimFunc(p, func(r rune) bool { return r < '0' || r > '9' }))
		out = append(out, n)
	}
	return out
}

func newerThan(a, b string) bool {
	x, y := verParts(a), verParts(b)
	for i := 0; i < len(x) || i < len(y); i++ {
		var m, n int
		if i < len(x) {
			m = x[i]
		}
		if i < len(y) {
			n = y[i]
		}
		if m != n {
			return m > n
		}
	}
	return false
}

func githubGet(url string, timeout time.Duration) (*http.Response, error) {
	req, err := http.NewRequest("GET", url, nil)
	if err != nil {
		return nil, err
	}
	req.Header.Set("Accept", "application/vnd.github+json")
	req.Header.Set("User-Agent", "poe2zh-helper/"+version)
	return (&http.Client{Timeout: timeout}).Do(req)
}

func fillUpdateFromRelease(u *Update, r ghRelease) {
	u.Latest = strings.TrimPrefix(strings.TrimSpace(r.TagName), "v")
	u.Title = r.Name
	u.Notes = r.Body
	u.URL = r.HTMLURL
	if len(r.PublishedAt) >= 10 {
		u.Date = r.PublishedAt[:10]
	}
	for _, a := range r.Assets {
		low := strings.ToLower(a.Name)
		switch {
		case strings.HasSuffix(low, ".zip"):
			if u.Zip == "" || strings.Contains(low, "arm64") || strings.Contains(low, "macos") {
				u.Zip = a.URL
				u.ZipName = a.Name
			}
		case strings.HasSuffix(low, ".dmg"):
			u.DMG = a.URL
			u.DMGName = a.Name
		case low == "sha256sums.txt":
			u.SHAURL = a.URL
		}
	}
	u.Newer = version != "dev" && newerThan(u.Latest, version)
	_, err := currentAppBundle()
	u.CanSelfUpdate = err == nil && (u.Zip != "" || u.DMG != "")
}

// CheckUpdate 读取 GitHub 上最新的 Release，和当前版本比较。只发匿名请求，不上传任何信息。
func (s *Svc) CheckUpdate() (Update, error) {
	u := Update{
		Current: version,
		URL:     githubWebBase + "/" + repo + "/releases",
	}
	resp, err := githubGet(githubAPIBase+"/repos/"+repo+"/releases/latest", 12*time.Second)
	if err != nil {
		return u, errors.New("连不上 GitHub，请检查网络或代理后再试")
	}
	defer resp.Body.Close()

	if resp.StatusCode == 403 && resp.Header.Get("X-RateLimit-Remaining") == "0" {
		return u, errors.New("GitHub 请求频率达到上限，请几分钟后再试")
	}

	if resp.StatusCode == 404 {
		// 仓库尚未发布正式 Release 时，/releases/latest 会返回 404；再查列表区分「无版本」与「仓库不存在」
		listResp, lerr := githubGet(githubAPIBase+"/repos/"+repo+"/releases?per_page=1", 12*time.Second)
		if lerr != nil {
			return u, errors.New("连不上 GitHub，请检查网络或代理后再试")
		}
		defer listResp.Body.Close()
		if listResp.StatusCode == 404 {
			return u, errors.New("未找到更新仓库或仓库未公开")
		}
		if listResp.StatusCode != 200 {
			return u, fmt.Errorf("GitHub 返回 %d，请稍后再试", listResp.StatusCode)
		}
		var list []ghRelease
		if err := json.NewDecoder(listResp.Body).Decode(&list); err != nil {
			return u, errors.New("解析 GitHub 返回内容失败")
		}
		if len(list) == 0 {
			u.Latest = version
			u.NoRelease = true
			return u, nil
		}
		fillUpdateFromRelease(&u, list[0])
		s.updMu.Lock()
		cp := u
		s.lastUpd = &cp
		s.updMu.Unlock()
		return u, nil
	}

	if resp.StatusCode != 200 {
		return u, fmt.Errorf("GitHub 返回 %d，请稍后再试", resp.StatusCode)
	}
	var r ghRelease
	if err := json.NewDecoder(resp.Body).Decode(&r); err != nil {
		return u, errors.New("解析 GitHub 返回内容失败")
	}
	fillUpdateFromRelease(&u, r)
	s.updMu.Lock()
	cp := u
	s.lastUpd = &cp
	s.updMu.Unlock()
	return u, nil
}

// OpenURL 用默认浏览器打开本项目在 GitHub 上的链接（只允许本仓库）。
func (s *Svc) OpenURL(u string) error {
	prefix := githubWebBase + "/" + repo
	if u != prefix && !strings.HasPrefix(u, prefix+"/") {
		return errors.New("不允许打开这个链接")
	}
	return exec.Command("/usr/bin/open", u).Start()
}

// currentAppBundle 返回当前正在运行的 .app 路径，并检查其父目录是否可写（只读 DMG 内运行时不可原地更新）。
func currentAppBundle() (string, error) {
	exe, err := os.Executable()
	if err != nil {
		return "", errors.New("无法定位当前应用路径")
	}
	exe, _ = filepath.EvalSymlinks(exe)
	// <App>.app/Contents/MacOS/poe2zh
	macosDir := filepath.Dir(exe)
	contentsDir := filepath.Dir(macosDir)
	bundle := filepath.Dir(contentsDir)
	if filepath.Base(macosDir) != "MacOS" || filepath.Base(contentsDir) != "Contents" || !strings.HasSuffix(bundle, ".app") || !fileExists(filepath.Join(bundle, "Contents/Info.plist")) {
		return "", errors.New("当前不是从 .app 应用包运行，无法原地更新")
	}
	parent := filepath.Dir(bundle)
	f, err := os.CreateTemp(parent, ".poe2zh-writecheck-*")
	if err != nil {
		return "", errors.New("应用所在目录不可写（请先拖入「应用程序」文件夹后再使用应用内更新）")
	}
	name := f.Name()
	f.Close()
	os.Remove(name)
	return bundle, nil
}

func (s *Svc) UpdateStatus() UpdateProgress {
	s.updMu.Lock()
	defer s.updMu.Unlock()
	return s.updProg
}

func (s *Svc) setUpdProg(p UpdateProgress) {
	s.updMu.Lock()
	s.updProg = p
	s.updMu.Unlock()
}

func (s *Svc) failUpd(err error) {
	s.setUpdProg(UpdateProgress{
		Busy:    false,
		Stage:   "error",
		Message: "更新失败",
		Err:     err.Error(),
	})
}

func allowedAssetURL(u string) bool {
	return strings.HasPrefix(u, githubWebBase+"/"+repo+"/releases/download/")
}

// StartSelfUpdate 启动应用内自动更新：下载 → 校验 SHA-256 → 解压 → 原子替换 .app → 自动重启。
func (s *Svc) StartSelfUpdate() error {
	s.mu.Lock()
	gameBusy := s.prog.Busy
	s.mu.Unlock()
	if gameBusy {
		return errors.New("当前正在执行汉化或还原任务，请完成后再更新")
	}

	s.updMu.Lock()
	if s.updProg.Busy {
		s.updMu.Unlock()
		return errors.New("更新正在进行中")
	}
	cached := s.lastUpd
	s.updMu.Unlock()

	var u Update
	if cached != nil {
		u = *cached
	} else {
		var err error
		u, err = s.CheckUpdate()
		if err != nil {
			return err
		}
	}
	if !u.Newer {
		return errors.New("当前已经是最新版本")
	}

	assetURL, assetName := u.Zip, u.ZipName
	if assetURL == "" {
		assetURL, assetName = u.DMG, u.DMGName
	}
	if assetURL == "" {
		return errors.New("该版本未附带可自动安装的应用包，请手动下载")
	}
	if !allowedAssetURL(assetURL) {
		return errors.New("更新包下载地址不在本仓库白名单内")
	}
	if u.SHAURL != "" && !allowedAssetURL(u.SHAURL) {
		u.SHAURL = ""
	}

	curApp, err := currentAppBundle()
	if err != nil {
		return err
	}

	s.setUpdProg(UpdateProgress{
		Busy:    true,
		Stage:   "downloading",
		Message: fmt.Sprintf("正在连接下载 v%s…", u.Latest),
	})

	go s.runSelfUpdate(u, assetURL, assetName, curApp)
	return nil
}

func (s *Svc) runSelfUpdate(u Update, assetURL, assetName, curApp string) {
	tmpDir, err := os.MkdirTemp("", "poe2zh-upd-*")
	if err != nil {
		s.failUpd(fmt.Errorf("创建临时目录失败：%v", err))
		return
	}
	defer os.RemoveAll(tmpDir)

	ext := filepath.Ext(assetName)
	if ext == "" {
		ext = ".zip"
	}
	pkgPath := filepath.Join(tmpDir, "package"+ext)

	// 1. 下载更新包
	if err := s.downloadAsset(assetURL, pkgPath, u.Latest); err != nil {
		s.failUpd(err)
		return
	}

	// 2. 校验 SHA-256（若 Release 附带 SHA256SUMS.txt）
	if u.SHAURL != "" {
		s.setUpdProg(UpdateProgress{Busy: true, Stage: "verifying", Percent: 100, Message: "正在校验文件完整性…"})
		if err := verifyAssetSHA256(u.SHAURL, assetName, pkgPath); err != nil {
			s.failUpd(err)
			return
		}
	}

	// 3. 解压并校验 .app 结构与签名
	s.setUpdProg(UpdateProgress{Busy: true, Stage: "extracting", Percent: 100, Message: "正在解压新版应用…"})
	newApp, err := extractAppBundle(pkgPath, tmpDir)
	if err != nil {
		s.failUpd(err)
		return
	}

	// 4. 同盘原子替换并重启
	s.setUpdProg(UpdateProgress{Busy: true, Stage: "installing", Percent: 100, Message: "正在替换应用文件…"})
	if err := replaceAppBundle(newApp, curApp); err != nil {
		s.failUpd(err)
		return
	}

	s.setUpdProg(UpdateProgress{Busy: true, Stage: "restarting", Percent: 100, Message: fmt.Sprintf("v%s 安装完成，正在重启…", u.Latest)})
	time.Sleep(450 * time.Millisecond)

	// 脱离当前进程等待旧 PID 退出后再打开新版 .app
	relaunchScript := `pid="$1"; app="$2"; i=0; while kill -0 "$pid" 2>/dev/null && [ $i -lt 50 ]; do sleep 0.1; i=$((i+1)); done; open "$app"`
	cmd := exec.Command("/bin/sh", "-c", relaunchScript, "_", strconv.Itoa(os.Getpid()), curApp)
	cmd.SysProcAttr = &syscall.SysProcAttr{Setsid: true}
	if err := cmd.Start(); err != nil {
		s.failUpd(fmt.Errorf("已替换完成，但自动重启失败，请手动重新打开应用：%v", err))
		return
	}
	mygo.App.Quit()
}

func (s *Svc) downloadAsset(url, dstPath, latestVer string) error {
	req, err := http.NewRequest("GET", url, nil)
	if err != nil {
		return err
	}
	req.Header.Set("User-Agent", "poe2zh-helper/"+version)
	resp, err := (&http.Client{Timeout: 10 * time.Minute}).Do(req)
	if err != nil {
		return fmt.Errorf("下载更新包失败：%v", err)
	}
	defer resp.Body.Close()
	if resp.StatusCode != 200 {
		return fmt.Errorf("下载更新包失败（HTTP %d）", resp.StatusCode)
	}

	out, err := os.Create(dstPath)
	if err != nil {
		return err
	}
	defer out.Close()

	total := resp.ContentLength
	var downloaded int64
	buf := make([]byte, 32*1024)
	lastTick := time.Time{}

	for {
		n, rerr := resp.Body.Read(buf)
		if n > 0 {
			if _, werr := out.Write(buf[:n]); werr != nil {
				return fmt.Errorf("写入更新包失败：%v", werr)
			}
			downloaded += int64(n)
			if time.Since(lastTick) >= 120*time.Millisecond || rerr == io.EOF {
				lastTick = time.Now()
				pct := 0
				msg := fmt.Sprintf("正在下载 v%s（%.1f MB）…", latestVer, float64(downloaded)/1048576)
				if total > 0 {
					pct = int(downloaded * 100 / total)
					if pct > 100 {
						pct = 100
					}
					msg = fmt.Sprintf("正在下载 v%s（%.1f / %.1f MB）…", latestVer, float64(downloaded)/1048576, float64(total)/1048576)
				}
				s.setUpdProg(UpdateProgress{
					Busy:       true,
					Stage:      "downloading",
					Message:    msg,
					Downloaded: downloaded,
					Total:      total,
					Percent:    pct,
				})
			}
		}
		if rerr == io.EOF {
			break
		}
		if rerr != nil {
			return fmt.Errorf("下载中断：%v", rerr)
		}
	}
	return out.Close()
}

func parseSHA256Line(content, filename string) string {
	for _, line := range strings.Split(content, "\n") {
		fields := strings.Fields(line)
		if len(fields) >= 2 {
			hash := strings.ToLower(strings.TrimSpace(fields[0]))
			name := strings.TrimPrefix(strings.TrimSpace(fields[1]), "*")
			if name == filename || filepath.Base(name) == filename {
				return hash
			}
		}
	}
	return ""
}

func fileSHA256(p string) (string, error) {
	f, err := os.Open(p)
	if err != nil {
		return "", err
	}
	defer f.Close()
	h := sha256.New()
	if _, err := io.Copy(h, f); err != nil {
		return "", err
	}
	return hex.EncodeToString(h.Sum(nil)), nil
}

func verifyAssetSHA256(shaURL, assetName, pkgPath string) error {
	resp, err := githubGet(shaURL, 15*time.Second)
	if err != nil {
		return fmt.Errorf("获取校验文件失败：%v", err)
	}
	defer resp.Body.Close()
	if resp.StatusCode != 200 {
		return fmt.Errorf("获取校验文件失败（HTTP %d）", resp.StatusCode)
	}
	body, err := io.ReadAll(io.LimitReader(resp.Body, 64*1024))
	if err != nil {
		return err
	}
	want := parseSHA256Line(string(body), assetName)
	if want == "" {
		return nil // 清单未收录该文件名时跳过
	}
	got, err := fileSHA256(pkgPath)
	if err != nil {
		return err
	}
	if !strings.EqualFold(got, want) {
		return errors.New("安装包 SHA-256 校验不通过，已中止安装")
	}
	return nil
}

func validateExtractedApp(appPath string) error {
	for _, rel := range []string{
		"Contents/Info.plist",
		"Contents/MacOS/poe2zh",
		"Contents/Resources/tools/patch_tw.py",
		"Contents/Resources/lib/libooz.dylib",
	} {
		if !fileExists(filepath.Join(appPath, rel)) {
			return fmt.Errorf("新版应用包不完整，缺少 %s", rel)
		}
	}
	return nil
}

func findAppInDir(dir string) (string, error) {
	entries, err := os.ReadDir(dir)
	if err != nil {
		return "", err
	}
	for _, e := range entries {
		if e.IsDir() && strings.HasSuffix(e.Name(), ".app") {
			return filepath.Join(dir, e.Name()), nil
		}
	}
	return "", errors.New("更新包里找不到 .app 应用")
}

func extractAppBundle(pkgPath, tmpDir string) (string, error) {
	extractDir := filepath.Join(tmpDir, "extracted")
	if err := os.MkdirAll(extractDir, 0o755); err != nil {
		return "", err
	}
	switch strings.ToLower(filepath.Ext(pkgPath)) {
	case ".zip":
		if out, err := exec.Command("/usr/bin/ditto", "-x", "-k", pkgPath, extractDir).CombinedOutput(); err != nil {
			return "", fmt.Errorf("解压 zip 失败：%s", lastLine(string(out)))
		}
	case ".dmg":
		mnt := filepath.Join(tmpDir, "mnt")
		os.MkdirAll(mnt, 0o755)
		if out, err := exec.Command("/usr/bin/hdiutil", "attach", "-nobrowse", "-readonly", "-mountpoint", mnt, pkgPath).CombinedOutput(); err != nil {
			return "", fmt.Errorf("挂载 DMG 失败：%s", lastLine(string(out)))
		}
		defer exec.Command("/usr/bin/hdiutil", "detach", mnt, "-force").Run()
		srcApp, err := findAppInDir(mnt)
		if err != nil {
			return "", err
		}
		dstApp := filepath.Join(extractDir, filepath.Base(srcApp))
		if out, err := exec.Command("/usr/bin/ditto", srcApp, dstApp).CombinedOutput(); err != nil {
			return "", fmt.Errorf("复制应用失败：%s", lastLine(string(out)))
		}
	default:
		return "", errors.New("不支持的更新包格式")
	}

	appPath, err := findAppInDir(extractDir)
	if err != nil {
		return "", err
	}
	if err := validateExtractedApp(appPath); err != nil {
		return "", err
	}
	exec.Command("/usr/bin/xattr", "-dr", "com.apple.quarantine", appPath).Run()
	if out, err := exec.Command("/usr/bin/codesign", "--verify", "--deep", appPath).CombinedOutput(); err != nil {
		return "", fmt.Errorf("新版应用签名校验失败：%s", lastLine(string(out)))
	}
	return appPath, nil
}

func replaceAppBundle(newApp, curApp string) error {
	parent := filepath.Dir(curApp)
	stagedNew := filepath.Join(parent, ".poe2zh-update-new.app")
	stagedOld := filepath.Join(parent, ".poe2zh-update-old.app")
	os.RemoveAll(stagedNew)
	os.RemoveAll(stagedOld)

	// 先复制到同一目录，保证后续 os.Rename 在同文件系统上瞬间完成
	if out, err := exec.Command("/usr/bin/ditto", newApp, stagedNew).CombinedOutput(); err != nil {
		os.RemoveAll(stagedNew)
		return fmt.Errorf("准备新版应用失败：%s", lastLine(string(out)))
	}
	if err := os.Rename(curApp, stagedOld); err != nil {
		os.RemoveAll(stagedNew)
		return fmt.Errorf("备份当前应用失败：%v", err)
	}
	if err := os.Rename(stagedNew, curApp); err != nil {
		// 自动回滚旧版本
		_ = os.Rename(stagedOld, curApp)
		os.RemoveAll(stagedNew)
		return fmt.Errorf("替换应用失败（已自动回滚）：%v", err)
	}
	os.RemoveAll(stagedOld)
	exec.Command("/usr/bin/touch", curApp).Run()
	return nil
}
