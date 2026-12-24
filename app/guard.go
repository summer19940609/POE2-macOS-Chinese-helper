package main

// v1.0.21 新增三件套：
// 1. 游戏更新检测：记录上次汉化时的 Build 与索引指纹，Steam/官网更新覆盖汉化后主动提示一键重新汉化。
// 2. 备份元数据与校验：汉化前自动备份时写 backup_meta.json（时间/版本/文件指纹），可一键校验备份完整性。
// 3. 兼容性预检：汉化前先验目录、工具、索引可读性、磁盘空间、备份完整性，不兼容明确报错，不打一半失败。

import (
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
	"time"
)

// indexSig 是游戏索引文件的指纹：Steam 用 _.index.bin 的 SHA-256；
// 官网版 Content.ggpk 太大（约 147 GB），只用大小+修改时间。
func indexSig(g string) string {
	switch gameMode(g) {
	case "steam":
		p := filepath.Join(g, "Bundles2/_.index.bin")
		if sum, err := fileSHA256(p); err == nil {
			return "sha256:" + sum
		}
	case "standalone":
		if st, err := os.Stat(filepath.Join(g, "Content.ggpk")); err == nil {
			return fmt.Sprintf("ggpk:%d:%d", st.Size(), st.ModTime().Unix())
		}
	}
	return ""
}

func currentBuild(g string) string {
	if gameMode(g) == "steam" {
		if local, _, _ := steamBuildVer(g); local != "" {
			return "Build " + local
		}
		return ""
	}
	return localGameVer(g)
}

// recordBaseline 在汉化/还原成功后记录当前 Build 与索引指纹，供更新检测比对。
func recordBaseline(g, lang string) {
	cfg := loadAppConfig()
	if lang != "" {
		cfg.LastLang = lang
		cfg.LastLocalizedAt = time.Now().Format("2006-01-02 15:04")
	}
	cfg.LastBuild = currentBuild(g)
	cfg.LastIndexSig = indexSig(g)
	_ = saveAppConfig(cfg)
}

// needsRepatch 判断游戏是否已被更新覆盖汉化、需要重新汉化（纯函数，便于测试）。
// 只有拿得出证据（Build 变了或索引指纹变了）且当前已变回英文时才提示，避免误报。
func needsRepatch(lastLang, lastBuild, lastSig, curBuild, curSig, state string) bool {
	if lastLang == "" || state != "EN" {
		return false
	}
	if lastBuild != "" && curBuild != "" && lastBuild != curBuild {
		return true
	}
	if lastSig != "" && curSig != "" && lastSig != curSig {
		return true
	}
	return false
}

type WatchStatus struct {
	NeedsRepatch bool   `json:"needsRepatch"`
	LastLang     string `json:"lastLang"`
	LastBuild    string `json:"lastBuild"`
	CurBuild     string `json:"curBuild"`
	LastAt       string `json:"lastAt"`
	Msg          string `json:"msg"`
}

// WatchStatus 供界面轮询：检测游戏更新是否已覆盖汉化。
func (s *Svc) WatchStatus() WatchStatus {
	s.mu.Lock()
	g, st, busy := s.path, s.state, s.prog.Busy
	s.mu.Unlock()
	cfg := loadAppConfig()
	w := WatchStatus{LastLang: cfg.LastLang, LastBuild: cfg.LastBuild, LastAt: cfg.LastLocalizedAt}
	if !validGame(g) || busy {
		return w
	}
	if st == "" {
		st, _ = readState(g)
		s.mu.Lock()
		if s.state == "" {
			s.state = st
		}
		s.mu.Unlock()
	}
	w.CurBuild = currentBuild(g)
	w.NeedsRepatch = needsRepatch(cfg.LastLang, cfg.LastBuild, cfg.LastIndexSig, w.CurBuild, indexSig(g), st)
	if w.NeedsRepatch {
		lang := "繁中"
		if cfg.LastLang == "zhs" {
			lang = "简中"
		}
		w.Msg = fmt.Sprintf("检测到游戏已更新（%s → %s），汉化已被覆盖。点「一键重新汉化」恢复%s。", orUnknown(cfg.LastBuild), orUnknown(w.CurBuild), lang)
	}
	return w
}

func orUnknown(s string) string {
	if s == "" {
		return "未知版本"
	}
	return s
}

// ── 备份元数据与校验 ──

type backupMeta struct {
	CreatedAt string                  `json:"created_at"`
	Mode      string                  `json:"mode"`
	Build     string                  `json:"build"`
	Files     map[string]steamFileSig `json:"files"`
}

func backupMetaPath(g string) string {
	if gameMode(g) == "steam" {
		return filepath.Join(g, steamBackupDir, "backup_meta.json")
	}
	return filepath.Join(g, "Content.ggpk.official.meta.json")
}

// writeBackupMeta 在自动备份完成后记录备份时间、版本与文件指纹（失败不影响汉化）。
func writeBackupMeta(g string, relFiles []string) {
	meta := backupMeta{
		CreatedAt: time.Now().Format("2006-01-02 15:04:05"),
		Mode:      gameMode(g),
		Build:     currentBuild(g),
		Files:     map[string]steamFileSig{},
	}
	base := g
	if meta.Mode == "steam" {
		base = filepath.Join(g, steamBackupDir)
	}
	for _, rel := range relFiles {
		fp := filepath.Join(base, filepath.FromSlash(rel))
		st, err := os.Stat(fp)
		if err != nil {
			continue
		}
		sig := steamFileSig{Size: st.Size()}
		// 官网版 ggpk 太大，只记大小；Steam 两个文件记 SHA-256。
		if meta.Mode == "steam" {
			sig.SHA256, _ = fileSHA256(fp)
		}
		meta.Files[rel] = sig
	}
	if b, err := json.MarshalIndent(meta, "", "  "); err == nil {
		_ = os.WriteFile(backupMetaPath(g), append(b, '\n'), 0o644)
	}
}

type BackupInfo struct {
	Exists    bool     `json:"exists"`
	CreatedAt string   `json:"createdAt"`
	Build     string   `json:"build"`
	SizeMB    float64  `json:"sizeMB"`
	Verified  bool     `json:"verified"`
	Lines     []string `json:"lines"`
}

// VerifyBackup 校验英文原版备份是否完整（只读）。旧版备份没有 meta 时按清单/文件存在性校验。
func (s *Svc) VerifyBackup() BackupInfo {
	s.mu.Lock()
	g := s.path
	s.mu.Unlock()
	var info BackupInfo
	mode := gameMode(g)
	if mode == "" {
		info.Lines = []string{"❌ 还没有找到游戏目录"}
		return info
	}
	var meta backupMeta
	hasMeta := false
	if b, err := os.ReadFile(backupMetaPath(g)); err == nil && json.Unmarshal(b, &meta) == nil {
		hasMeta = true
		info.CreatedAt, info.Build = meta.CreatedAt, meta.Build
	}
	ok := true
	var total int64
	check := func(base, rel string) {
		fp := filepath.Join(base, filepath.FromSlash(rel))
		st, err := os.Stat(fp)
		if err != nil || st.Size() == 0 {
			ok = false
			info.Lines = append(info.Lines, "❌ 备份缺少或为空："+rel)
			return
		}
		total += st.Size()
		if hasMeta {
			if want, has := meta.Files[rel]; has {
				if want.Size != st.Size() {
					ok = false
					info.Lines = append(info.Lines, fmt.Sprintf("❌ %s 大小与备份记录不一致（记录 %d，实际 %d）", rel, want.Size, st.Size()))
					return
				}
				if want.SHA256 != "" {
					got, err := fileSHA256(fp)
					if err != nil || !strings.EqualFold(got, want.SHA256) {
						ok = false
						info.Lines = append(info.Lines, "❌ "+rel+" 指纹与备份记录不一致，备份可能已损坏")
						return
					}
				}
			}
		}
		info.Lines = append(info.Lines, "✅ "+rel+" 完整")
	}
	if mode == "steam" {
		bakDir := filepath.Join(g, steamBackupDir)
		m, err := readSteamManifest(filepath.Join(bakDir, "manifest.json"))
		if err != nil {
			info.Lines = []string{"⚠️ 尚未生成英文原版备份（首次点击「一键汉化」后会自动创建）"}
			return info
		}
		info.Exists = true
		for _, rel := range m.Files {
			check(bakDir, rel)
		}
	} else {
		if !fileExists(filepath.Join(g, "Content.ggpk.official")) {
			info.Lines = []string{"⚠️ 尚未生成英文原版备份（首次点击「一键汉化」后会自动创建）"}
			return info
		}
		info.Exists = true
		check(g, "Content.ggpk.official")
	}
	info.SizeMB = float64(total) / 1024 / 1024
	info.Verified = ok
	if !hasMeta {
		info.Lines = append(info.Lines, "（旧版备份没有指纹记录，仅校验文件存在与大小；下次汉化时会自动补记）")
	}
	if ok {
		info.Lines = append([]string{fmt.Sprintf("✅ 备份完整：%s · %.0f MB%s", orUnknown(info.Build), info.SizeMB,
			map[bool]string{true: " · 备份于 " + info.CreatedAt, false: ""}[info.CreatedAt != ""])}, info.Lines...)
	} else {
		info.Lines = append([]string{"❌ 备份不完整，建议先在 Steam 验证游戏文件完整性（官网版用官方启动器修复）后重新汉化"}, info.Lines...)
	}
	return info
}

// ── 兼容性预检 ──

type PreflightItem struct {
	Name   string `json:"name"`
	OK     bool   `json:"ok"`
	Hard   bool   `json:"hard"` // 硬失败：不通过则不开始汉化
	Detail string `json:"detail"`
}

type Preflight struct {
	OK    bool            `json:"ok"`
	Items []PreflightItem `json:"items"`
	Lines []string        `json:"lines"`
}

func diskFreeMB(path string) (int64, error) {
	out, err := exec.Command("/bin/df", "-k", path).Output()
	if err != nil {
		return 0, err
	}
	lines := strings.Split(strings.TrimSpace(string(out)), "\n")
	if len(lines) < 2 {
		return 0, errors.New("df 输出异常")
	}
	fields := strings.Fields(lines[len(lines)-1])
	if len(fields) < 4 {
		return 0, errors.New("df 输出异常")
	}
	availKB, err := strconv.ParseInt(fields[3], 10, 64)
	if err != nil {
		return 0, err
	}
	return availKB / 1024, nil
}

// preflightChecks 是预检核心（state 由调用方传入，避免重复读资源包）。
func preflightChecks(g, state string) Preflight {
	var pf Preflight
	add := func(name string, ok, hard bool, detail string) {
		pf.Items = append(pf.Items, PreflightItem{Name: name, OK: ok, Hard: hard, Detail: detail})
	}
	mode := gameMode(g)
	add("游戏目录", mode != "", true, map[string]string{"steam": "Steam 版", "standalone": "官网独立版", "": "未识别到有效的游戏目录"}[mode])
	if mode == "" {
		pf.Lines = preflightLines(pf)
		return pf
	}
	root := toolsRoot()
	add("汉化工具", root != "", true, map[bool]string{true: root, false: "找不到 tools/ 与 lib/，请重新安装本软件"}[root != ""])
	if e := envProblem(false); e != "" {
		add("Python 环境", false, true, e)
	} else {
		add("Python 环境", true, true, python())
	}
	add("游戏未运行", !gameRunning(), true, map[bool]string{true: "游戏与启动器已退出", false: "请先完全退出游戏和启动器"}[!gameRunning()])

	// 索引/资源包可读性：Steam 查 _.index.bin，官网版查 Content.ggpk。
	idxRel, needMB := "Bundles2/_.index.bin", int64(500)
	if mode == "standalone" {
		idxRel, needMB = "Content.ggpk", 2048
	}
	idx := filepath.Join(g, filepath.FromSlash(idxRel))
	if f, err := os.Open(idx); err != nil {
		detail := "打不开 " + idxRel + "：" + err.Error()
		if os.IsPermission(err) {
			detail = msgPerm
		}
		add("数据包位置", false, true, detail)
	} else {
		st, _ := f.Stat()
		f.Close()
		if st == nil || st.Size() == 0 {
			add("数据包位置", false, true, idxRel+" 为空，游戏可能未下载完整，请先在 Steam/官方启动器修复")
		} else {
			add("数据包位置", true, true, fmt.Sprintf("%s（%.0f MB）", idxRel, float64(st.Size())/1024/1024))
		}
	}
	if mode == "steam" {
		// 目标分包目录须存在（具体分包由补丁脚本按索引定位，这里只验 Bundles2 可读）。
		ents, err := os.ReadDir(filepath.Join(g, "Bundles2"))
		add("Bundles2 分包", err == nil && len(ents) > 0, true,
			map[bool]string{true: fmt.Sprintf("共 %d 个文件", len(ents)), false: "Bundles2 目录不可读或为空，游戏可能未下载完整"}[err == nil && len(ents) > 0])
	}
	if free, err := diskFreeMB(g); err != nil {
		add("磁盘空间", true, false, "无法读取剩余空间，跳过此项")
	} else {
		add("磁盘空间", free >= needMB, true, fmt.Sprintf("剩余 %d MB，需要至少 %d MB", free, needMB))
	}
	// 已是中文时，备份必须完整，否则重打会无源可用。
	if isLocalized(state) {
		s := &Svc{path: g}
		bi := s.VerifyBackup()
		add("原版备份", bi.Exists && bi.Verified, true,
			map[bool]string{true: "备份完整，可基于原版重新生成", false: "当前已是中文版但原版备份不完整，请先验证游戏文件完整性"}[bi.Exists && bi.Verified])
	} else if state == "EN" {
		add("原版备份", true, false, "当前英文原版，汉化前会自动备份")
	}
	pf.OK = true
	for _, it := range pf.Items {
		if it.Hard && !it.OK {
			pf.OK = false
		}
	}
	pf.Lines = preflightLines(pf)
	return pf
}

func preflightLines(pf Preflight) []string {
	lines := []string{"兼容性预检："}
	for _, it := range pf.Items {
		mark := "✅"
		if !it.OK {
			mark = "❌"
		}
		lines = append(lines, fmt.Sprintf("%s %s：%s", mark, it.Name, it.Detail))
	}
	if pf.OK {
		lines = append(lines, "✅ 预检通过，可以汉化。")
	} else {
		lines = append(lines, "❌ 预检未通过，已阻止汉化（游戏文件未被改动）。按上面 ❌ 的说明处理后再试。")
	}
	return lines
}

// Preflight 供界面「预检」按钮调用（只读）。
func (s *Svc) Preflight() Preflight {
	s.mu.Lock()
	g, st := s.path, s.state
	s.mu.Unlock()
	if validGame(g) && st == "" {
		st, _ = readState(g)
	}
	return preflightChecks(g, st)
}

// runPreflight 在汉化流程内执行预检并把结果打到终端面板；硬失败返回错误。
func (s *Svc) runPreflight(g, state string) error {
	pf := preflightChecks(g, state)
	for _, l := range pf.Lines {
		s.say("%s", l)
	}
	if !pf.OK {
		for _, it := range pf.Items {
			if it.Hard && !it.OK {
				return fmt.Errorf("预检未通过（%s）：%s", it.Name, it.Detail)
			}
		}
		return errors.New("预检未通过")
	}
	return nil
}
