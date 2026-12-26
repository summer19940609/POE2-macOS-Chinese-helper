// 流亡黯道2 繁中助手：自动识别游戏路径、一键汉化、一键还原英文、一键启动。
package main

import (
	"bytes"
	"context"
	"embed"
	"encoding/binary"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"log"
	"net"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"strconv"
	"strings"
	"sync"
	"syscall"
	"time"

	"github.com/egoist/mygo"
)

//go:embed all:web
var webFS embed.FS

const (
	appExe         = "Path of Exile 2.app/Contents/MacOS/Path of Exile 2"
	steamExe       = "PathOfExileClient.app/Contents/MacOS/Path of Exile 2"
	steamAppID     = "2694490"
	steamBackupDir = ".poe2zh-official"
	steamStageDir  = ".poe2zh.patchtest"
)

// version 由 build.sh 从 Info.plist 注入（-X main.version=…）。
var version = "dev"

const repo = "summer19940609/POE2-macOS-Chinese-helper"

type Info struct {
	Path        string `json:"path"`
	Mode        string `json:"mode"` // standalone / steam / ""
	Valid       bool   `json:"valid"`
	State       string `json:"state"`    // ZH / EN / ?
	StateErr    string `json:"stateErr"` // State 为 ? 时的具体原因
	Version     string `json:"version"`
	HasOfficial bool   `json:"hasOfficial"`
	BackupPath  string `json:"backupPath"`
	HasV1       bool   `json:"hasV1"`
	Running     bool   `json:"running"`
	Busy        bool   `json:"busy"`
	ToolsOK     bool   `json:"toolsOK"`
	ToolsDir    string `json:"toolsDir"`
}

type Progress struct {
	Busy        bool     `json:"busy"`
	Cancellable bool     `json:"cancellable"`
	Task        string   `json:"task"`
	Lines       []string `json:"lines"`
	OK          *bool    `json:"ok"`
}

type Svc struct {
	mu         sync.Mutex
	path       string
	state      string
	stateErr   string
	prog       Progress
	lockf      *os.File // 游戏目录下的任务锁，子进程继承，助手被关掉也不会并发
	taskCtx    context.Context
	taskCancel context.CancelFunc
	srvMu      sync.Mutex // 串行化官方版本查询，避免并发重复请求
	srvLoaded  bool
	srvVer     string    // 补丁服务器上的最新游戏版本（缓存）
	srvMod     time.Time // 补丁服务器最新版本发布时间（缓存）
	srvAt      time.Time

	updMu   sync.Mutex
	updProg UpdateProgress
	lastUpd *Update
}

var errCancelled = errors.New("已手动取消")

func home() string { h, _ := os.UserHomeDir(); return h }

func cfgFile() string {
	return filepath.Join(home(), "Library/Application Support/PoE2-zh-helper/config.json")
}

// toolsRoot 找到 tools/ 与 lib/：优先 .app 内 Resources，其次 ~/PoE2-zh。
func toolsRoot() string {
	var cands []string
	if exe, err := os.Executable(); err == nil {
		exe, _ = filepath.EvalSymlinks(exe)
		cands = append(cands, filepath.Join(filepath.Dir(exe), "../Resources"), filepath.Dir(exe))
	}
	if p, err := mygo.App.Path(mygo.PathResources); err == nil {
		cands = append(cands, p)
	}
	cands = append(cands, filepath.Join(home(), "PoE2-zh"))
	for _, c := range cands {
		if fileExists(filepath.Join(c, "tools/patch_tw.py")) && fileExists(filepath.Join(c, "lib/libooz.dylib")) {
			return filepath.Clean(c)
		}
	}
	return ""
}

func fileExists(p string) bool { st, err := os.Stat(p); return err == nil && !st.IsDir() }

// gameMode 返回游戏安装类型："standalone"、"steam"，或无效时返回 ""。
func gameMode(dir string) string {
	if dir == "" {
		return ""
	}
	if fileExists(filepath.Join(dir, "Content.ggpk")) && fileExists(filepath.Join(dir, appExe)) {
		return "standalone"
	}
	if fileExists(filepath.Join(dir, "Bundles2/_.index.bin")) && fileExists(filepath.Join(dir, steamExe)) {
		return "steam"
	}
	return ""
}

func validGame(dir string) bool {
	return gameMode(dir) != ""
}

var reVdfPath = regexp.MustCompile(`"path"\s+"([^"]+)"`)

// steamLibraries 解析 Steam 的 libraryfolders.vdf，找到本机和外接硬盘上的所有 Steam 库路径。
func steamLibraries() []string {
	seen := map[string]bool{}
	var libs []string
	add := func(p string) {
		p = filepath.Clean(strings.ReplaceAll(p, `\\`, `/`))
		if p != "" && !seen[p] {
			seen[p] = true
			libs = append(libs, p)
		}
	}
	def := filepath.Join(home(), "Library/Application Support/Steam")
	add(def)
	if b, err := os.ReadFile(filepath.Join(def, "steamapps/libraryfolders.vdf")); err == nil {
		for _, m := range reVdfPath.FindAllSubmatch(b, -1) {
			add(string(m[1]))
		}
	}
	return libs
}

func detect() string {
	c := loadAppConfig()
	if validGame(c.Path) {
		return c.Path
	}
	var cands []string
	for _, d := range []string{
		filepath.Join(home(), "Library/Application Support/Path of Exile 2"),
		"/Applications/Path of Exile 2",
	} {
		if validGame(d) {
			cands = append(cands, d)
		}
	}
	for _, lib := range steamLibraries() {
		d := filepath.Join(lib, "steamapps/common/Path of Exile 2")
		if validGame(d) {
			cands = append(cands, d)
		}
	}
	if len(cands) == 0 {
		return ""
	}
	if len(cands) == 1 {
		return cands[0]
	}
	// 有多个候选目录时，优先选择能真正读出语言状态（非残缺/未下完）的那个
	for _, d := range cands {
		if st, _ := readState(d); st == "EN" || st == "ZH" || st == "ZHS" {
			return d
		}
	}
	return cands[0]
}

func saveCfg(p string) {
	cfg := loadAppConfig()
	cfg.Path = p
	_ = saveAppConfig(cfg)
}

// gameRunning 按进程的可执行文件名判断游戏或官方启动器是否在运行。
// 只看程序本身（ps comm），不看命令行参数，避免把命令文本里恰好带着游戏路径的其他进程误判为游戏。
func gameRunning() bool {
	out, err := exec.Command("/bin/ps", "-axo", "comm=").Output()
	if err != nil {
		return false
	}
	for _, l := range strings.Split(string(out), "\n") {
		if filepath.Base(strings.TrimSpace(l)) == "Path of Exile 2" {
			return true
		}
	}
	return false
}

func python() string {
	for _, p := range []string{"/usr/bin/python3", "/opt/homebrew/bin/python3", "/usr/local/bin/python3"} {
		if fileExists(p) {
			return p
		}
	}
	return "python3"
}

const msgCLT = "缺少 macOS「命令行开发者工具」（汉化要用其中的 Python 3）。已弹出安装窗口：点「安装」，等几分钟装完后点「重新检查」。没看到窗口的话，在「终端」运行：xcode-select --install"

var cltPrompted bool

// envProblem 检查运行补丁工具需要的 Python 3 是否可用；可用返回 ""。
// 系统自带的 /usr/bin/python3 只是个壳，没装命令行开发者工具时运行不了。
func envProblem(prompt bool) string {
	py := python()
	if py == "/usr/bin/python3" && exec.Command("/usr/bin/xcode-select", "-p").Run() != nil {
		if prompt || !cltPrompted {
			cltPrompted = true
			exec.Command("/usr/bin/xcode-select", "--install").Start()
		}
		return msgCLT
	}
	out, err := exec.Command(py, "-I", "-c", "import ctypes, zlib, struct; print('ok')").CombinedOutput()
	if err != nil || !strings.Contains(string(out), "ok") {
		if py == "/usr/bin/python3" {
			return msgCLT
		}
		return "Python 3 无法运行：" + lastLine(string(out))
	}
	return ""
}

func lastLine(s string) string {
	ls := tailLines(s, 1)
	if len(ls) == 0 {
		return "（没有输出）"
	}
	return ls[0]
}

// tailLines 返回最后 n 行非空文字。
func tailLines(s string, n int) []string {
	var out []string
	for _, l := range strings.Split(s, "\n") {
		if l = strings.TrimSpace(l); l != "" {
			out = append(out, l)
		}
	}
	if len(out) > n {
		out = out[len(out)-n:]
	}
	return out
}

const msgPerm = "没有权限读取游戏文件。如果游戏装在外置硬盘：系统设置 → 隐私与安全性 → 文件与文件夹 → 允许本软件访问「可移除的宗卷」，然后点「重新检查」。"

// explainPy 把补丁工具的报错翻成用户看得懂的原因。
func explainPy(stderr string) string {
	l := lastLine(stderr)
	switch {
	case strings.Contains(stderr, "incompatible architecture") || strings.Contains(stderr, "mach-o file, but is an incompatible"):
		return "压缩库和这台 Mac 的芯片不兼容（目前只支持 Apple 芯片的 Mac）。"
	case strings.Contains(stderr, "Operation not permitted") || strings.Contains(stderr, "PermissionError"):
		return msgPerm
	case strings.Contains(stderr, "xcrun") || strings.Contains(stderr, "developer tools") || strings.Contains(stderr, "CommandLineTools"):
		return msgCLT
	case strings.Contains(stderr, "AssertionError") || strings.Contains(stderr, "KeyError") || strings.Contains(stderr, "struct.error") || strings.Contains(stderr, "block "):
		return "游戏资源包的格式认不出来（文件可能损坏、正在更新，或者游戏刚大改版）。可以先用官方启动器或 Steam 验证修复后再试。原始错误：" + l
	}
	return "读取游戏资源包失败：" + l
}

// readState 返回 ZH / EN；读不出来时返回 "?" 和原因。
func readState(dir string) (string, string) {
	root := toolsRoot()
	if root == "" {
		return "?", "找不到汉化工具（tools/ 和 lib/），请重新下载安装本软件。"
	}
	mode := gameMode(dir)
	var checkFile, stateArg string
	switch mode {
	case "standalone":
		checkFile = filepath.Join(dir, "Content.ggpk")
		stateArg = checkFile
	case "steam":
		checkFile = filepath.Join(dir, "Bundles2/_.index.bin")
		stateArg = dir
	default:
		return "?", "找不到有效的游戏文件"
	}
	if f, err := os.Open(checkFile); err != nil {
		if os.IsPermission(err) {
			return "?", msgPerm
		}
		return "?", "打不开游戏资源文件：" + err.Error()
	} else {
		f.Close()
	}
	if e := envProblem(false); e != "" {
		return "?", e
	}
	var se bytes.Buffer
	c := exec.Command(python(), "-I", filepath.Join(root, "tools/state.py"), stateArg)
	c.Stderr = &se
	out, err := c.Output()
	if err != nil {
		return "?", explainPy(se.String())
	}
	st := strings.TrimSpace(string(out))
	if st != "ZH" && st != "ZHS" && st != "EN" {
		return "?", "读取游戏语言状态得到意外结果：" + st
	}
	return st, ""
}

func (s *Svc) Info() Info {
	s.mu.Lock()
	p, busy := s.path, s.prog.Busy
	s.mu.Unlock()
	root := toolsRoot()
	mode := gameMode(p)
	in := Info{Path: p, Mode: mode, Valid: mode != "", Running: gameRunning(), Busy: busy, ToolsOK: root != "", ToolsDir: root, State: "?", Version: version}
	if in.Valid {
		if mode == "steam" {
			in.BackupPath = filepath.Join(p, steamBackupDir)
			in.HasOfficial = fileExists(filepath.Join(in.BackupPath, "manifest.json"))
		} else {
			in.BackupPath = filepath.Join(p, "Content.ggpk.official")
			in.HasOfficial = fileExists(in.BackupPath)
			in.HasV1 = fileExists(filepath.Join(p, "Content.ggpk.zh-v1"))
		}
		s.mu.Lock()
		if s.state == "" && !busy {
			s.state, s.stateErr = readState(p)
		}
		in.State, in.StateErr = s.state, s.stateErr
		s.mu.Unlock()
	}
	return in
}

// Refresh 重新读取汉化状态。
func (s *Svc) Refresh() Info {
	s.mu.Lock()
	s.state = ""
	cltPrompted = false // 用户主动点「重新检查」时，如果还缺工具就再弹一次安装窗口
	s.mu.Unlock()
	return s.Info()
}

func (s *Svc) ChoosePath(ctx context.Context) (Info, error) {
	paths, err := mygo.Dialog.Open(mygo.OpenDialogOptions{
		Parent:    mygo.CallerWindow(ctx),
		Title:     "选择流亡黯道2 游戏目录",
		Message:   "请选择官网版（含 Content.ggpk）或 Steam 版（含 Bundles2/_.index.bin 和 PathOfExileClient.app）的文件夹",
		Directory: true,
	})
	if err != nil {
		return s.Info(), err
	}
	if len(paths) == 0 {
		return s.Info(), nil
	}
	p := paths[0]
	if !validGame(p) {
		return s.Info(), errors.New("这个文件夹里没有官网版（Content.ggpk + Path of Exile 2.app）或 Steam 版（Bundles2/_.index.bin + PathOfExileClient.app）")
	}
	saveCfg(p)
	s.mu.Lock()
	s.path, s.state = p, ""
	s.mu.Unlock()
	return s.Info(), nil
}

func (s *Svc) OpenFolder() {
	s.mu.Lock()
	p := s.path
	s.mu.Unlock()
	if p != "" {
		exec.Command("open", p).Start()
	}
}

func (s *Svc) OpenBackup() error {
	s.mu.Lock()
	p := s.path
	s.mu.Unlock()
	mode := gameMode(p)
	if mode == "" {
		return errors.New("还没有找到游戏目录")
	}
	if mode == "steam" {
		bak := filepath.Join(p, steamBackupDir)
		if st, err := os.Stat(bak); err != nil || !st.IsDir() {
			return errors.New("尚未生成英文原版备份（首次点击「一键汉化」后会自动创建）")
		}
		return exec.Command("/usr/bin/open", bak).Start()
	}
	bak := filepath.Join(p, "Content.ggpk.official")
	if !fileExists(bak) {
		return errors.New("尚未生成英文原版备份（首次点击「一键汉化」后会自动创建）")
	}
	return exec.Command("/usr/bin/open", "-R", bak).Start()
}

func (s *Svc) GetProgress() Progress {
	s.mu.Lock()
	defer s.mu.Unlock()
	p := s.prog
	p.Lines = append([]string(nil), s.prog.Lines...)
	return p
}

func (s *Svc) say(f string, a ...any) {
	s.mu.Lock()
	s.prog.Lines = append(s.prog.Lines, fmt.Sprintf(f, a...))
	s.mu.Unlock()
}

// begin 检查前置条件并占用任务锁。
func (s *Svc) begin(task string, cancellable bool) (string, context.Context, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.prog.Busy {
		return "", nil, errors.New("已有任务在进行中")
	}
	if !validGame(s.path) {
		return "", nil, errors.New("还没有找到游戏目录")
	}
	if gameRunning() {
		return "", nil, errors.New("请先完全退出游戏和启动器")
	}
	lf, err := os.OpenFile(filepath.Join(s.path, ".poe2zh.lock"), os.O_CREATE|os.O_RDWR, 0o644)
	if err != nil {
		return "", nil, err
	}
	if syscall.Flock(int(lf.Fd()), syscall.LOCK_EX|syscall.LOCK_NB) != nil {
		lf.Close()
		return "", nil, errors.New("上一次的汉化/还原还在后台进行，请等一两分钟再试")
	}
	ctx, cancel := context.WithCancel(context.Background())
	s.lockf = lf
	s.taskCtx = ctx
	s.taskCancel = cancel
	s.prog = Progress{Busy: true, Cancellable: cancellable, Task: task}
	return s.path, ctx, nil
}

func (s *Svc) setCancellable(v bool) {
	s.mu.Lock()
	s.prog.Cancellable = v
	s.mu.Unlock()
}

// Cancel 安全取消正在进行的汉化/核对任务（尚未改动正式游戏文件阶段）。
func (s *Svc) Cancel() error {
	s.mu.Lock()
	if !s.prog.Busy {
		s.mu.Unlock()
		return errors.New("当前没有正在进行的任务")
	}
	if !s.prog.Cancellable || s.taskCancel == nil {
		s.mu.Unlock()
		return errors.New("正在写入最终文件（仅需 1～2 秒），为保护游戏文件此时不可取消")
	}
	cancel := s.taskCancel
	s.prog.Cancellable = false
	s.prog.Lines = append(s.prog.Lines, "⚠️ 正在取消任务并清理临时文件……")
	s.mu.Unlock()
	cancel()
	return nil
}

// runPyWithCtx 运行 Python 补丁/核对脚本，实时把新写入日志文件的进度行同步到终端面板，并支持通过 ctx 终止进程组。
func (s *Svc) runPyWithCtx(ctx context.Context, root string, lf *os.File, script string, args ...string) error {
	if ctx.Err() != nil {
		return errCancelled
	}
	var startOff int64
	if st, err := lf.Stat(); err == nil {
		startOff = st.Size()
	}
	c := exec.Command(python(), append([]string{"-I", filepath.Join(root, "tools", script)}, args...)...)
	c.Stdout, c.Stderr = lf, lf
	c.SysProcAttr = &syscall.SysProcAttr{Setpgid: true}
	s.mu.Lock()
	c.ExtraFiles = []*os.File{s.lockf}
	s.mu.Unlock()
	if err := c.Start(); err != nil {
		return err
	}
	tailPath := lf.Name()
	var carry string
	flushNewLines := func(final bool) {
		rf, err := os.Open(tailPath)
		if err != nil {
			return
		}
		defer rf.Close()
		if _, err := rf.Seek(startOff, io.SeekStart); err != nil {
			return
		}
		chunk, _ := io.ReadAll(rf)
		if len(chunk) == 0 && (!final || carry == "") {
			return
		}
		startOff += int64(len(chunk))
		text := carry + string(chunk)
		var lines []string
		if final {
			carry = ""
			lines = strings.Split(text, "\n")
		} else if idx := strings.LastIndexByte(text, '\n'); idx >= 0 {
			carry = text[idx+1:]
			lines = strings.Split(text[:idx], "\n")
		} else {
			carry = text
			return
		}
		for _, ln := range lines {
			ln = strings.TrimSpace(ln)
			if ln == "" {
				continue
			}
			// 跳过 sample 长预览与 traceback 噪声，仅流式展示关键进度与校验结果
			if strings.Contains(ln, "sample:") || strings.Contains(ln, "first block:") {
				continue
			}
			s.say("  %s", ln)
		}
	}

	done := make(chan struct{})
	tailDone := make(chan struct{})
	go func() {
		defer close(tailDone)
		tk := time.NewTicker(250 * time.Millisecond)
		defer tk.Stop()
		for {
			select {
			case <-tk.C:
				flushNewLines(false)
			case <-done:
				flushNewLines(true)
				return
			}
		}
	}()
	go func() {
		select {
		case <-ctx.Done():
			if c.Process != nil {
				_ = syscall.Kill(-c.Process.Pid, syscall.SIGTERM)
				time.Sleep(300 * time.Millisecond)
				_ = syscall.Kill(-c.Process.Pid, syscall.SIGKILL)
			}
		case <-done:
		}
	}()
	err := c.Wait()
	close(done)
	<-tailDone
	if ctx.Err() != nil {
		return errCancelled
	}
	return err
}

// finish 结束任务。done 是成功后已知的语言状态（ZH/EN），直接记下，界面不必再花几秒重新读取 ggpk；
// 未知或失败时为 ""，下次查询时重新读取。
func (s *Svc) finish(err error, done string) {
	s.mu.Lock()
	ok := err == nil
	if errors.Is(err, errCancelled) {
		s.prog.Lines = append(s.prog.Lines, "⚠️ 已取消本次任务（游戏文件未被改动）。")
	} else if err != nil {
		s.prog.Lines = append(s.prog.Lines, "❌ "+err.Error())
		var de *detailErr
		if errors.As(err, &de) && len(de.detail) > 0 {
			s.prog.Lines = append(s.prog.Lines, "—— 日志末尾 ——")
			s.prog.Lines = append(s.prog.Lines, de.detail...)
		}
		s.prog.Lines = append(s.prog.Lines, "（游戏文件没有被改动）")
	}
	s.prog.Busy, s.prog.Cancellable, s.prog.OK, s.state, s.stateErr = false, false, &ok, "", ""
	if ok && done != "" {
		s.state = done
	}
	if s.taskCancel != nil {
		s.taskCancel()
		s.taskCancel = nil
	}
	s.taskCtx = nil
	if s.lockf != nil {
		s.lockf.Close()
		s.lockf = nil
	}
	s.mu.Unlock()
}

// detailErr 是带附加说明行（例如日志末尾）的错误，界面会把说明行显示在错误下方。
type detailErr struct {
	msg    string
	detail []string
}

func (e *detailErr) Error() string { return e.msg }

// clone 用 APFS 克隆复制（几乎不占空间），先写临时文件再改名。
func clone(src, dst string) error {
	tmp := dst + ".tmp"
	os.Remove(tmp)
	if out, err := exec.Command("/bin/cp", "-c", src, tmp).CombinedOutput(); err != nil {
		os.Remove(tmp)
		o := strings.TrimSpace(string(out))
		switch {
		case strings.Contains(o, "No space left"):
			return errors.New("磁盘空间不足（至少要留 2 GB），清出空间后再试。")
		case strings.Contains(o, "not supported") || strings.Contains(o, "clonefile"):
			return errors.New("游戏所在的磁盘不是 APFS 格式（例如 exFAT 移动硬盘），无法使用克隆。请把游戏装在系统盘。原始错误：" + o)
		case strings.Contains(o, "Operation not permitted") || strings.Contains(o, "Permission denied"):
			return errors.New(msgPerm)
		}
		return fmt.Errorf("复制失败：%s", o)
	}
	return os.Rename(tmp, dst)
}

func logPath() string {
	return filepath.Join(home(), "Library/Logs/PoE2-zh-helper/最近一次汉化.log")
}

func isLocalized(st string) bool {
	return st == "ZH" || st == "ZHS"
}

func (s *Svc) Localize() error {
	return s.LocalizeLang("zh")
}

// LocalizeLang 支持 "zh"（官方繁中）与 "zhs"（OpenCC 等长繁转简 + Noto Sans SC）。
func (s *Svc) LocalizeLang(lang string) error {
	sc := strings.EqualFold(strings.TrimSpace(lang), "zhs")
	task, done := "汉化（繁中）", "ZH"
	if sc {
		task, done = "汉化（简中）", "ZHS"
	}
	g, ctx, err := s.begin(task, true)
	if err != nil {
		return err
	}
	go func() {
		err := s.localize(ctx, g, sc)
		if err == nil {
			recordBaseline(g, map[bool]string{true: "zhs", false: "zh"}[sc])
		}
		s.finish(err, done)
	}()
	return nil
}

type steamManifest struct {
	HostBundle string   `json:"host_bundle"`
	Files      []string `json:"files"`
}

type steamFileSig struct {
	Size   int64  `json:"size"`
	SHA256 string `json:"sha256"`
}

type steamPatchedState struct {
	Build      string                  `json:"build"`
	GGGVersion string                  `json:"ggg_version,omitempty"`
	Files      map[string]steamFileSig `json:"files"`
}

func steamPatchedStateFile(bakDir string) string {
	return filepath.Join(bakDir, "patched_state.json")
}

// isRawUncompressedBundle 检查文件头是否为本工具 patch_tw.py 生成的未压缩 raw_bundle（\xcc\x06）。
// 官方 Steam 分包使用 Oodle Kraken 压缩，不会匹配此特征。
func isRawUncompressedBundle(p string) bool {
	f, err := os.Open(p)
	if err != nil {
		return false
	}
	defer f.Close()
	var hdr [16]byte
	if _, err := io.ReadFull(f, hdr[:]); err != nil {
		return false
	}
	headLen := binary.LittleEndian.Uint32(hdr[8:12])
	if headLen < 48 || headLen > 16<<20 {
		return false
	}
	if _, err := f.Seek(12+int64(headLen), io.SeekStart); err != nil {
		return false
	}
	var magic [2]byte
	if _, err := io.ReadFull(f, magic[:]); err != nil {
		return false
	}
	return magic[0] == 0xcc && magic[1] == 0x06
}

func writeSteamPatchedState(g, bakDir string, m steamManifest, build, gggVer string) error {
	ps := steamPatchedState{
		Build:      build,
		GGGVersion: gggVer,
		Files:      make(map[string]steamFileSig, len(m.Files)),
	}
	for _, rel := range m.Files {
		fp := filepath.Join(g, filepath.FromSlash(rel))
		st, err := os.Stat(fp)
		if err != nil {
			return err
		}
		sum, err := fileSHA256(fp)
		if err != nil {
			return err
		}
		ps.Files[rel] = steamFileSig{Size: st.Size(), SHA256: sum}
	}
	b, err := json.MarshalIndent(ps, "", "  ")
	if err != nil {
		return err
	}
	return os.WriteFile(steamPatchedStateFile(bakDir), append(b, '\n'), 0o644)
}

// steamBackupFilesMatchPatched 判断 Steam 更新了 BuildID 后，是否未改动过我们打补丁的那 2 个核心文件。
// 返回 (可安全复用备份, 判断依据说明)。
func steamBackupFilesMatchPatched(g, bakDir string, m steamManifest) (bool, string) {
	for _, rel := range m.Files {
		if !fileExists(filepath.Join(bakDir, filepath.FromSlash(rel))) {
			return false, "备份目录缺少 " + rel
		}
	}
	psPath := steamPatchedStateFile(bakDir)
	if b, err := os.ReadFile(psPath); err == nil {
		var ps steamPatchedState
		if json.Unmarshal(b, &ps) != nil || len(ps.Files) == 0 {
			return false, "patched_state.json 解析失败"
		}
		for _, rel := range m.Files {
			want, ok := ps.Files[rel]
			if !ok || want.SHA256 == "" {
				return false, "指纹记录缺少 " + rel
			}
			fp := filepath.Join(g, filepath.FromSlash(rel))
			st, err := os.Stat(fp)
			if err != nil || st.Size() != want.Size {
				return false, rel + " 大小已变化"
			}
			got, err := fileSHA256(fp)
			if err != nil || !strings.EqualFold(got, want.SHA256) {
				return false, rel + " 内容已被 Steam 修改"
			}
		}
		return true, "SHA-256 指纹一致"
	}
	// 兼容旧版（尚无 patched_state.json）的备份：要求两个文件仍为未压缩 raw_bundle 且修改时间不晚于备份清单 +10s
	mst, err := os.Stat(filepath.Join(bakDir, "manifest.json"))
	if err != nil {
		return false, "读取备份清单时间失败"
	}
	limit := mst.ModTime().Add(10 * time.Second)
	for _, rel := range m.Files {
		fp := filepath.Join(g, filepath.FromSlash(rel))
		fst, err := os.Stat(fp)
		if err != nil {
			return false, rel + " 不存在"
		}
		if fst.ModTime().After(limit) {
			return false, rel + " 在备份后被修改过"
		}
		if !isRawUncompressedBundle(fp) {
			return false, rel + " 不是本工具生成的补丁包"
		}
	}
	return true, "修改时间与补丁包格式一致（旧版备份兼容检测）"
}

func readSteamManifest(p string) (steamManifest, error) {
	var m steamManifest
	b, err := os.ReadFile(p)
	if err != nil {
		return m, err
	}
	if err := json.Unmarshal(b, &m); err != nil {
		return m, err
	}
	if len(m.Files) == 0 {
		return m, errors.New("manifest.json 为空")
	}
	return m, nil
}

// copyFileAtomic 普通原子复制（兼容 APFS 和 exFAT 外接硬盘），用于 Steam 仅约 145 MB 的两个核心文件。
func copyFileAtomic(src, dst string) error {
	if err := os.MkdirAll(filepath.Dir(dst), 0o755); err != nil {
		return err
	}
	in, err := os.Open(src)
	if err != nil {
		if os.IsPermission(err) {
			return errors.New(msgPerm)
		}
		return err
	}
	defer in.Close()
	tmp := dst + ".poe2zh.tmp"
	os.Remove(tmp)
	out, err := os.OpenFile(tmp, os.O_CREATE|os.O_WRONLY|os.O_TRUNC, 0o644)
	if err != nil {
		if os.IsPermission(err) {
			return errors.New(msgPerm)
		}
		return err
	}
	if _, err := io.Copy(out, in); err != nil {
		out.Close()
		os.Remove(tmp)
		if strings.Contains(err.Error(), "no space left") {
			return errors.New("磁盘空间不足（Steam 版至少要留 500 MB），清出空间后再试。")
		}
		return err
	}
	if err := out.Sync(); err != nil {
		out.Close()
		os.Remove(tmp)
		return err
	}
	if err := out.Close(); err != nil {
		os.Remove(tmp)
		return err
	}
	return os.Rename(tmp, dst)
}

func (s *Svc) localize(ctx context.Context, g string, sc bool) error {
	root := toolsRoot()
	if root == "" {
		return errors.New("找不到汉化工具（tools/ 和 lib/）")
	}
	if sc && !fileExists(filepath.Join(root, "tools/opencc_t2s.py")) {
		return errors.New("找不到繁转简工具（tools/opencc_t2s.py），请重新安装本软件")
	}
	if sc && !fileExists(filepath.Join(root, "tools/opencc/TSCharacters.txt")) {
		return errors.New("找不到 OpenCC 词库（tools/opencc/），请重新安装本软件")
	}
	if gameMode(g) == "steam" {
		return s.localizeSteam(ctx, g, root, sc)
	}
	langLabel := "繁体中文"
	if sc {
		langLabel = "简体中文（OpenCC 繁转简）"
	}
	ggpk, off, pt := filepath.Join(g, "Content.ggpk"), filepath.Join(g, "Content.ggpk.official"), filepath.Join(g, "Content.ggpk.patchtest")
	s.say("检查运行环境……")
	if e := envProblem(true); e != "" {
		return errors.New(e)
	}
	if ctx.Err() != nil {
		return errCancelled
	}
	s.say("检查当前状态……")
	st, why := readState(g)
	if ctx.Err() != nil {
		return errCancelled
	}
	if err := s.runPreflight(g, st); err != nil {
		return err
	}
	s.say("检查游戏版本……")
	gv := s.gameVer(g, true)
	if ctx.Err() != nil {
		return errCancelled
	}
	switch st {
	case "EN":
		if gv.Newer {
			return fmt.Errorf("官方已发布游戏更新（本机 %s → 最新 %s）。请先点「進入遊戲」用官方启动器更新，下载完后完全退出启动器（Cmd+Q），再回来汉化", gv.Local, gv.Server)
		}
		s.say("当前是英文原版，先保存英文原版副本（APFS 克隆）……")
		if err := clone(ggpk, off); err != nil {
			return err
		}
		if gv.Local != "" {
			os.WriteFile(officialVerFile(g), []byte(gv.Local+"\n"), 0o644)
		} else {
			os.Remove(officialVerFile(g))
		}
		writeBackupMeta(g, []string{"Content.ggpk.official"})
	case "ZH", "ZHS":
		if !fileExists(off) {
			return errors.New("当前已是中文版，但找不到英文原版副本 Content.ggpk.official")
		}
		if ov := officialVer(g); ov != "" && gv.Local != "" && ov != gv.Local {
			return fmt.Errorf("游戏已更新到 %s，但英文原版副本还是 %s 版，用它重新汉化会把游戏退回旧版。请点「還原英文」，再点「進入遊戲」让官方启动器更新到最新，下载完后退出启动器，再回来汉化", gv.Local, ov)
		}
		if gv.Newer {
			return fmt.Errorf("官方已发布游戏更新（本机 %s → 最新 %s）。请先点「還原英文」，再点「進入遊戲」让官方启动器更新，下载完后退出启动器，再回来汉化", gv.Local, gv.Server)
		}
		s.say("当前已是中文版，将基于英文原版副本重新生成%s。", langLabel)
	default:
		return errors.New(why)
	}
	s.say("生成测试副本并打补丁（%s）……（约 1 分钟）", langLabel)
	os.Remove(pt)
	if err := clone(off, pt); err != nil {
		return err
	}
	os.MkdirAll(filepath.Dir(logPath()), 0o755)
	lf, err := os.Create(logPath())
	if err != nil {
		return err
	}
	defer lf.Close()
	run := func(script string, args ...string) error {
		return s.runPyWithCtx(ctx, root, lf, script, args...)
	}
	fail := func(msg string) error {
		os.Remove(pt)
		b, _ := os.ReadFile(logPath())
		if e := explainPy(string(b)); e == msgCLT || e == msgPerm || strings.HasPrefix(e, "压缩库") {
			msg = e
		}
		return &detailErr{msg + "。完整日志：" + logPath() + "（反馈问题时请附上）", tailLines(string(b), 6)}
	}
	patchArgs := []string{pt}
	verifyArgs := []string{pt, off}
	if sc {
		optArgs := patchOptsArgs(loadAppConfig().Opts, true)
		patchArgs = append(optArgs, patchArgs...)
		verifyArgs = append(optArgs, verifyArgs...)
	}
	if err := run("patch_tw.py", patchArgs...); err != nil {
		if errors.Is(err, errCancelled) {
			os.Remove(pt)
			return errCancelled
		}
		return fail("打补丁失败（游戏可能大改版了，需要等汉化工具更新）")
	}
	s.say("核对补丁……")
	if err := run("verify_tw.py", verifyArgs...); err != nil {
		if errors.Is(err, errCancelled) {
			os.Remove(pt)
			return errCancelled
		}
		return fail("核对没通过，已放弃本次补丁")
	}
	if ctx.Err() != nil {
		os.Remove(pt)
		return errCancelled
	}
	if b, _ := os.ReadFile(logPath()); !strings.Contains(string(b), "OVERALL: PASS") {
		return fail("核对没通过，已放弃本次补丁")
	}
	s.setCancellable(false)
	if err := os.Rename(pt, ggpk); err != nil {
		return err
	}
	s.say("✅ 已切换为%s。请用本软件的「进入游戏」启动，不要用官方启动器。", langLabel)
	return nil
}

func (s *Svc) localizeSteam(ctx context.Context, g, root string, sc bool) error {
	langLabel := "繁体中文"
	shortLabel := "繁中"
	if sc {
		langLabel = "简体中文（OpenCC 繁转简）"
		shortLabel = "简中"
	}
	bakDir := filepath.Join(g, steamBackupDir)
	bakManifest := filepath.Join(bakDir, "manifest.json")
	staging := filepath.Join(g, steamStageDir)

	s.say("检查运行环境（Steam 版 · %s）……", shortLabel)
	if e := envProblem(true); e != "" {
		return errors.New(e)
	}
	if ctx.Err() != nil {
		return errCancelled
	}
	s.say("检查当前状态……")
	st, why := readState(g)
	if ctx.Err() != nil {
		return errCancelled
	}
	if err := s.runPreflight(g, st); err != nil {
		return err
	}
	s.say("检查 Steam 游戏版本……")
	gv := s.gameVer(g, true)
	if ctx.Err() != nil {
		return errCancelled
	}

	sourceOverlay := ""
	reusedAcrossBuild := false
	switch st {
	case "EN":
		if gv.SteamPending {
			return fmt.Errorf("Steam 有待安装的游戏更新（本机 %s → 最新 %s）。请先在 Steam 完成更新后再汉化", gv.Local, gv.Server)
		}
		if gv.Newer && gv.ServerVer != "" {
			s.say("⚠️ 提示：GGG 线上最新为 %s，但 Steam 当前无待装更新，将继续为本机当前版本汉化。", gv.ServerVer)
		}
		s.say("当前是英文原版，将在核对通过后自动备份原版索引与目标分包（约 145 MB，支持 APFS 与 exFAT）。")
	case "ZH", "ZHS":
		bm, berr := readSteamManifest(bakManifest)
		if berr != nil {
			return errors.New("当前已是中文版，但找不到英文原版备份 .poe2zh-official/manifest.json。请在 Steam 中「验证游戏文件的完整性」还原英文后再重新汉化")
		}
		if gv.SteamPending {
			return fmt.Errorf("Steam 有待安装的游戏更新（本机 %s → 最新 %s）。请先点「还原英文」，在 Steam 更新完成后再回来汉化", gv.Local, gv.Server)
		}
		if ov := officialVer(g); ov != "" && gv.Local != "" && ov != gv.Local {
			s.say("检测到 Steam Build 变更（%s → %s），正在校验补丁指纹以判断是否可免验证复用备份……", ov, gv.Local)
			if ok, reason := steamBackupFilesMatchPatched(g, bakDir, bm); ok {
				reusedAcrossBuild = true
				s.say("⚠️ 校验通过（%s）：Steam 未改动索引与目标分包，免去 136 GB 验证直接复用备份并更新版本记录。", reason)
			} else {
				return fmt.Errorf("Steam 游戏已更新到 %s，英文原版备份是 %s 版且无法确认文件未被改动（%s）。请先在 Steam「验证游戏文件的完整性」后再重新汉化", gv.Local, ov, reason)
			}
		} else if gv.Newer && gv.ServerVer != "" {
			s.say("⚠️ 提示：GGG 线上最新为 %s，但 Steam 当前无待装更新，将继续基于现有备份重新生成。", gv.ServerVer)
		}
		sourceOverlay = bakDir
		if !reusedAcrossBuild {
			s.say("当前已是中文版，将基于英文原版备份重新生成%s。", langLabel)
		}
	default:
		return errors.New(why)
	}

	s.say("在临时目录生成%s补丁……（约 25～35 秒）", shortLabel)
	os.RemoveAll(staging)
	os.MkdirAll(filepath.Dir(logPath()), 0o755)
	lf, err := os.Create(logPath())
	if err != nil {
		return err
	}
	defer lf.Close()
	run := func(script string, args ...string) error {
		return s.runPyWithCtx(ctx, root, lf, script, args...)
	}
	fail := func(msg string) error {
		os.RemoveAll(staging)
		b, _ := os.ReadFile(logPath())
		if e := explainPy(string(b)); e == msgCLT || e == msgPerm || strings.HasPrefix(e, "压缩库") {
			msg = e
		}
		return &detailErr{msg + "。完整日志：" + logPath() + "（反馈问题时请附上）", tailLines(string(b), 6)}
	}

	patchArgs := []string{"--steam", g, staging}
	verifyArgs := []string{"--steam", g, staging}
	if sc {
		optArgs := patchOptsArgs(loadAppConfig().Opts, true)
		patchArgs = append(optArgs, patchArgs...)
		verifyArgs = append(optArgs, verifyArgs...)
	}
	if sourceOverlay != "" {
		patchArgs = append(patchArgs, sourceOverlay)
		verifyArgs = append(verifyArgs, sourceOverlay)
	}
	if err := run("patch_tw.py", patchArgs...); err != nil {
		if errors.Is(err, errCancelled) {
			os.RemoveAll(staging)
			return errCancelled
		}
		return fail("打补丁失败（游戏可能大改版了，需要等汉化工具更新）")
	}
	s.say("核对补丁……")
	if err := run("verify_tw.py", verifyArgs...); err != nil {
		if errors.Is(err, errCancelled) {
			os.RemoveAll(staging)
			return errCancelled
		}
		return fail("核对没通过，已放弃本次补丁")
	}
	if ctx.Err() != nil {
		os.RemoveAll(staging)
		return errCancelled
	}
	if b, _ := os.ReadFile(logPath()); !strings.Contains(string(b), "OVERALL: PASS") {
		return fail("核对没通过，已放弃本次补丁")
	}

	m, err := readSteamManifest(filepath.Join(staging, "manifest.json"))
	if err != nil {
		os.RemoveAll(staging)
		return fmt.Errorf("读取补丁清单失败：%v", err)
	}

	// 进入最终备份与原子替换阶段（仅 1～2 秒），此时禁止中断以确保游戏文件完整
	s.setCancellable(false)

	if st == "EN" {
		s.say("保存英文原版备份（仅备份改动的 2 个文件）……")
		os.RemoveAll(bakDir)
		for _, rel := range m.Files {
			src := filepath.Join(g, filepath.FromSlash(rel))
			dst := filepath.Join(bakDir, filepath.FromSlash(rel))
			if err := copyFileAtomic(src, dst); err != nil {
				os.RemoveAll(bakDir)
				os.RemoveAll(staging)
				return fmt.Errorf("备份英文原版失败：%v", err)
			}
		}
		if err := copyFileAtomic(filepath.Join(staging, "manifest.json"), bakManifest); err != nil {
			os.RemoveAll(bakDir)
			os.RemoveAll(staging)
			return fmt.Errorf("写入备份清单失败：%v", err)
		}
		if gv.Local != "" {
			os.WriteFile(officialVerFile(g), []byte(gv.Local+"\n"), 0o644)
		} else {
			os.Remove(officialVerFile(g))
		}
		if gv.ServerVer != "" {
			os.WriteFile(officialGGGVerFile(g), []byte(gv.ServerVer+"\n"), 0o644)
		} else {
			os.Remove(officialGGGVerFile(g))
		}
		writeBackupMeta(g, m.Files)
	}

	s.say("写入%s文件到 Steam 目录……", shortLabel)
	// 先写分包文件，最后替换 _.index.bin，避免中途异常导致索引指向未写入的数据
	var indexRel string
	for _, rel := range m.Files {
		if strings.HasSuffix(strings.ToLower(rel), "_.index.bin") {
			indexRel = rel
			continue
		}
		if err := copyFileAtomic(filepath.Join(staging, filepath.FromSlash(rel)), filepath.Join(g, filepath.FromSlash(rel))); err != nil {
			os.RemoveAll(staging)
			return fmt.Errorf("写入 %s 失败：%v", rel, err)
		}
	}
	if indexRel != "" {
		if err := copyFileAtomic(filepath.Join(staging, filepath.FromSlash(indexRel)), filepath.Join(g, filepath.FromSlash(indexRel))); err != nil {
			os.RemoveAll(staging)
			return fmt.Errorf("写入 %s 失败：%v", indexRel, err)
		}
	}
	os.RemoveAll(staging)
	if reusedAcrossBuild && gv.Local != "" {
		os.WriteFile(officialVerFile(g), []byte(gv.Local+"\n"), 0o644)
	}
	if err := writeSteamPatchedState(g, bakDir, m, gv.Local, gv.ServerVer); err != nil {
		s.say("⚠️ 写入补丁指纹失败（不影响游戏运行）：%v", err)
	}
	s.say("✅ 已切换为%s（Steam 版）。可直接点「进入游戏」或在 Steam 中正常启动；Steam 更新游戏后重新点一次「一键汉化」即可。", langLabel)
	return nil
}

func (s *Svc) restoreSteam(g string) error {
	bakDir := filepath.Join(g, steamBackupDir)
	m, err := readSteamManifest(filepath.Join(bakDir, "manifest.json"))
	if err != nil {
		return errors.New("找不到英文原版备份 .poe2zh-official/manifest.json（也可以在 Steam 中右键游戏 → 属性 → 验证游戏文件的完整性来还原）")
	}
	for _, rel := range m.Files {
		if !fileExists(filepath.Join(bakDir, filepath.FromSlash(rel))) {
			return fmt.Errorf("备份文件不完整，缺少 %s（可在 Steam 验证游戏文件完整性来还原）", rel)
		}
	}
	s.say("用英文原版备份还原 Steam 文件……")
	// 先还原 _.index.bin，再还原分包文件
	for _, rel := range m.Files {
		if strings.HasSuffix(strings.ToLower(rel), "_.index.bin") {
			if err := copyFileAtomic(filepath.Join(bakDir, filepath.FromSlash(rel)), filepath.Join(g, filepath.FromSlash(rel))); err != nil {
				return fmt.Errorf("还原 %s 失败：%v", rel, err)
			}
		}
	}
	for _, rel := range m.Files {
		if !strings.HasSuffix(strings.ToLower(rel), "_.index.bin") {
			if err := copyFileAtomic(filepath.Join(bakDir, filepath.FromSlash(rel)), filepath.Join(g, filepath.FromSlash(rel))); err != nil {
				return fmt.Errorf("还原 %s 失败：%v", rel, err)
			}
		}
	}
	os.Remove(steamPatchedStateFile(bakDir))
	return nil
}

func (s *Svc) Restore() error {
	g, _, err := s.begin("还原英文", false)
	if err != nil {
		return err
	}
	go func() {
		err := func() error {
			if gameMode(g) == "steam" {
				if err := s.restoreSteam(g); err != nil {
					return err
				}
				s.say("✅ 已还原为英文原版（Steam 版）。现在可以放心在 Steam 中更新或验证游戏文件。")
				return nil
			}
			off := filepath.Join(g, "Content.ggpk.official")
			if !fileExists(off) {
				return errors.New("找不到英文原版副本 Content.ggpk.official")
			}
			s.say("用英文原版副本还原……")
			if err := clone(off, filepath.Join(g, "Content.ggpk")); err != nil {
				return err
			}
			s.say("✅ 已还原为英文原版。现在可以正常使用官方启动器（游戏有更新时它会自动下载）。")
			return nil
		}()
		if err == nil {
			recordBaseline(g, "")
		}
		s.finish(err, "EN")
	}()
	return nil
}

func (s *Svc) RestoreV1() error {
	g, _, err := s.begin("切回上一版繁中", false)
	if err != nil {
		return err
	}
	go func() {
		s.finish(func() error {
			v1 := filepath.Join(g, "Content.ggpk.zh-v1")
			if !fileExists(v1) {
				return errors.New("找不到上一版繁中 Content.ggpk.zh-v1")
			}
			s.say("切回上一版繁中……")
			if err := clone(v1, filepath.Join(g, "Content.ggpk")); err != nil {
				return err
			}
			s.say("✅ 已切回上一版繁中。")
			return nil
		}(), "ZH")
	}()
	return nil
}

// Launch 官网版繁中状态带 --nopatch 启动，Steam 版直接通过 Steam 协议启动。
func (s *Svc) Launch() (string, error) {
	s.mu.Lock()
	g, busy := s.path, s.prog.Busy
	s.mu.Unlock()
	if busy {
		return "", errors.New("请等当前任务完成")
	}
	mode := gameMode(g)
	if mode == "" {
		return "", errors.New("还没有找到游戏目录")
	}
	if gameRunning() {
		return "", errors.New("游戏已经在运行")
	}
	st := s.Refresh().State
	if mode == "steam" {
		if err := exec.Command("/usr/bin/open", "steam://rungameid/"+steamAppID).Start(); err != nil {
			return "", err
		}
		if st == "ZHS" {
			return "已通过 Steam 启动简中版（普通启动不会还原汉化；仅 Steam 更新游戏后需重新一键汉化）", nil
		}
		if st == "ZH" {
			return "已通过 Steam 启动繁中版（普通启动不会还原汉化；仅 Steam 更新游戏后需重新一键汉化）", nil
		}
		return "已通过 Steam 启动游戏（英文原版）", nil
	}
	var c *exec.Cmd
	msg := "已启动（英文原版，官方启动器会正常更新）"
	if isLocalized(st) {
		c = exec.Command(filepath.Join(g, appExe), "--nopatch")
		label := "繁中版"
		if st == "ZHS" {
			label = "简中版"
		}
		msg = "已启动" + label + "：等启动器显示 Connecting… 时，直接点右下角 Launch 进入游戏（不会还原汉化）"
	} else {
		c = exec.Command("/usr/bin/open", filepath.Join(g, "Path of Exile 2.app"))
	}
	c.Dir = home()
	c.SysProcAttr = &syscall.SysProcAttr{Setsid: true}
	if err := c.Start(); err != nil {
		return "", err
	}
	go c.Wait()
	return msg, nil
}

// ── 游戏版本检测 ──
// 官方启动器每次更新时会向补丁服务器查询最新版本，并在 Cache/Logs/Client.txt 记一行
// "Web root: https://patch-poe2.poecdn.com/<版本>/"。本机版本取日志里最后一条，最新版本向补丁服务器查询（与启动器相同的匿名请求）。

const patchServer = "patch.pathofexile2.com:13060"

var reWebRoot = regexp.MustCompile(`patch-poe2\.poecdn\.com/([0-9]+(?:\.[0-9]+)+)/`)

// serverGameVer 向官方补丁服务器查询当前最新的游戏版本号。
func serverGameVer() (string, error) {
	c, err := net.DialTimeout("tcp", patchServer, 6*time.Second)
	if err != nil {
		return "", err
	}
	defer c.Close()
	c.SetDeadline(time.Now().Add(8 * time.Second))
	if _, err := c.Write([]byte{1, 6}); err != nil {
		return "", err
	}
	var buf []byte
	tmp := make([]byte, 1024)
	for len(buf) < 8192 {
		n, err := c.Read(tmp)
		buf = append(buf, tmp[:n]...)
		// 回复里是 UTF-16LE 字符串，网址都是 ASCII，去掉 0 字节即可匹配
		if m := reWebRoot.FindSubmatch(bytes.ReplaceAll(buf, []byte{0}, nil)); m != nil {
			return string(m[1]), nil
		}
		if err != nil {
			break
		}
	}
	return "", errors.New("补丁服务器的回复里没有版本号")
}

// serverGameVerInfoCached 向官方补丁服务器查询最新版本号；若版本号未变且已有发布时间缓存，则跳过 HEAD 请求。
func serverGameVerInfoCached(cachedVer string, cachedMod time.Time) (string, time.Time, error) {
	v, err := serverGameVer()
	if err != nil {
		return "", time.Time{}, err
	}
	if v == cachedVer && !cachedMod.IsZero() {
		return v, cachedMod, nil
	}
	var mod time.Time
	req, err := http.NewRequest("HEAD", "https://patch-poe2.poecdn.com/"+v+"/Bundles2/_.index.bin", nil)
	if err == nil {
		req.Header.Set("User-Agent", "poe2zh-helper/"+version)
		if resp, herr := (&http.Client{Timeout: 5 * time.Second}).Do(req); herr == nil {
			resp.Body.Close()
			if lm := resp.Header.Get("Last-Modified"); lm != "" {
				if t, perr := http.ParseTime(lm); perr == nil {
					mod = t
				}
			}
		}
	}
	return v, mod, nil
}

type gameVerCache struct {
	Ver string    `json:"ver"`
	Mod time.Time `json:"mod"`
	At  time.Time `json:"at"`
}

func gameVerCacheFile() string {
	return filepath.Join(home(), "Library/Application Support/PoE2-zh-helper/gamever_cache.json")
}

func loadGameVerCache() (string, time.Time, time.Time) {
	b, err := os.ReadFile(gameVerCacheFile())
	if err != nil {
		return "", time.Time{}, time.Time{}
	}
	var c gameVerCache
	if err := json.Unmarshal(b, &c); err != nil || c.Ver == "" {
		return "", time.Time{}, time.Time{}
	}
	return c.Ver, c.Mod, c.At
}

func saveGameVerCache(v string, mod, at time.Time) {
	if v == "" {
		return
	}
	p := gameVerCacheFile()
	if err := os.MkdirAll(filepath.Dir(p), 0o755); err != nil {
		return
	}
	b, err := json.Marshal(gameVerCache{Ver: v, Mod: mod, At: at})
	if err != nil {
		return
	}
	tmp := p + ".tmp"
	if os.WriteFile(tmp, b, 0o644) == nil {
		_ = os.Rename(tmp, p)
	}
}

func formatLocalTime(t time.Time) string {
	if t.IsZero() {
		return ""
	}
	return t.Local().Format("2006-01-02 15:04")
}

// localGameVer 从游戏日志里找最后一次官方启动器更新到的版本；找不到返回 ""。
func localGameVer(g string) string {
	f, err := os.Open(filepath.Join(g, "Cache/Logs/Client.txt"))
	if err != nil {
		return ""
	}
	defer f.Close()
	st, err := f.Stat()
	if err != nil {
		return ""
	}
	key := []byte("Web root: https://patch-poe2.poecdn.com/")
	const chunk = 8 << 20
	for end := st.Size(); end > 0; {
		start := end - chunk
		if start < 0 {
			start = 0
		}
		hi := end + 128 // 与上一块重叠一点，避免一行被切在两块之间
		if hi > st.Size() {
			hi = st.Size()
		}
		buf := make([]byte, hi-start)
		if _, err := f.ReadAt(buf, start); err != nil && !errors.Is(err, io.EOF) {
			return ""
		}
		if i := bytes.LastIndex(buf, key); i >= 0 {
			if m := reWebRoot.FindSubmatch(buf[i:]); m != nil {
				return string(m[1])
			}
		}
		end = start
	}
	return ""
}

func officialVerFile(g string) string {
	if gameMode(g) == "steam" {
		return filepath.Join(g, steamBackupDir, "version")
	}
	return filepath.Join(g, "Content.ggpk.official.version")
}

// officialVer 是英文原版副本对应的游戏版本（v1.0.3 起汉化时记录；旧副本没有记录则为 ""）。
func officialVer(g string) string {
	b, _ := os.ReadFile(officialVerFile(g))
	return strings.TrimSpace(string(b))
}

func officialGGGVerFile(g string) string {
	return filepath.Join(g, steamBackupDir, "ggg_version")
}

func officialGGGVer(g string) string {
	b, _ := os.ReadFile(officialGGGVerFile(g))
	return strings.TrimSpace(string(b))
}

var (
	reAcfBuild   = regexp.MustCompile(`"buildid"\s+"(\d+)"`)
	reAcfTarget  = regexp.MustCompile(`"TargetBuildID"\s+"(\d+)"`)
	reAcfUpdated = regexp.MustCompile(`"LastUpdated"\s+"(\d+)"`)
)

// steamBuildVer 从 Steam 的 appmanifest_2694490.acf 读取本机 buildid、待更新 TargetBuildID 与最后更新时间。
func steamBuildVer(g string) (local, target string, updatedAt time.Time) {
	acf := filepath.Join(g, "../../appmanifest_"+steamAppID+".acf")
	b, err := os.ReadFile(acf)
	if err != nil {
		return "", "", time.Time{}
	}
	if m := reAcfBuild.FindSubmatch(b); m != nil {
		local = string(m[1])
	}
	if m := reAcfTarget.FindSubmatch(b); m != nil {
		target = string(m[1])
	}
	if m := reAcfUpdated.FindSubmatch(b); m != nil {
		if sec, err := strconv.ParseInt(string(m[1]), 10, 64); err == nil && sec > 0 {
			updatedAt = time.Unix(sec, 0)
		}
	}
	return local, target, updatedAt
}

// GameVer 是本机游戏版本与官方最新版本的比较结果。
type GameVer struct {
	Mode         string `json:"mode,omitempty"`   // steam / standalone
	Local        string `json:"local"`            // 本机版本（Steam Build 或官网版本号）
	LocalDate    string `json:"localDate"`        // 本机最后更新日期（YYYY-MM-DD HH:MM）
	Server       string `json:"server"`           // 待更新目标版本（Steam Build 或 GGG 官方版本）
	ServerVer    string `json:"serverVer"`        // GGG 官方补丁服务器最新版本号
	ServerDate   string `json:"serverDate"`       // GGG 官方补丁发布日期（YYYY-MM-DD HH:MM）
	Newer        bool   `json:"newer"`            // 官方或 Steam 有未安装的更新
	SteamPending bool   `json:"steamPending"`     // Steam appmanifest 明确标记有待下载的新 Build
	Cached       bool   `json:"cached,omitempty"` // 来自本地磁盘缓存的瞬时快照
	Err          string `json:"err"`              // 查询服务器失败的原因
}

func (s *Svc) ensureServerCacheLoaded() (string, time.Time, time.Time) {
	s.mu.Lock()
	if !s.srvLoaded {
		v, mod, at := loadGameVerCache()
		s.srvVer, s.srvMod, s.srvAt, s.srvLoaded = v, mod, at, true
	}
	v, mod, at := s.srvVer, s.srvMod, s.srvAt
	s.mu.Unlock()
	return v, mod, at
}

// serverVer 带 1 分钟缓存、磁盘持久化与并发合并地查询官方最新版本号和发布时间。
func (s *Svc) serverVer(force bool) (string, time.Time, error) {
	s.srvMu.Lock()
	defer s.srvMu.Unlock()
	cv, cmod, cat := s.ensureServerCacheLoaded()
	if !force && cv != "" && !cat.IsZero() && time.Since(cat) < time.Minute {
		return cv, cmod, nil
	}
	v, mod, err := serverGameVerInfoCached(cv, cmod)
	if err != nil {
		return "", time.Time{}, err
	}
	now := time.Now()
	s.mu.Lock()
	s.srvVer, s.srvMod, s.srvAt, s.srvLoaded = v, mod, now, true
	s.mu.Unlock()
	saveGameVerCache(v, mod, now)
	return v, mod, nil
}

// steamEffectiveOfficialGGG 仅在原版备份对应的 Steam Build 与当前本机 Build 一致时，才采用备份里记录的 GGG 版本号；
// 当 Steam 已更新到新 Build（旧备份尚未被本次汉化覆盖）时返回空，避免拿旧备份的版本号误判当前本机过期。
func steamEffectiveOfficialGGG(localBuild, backupBuild, backupGGG string) string {
	if localBuild != "" && backupBuild == localBuild {
		return backupGGG
	}
	return ""
}

func steamHasNewerGGG(officialGGG, serverVer string, localUpdated, serverMod time.Time) bool {
	if serverVer != "" && officialGGG != "" && newerThan(serverVer, officialGGG) {
		return true
	}
	if !localUpdated.IsZero() && !serverMod.IsZero() && serverMod.After(localUpdated.Add(10*time.Minute)) {
		return true
	}
	return false
}

func (s *Svc) buildGameVer(g, srvVer string, srvMod time.Time, srvErr error, cached bool) GameVer {
	mode := gameMode(g)
	if mode == "steam" {
		local, target, updatedAt := steamBuildVer(g)
		r := GameVer{
			Mode:      mode,
			LocalDate: formatLocalTime(updatedAt),
			Cached:    cached,
		}
		if local != "" {
			r.Local = "Build " + local
		}
		effGGG := steamEffectiveOfficialGGG(r.Local, officialVer(g), officialGGGVer(g))
		if srvErr == nil && srvVer != "" {
			r.ServerVer = srvVer
			r.ServerDate = formatLocalTime(srvMod)
			if steamHasNewerGGG(effGGG, srvVer, updatedAt, srvMod) {
				r.Newer = true
				r.Server = "官方 " + srvVer
			}
		} else if srvErr != nil {
			r.Err = "查不到 GGG 线上版本"
		}
		if target != "" && target != "0" && target != local {
			r.Server = "Build " + target
			r.Newer = true
			r.SteamPending = true
		} else if !r.Newer && local != "" && (!cached || srvVer != "") {
			r.Server = r.Local
		}
		return r
	}
	r := GameVer{Mode: mode, Local: localGameVer(g), Cached: cached}
	if st, err := os.Stat(filepath.Join(g, "Content.ggpk")); err == nil {
		r.LocalDate = formatLocalTime(st.ModTime())
	}
	if srvErr != nil {
		r.Err = "查不到官方最新版本（网络不通？）"
		return r
	}
	if srvVer != "" {
		r.Server = srvVer
		r.ServerVer = srvVer
		r.ServerDate = formatLocalTime(srvMod)
		r.Newer = r.Local != "" && newerThan(srvVer, r.Local)
	}
	return r
}

func (s *Svc) gameVer(g string, force bool) GameVer {
	v, mod, err := s.serverVer(force)
	return s.buildGameVer(g, v, mod, err, false)
}

// GameVersionCached 仅读取本地版本信息与磁盘缓存的官方版本（零网络，用于启动首帧秒开显示）。
func (s *Svc) GameVersionCached() GameVer {
	s.mu.Lock()
	g := s.path
	s.mu.Unlock()
	if !validGame(g) {
		return GameVer{}
	}
	v, mod, _ := s.ensureServerCacheLoaded()
	return s.buildGameVer(g, v, mod, nil, true)
}

// GameVersion 给界面用：比较本机游戏版本和官方最新版本。
func (s *Svc) GameVersion(force bool) GameVer {
	s.mu.Lock()
	g := s.path
	s.mu.Unlock()
	if !validGame(g) {
		return GameVer{}
	}
	return s.gameVer(g, force)
}

// UpdateGame 为官方更新做准备：繁中状态先还原英文，然后打开官方启动器或 Steam 让它更新。
func (s *Svc) UpdateGame() error {
	g, _, err := s.begin("更新游戏", false)
	if err != nil {
		return err
	}
	go func() {
		s.finish(func() error {
			mode := gameMode(g)
			st, why := readState(g)
			if mode == "steam" {
				switch st {
				case "ZH", "ZHS":
					if err := s.restoreSteam(g); err != nil {
						return err
					}
				case "EN":
				default:
					return errors.New(why)
				}
				s.say("打开 Steam 下载页面……")
				if err := exec.Command("/usr/bin/open", "steam://open/downloads").Run(); err != nil {
					return fmt.Errorf("打不开 Steam：%v", err)
				}
				s.say("✅ 已打开 Steam。请在 Steam 更新完成后，回来点「一键汉化」。")
				return nil
			}
			switch st {
			case "ZH", "ZHS":
				off := filepath.Join(g, "Content.ggpk.official")
				if !fileExists(off) {
					return errors.New("找不到英文原版副本 Content.ggpk.official，无法还原")
				}
				s.say("先用英文原版副本还原……")
				if err := clone(off, filepath.Join(g, "Content.ggpk")); err != nil {
					return err
				}
			case "EN":
			default:
				return errors.New(why)
			}
			s.say("打开官方启动器……")
			if err := exec.Command("/usr/bin/open", filepath.Join(g, "Path of Exile 2.app")).Run(); err != nil {
				return fmt.Errorf("打不开官方启动器：%v", err)
			}
			s.say("✅ 官方启动器已打开，它会自动下载更新。下载完成后先完全退出启动器（Cmd+Q），再回来点「一键汉化」。")
			return nil
		}(), "")
	}()
	return nil
}

func main() {
	s := &Svc{path: detect()}
	mygo.Bind(s)
	web, _ := fs.Sub(webFS, "web")
	mygo.SetFrontend(web)
	mygo.App.WhenReady(func() {
		win := mygo.NewWindow(mygo.WindowOptions{Title: "流放之路 2 汉化助手", URL: "/", Width: 1000, Height: 772})
		if out := os.Getenv("POE2ZH_SNAPSHOT"); out != "" { // 自检：逐个界面状态截图后退出（只改界面，不调用任何操作）
			go func() {
				time.Sleep(8 * time.Second)
				shot := func(name string) {
					if png, err := win.CapturePage(); err == nil {
						os.WriteFile(out+"-"+name+".png", png, 0o644)
					}
				}
				shot("real")
				win.Page().Eval("window.__noPoll = true; if (window.__still) document.head.insertAdjacentHTML('beforeend', '<style>*{animation:none!important;transition:none!important}</style>')")
				for _, k := range []string{"en", "busy", "done", "missing", "running", "help", "fail", "update", "gupdate"} {
					win.Page().Eval("window.__demo('" + k + "')")
					time.Sleep(2500 * time.Millisecond)
					win.CapturePage()
					time.Sleep(300 * time.Millisecond)
					shot(k)
				}
				win.Page().Eval("document.getElementById('app').scrollTop = 1e9; window.__demo('en')")
				time.Sleep(2500 * time.Millisecond)
				win.CapturePage()
				time.Sleep(300 * time.Millisecond)
				shot("bottom")
				mygo.App.Quit()
			}()
		}
	})
	if err := mygo.App.Run(); err != nil {
		log.Fatal(err)
	}
}
