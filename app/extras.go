package main

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"sort"
	"strconv"
	"strings"
	"time"

	"github.com/egoist/mygo"
)

// PatchOpts 控制简中补丁的可选外观与文本增强开关，保存在 config.json 中。
type PatchOpts struct {
	FontBold       bool   `json:"fontBold"`       // 使用游戏自带 NotoSansSC-SemiBold.ttf
	QuestFont      string `json:"questFont"`      // std (32/29) | large (38/36) | xl (42/38)
	MarkMainQuests bool   `json:"markMainQuests"` // 主线任务标题前追加 ★★
	Glossary       bool   `json:"glossary"`       // 启用可选台译→国服常用术语微调
}

type appConfig struct {
	Path string    `json:"Path"`
	Opts PatchOpts `json:"Opts"`
	// v1.0.21 更新检测：上次汉化的语言/Build/索引指纹/时间
	LastLang        string `json:"LastLang,omitempty"`
	LastBuild       string `json:"LastBuild,omitempty"`
	LastIndexSig    string `json:"LastIndexSig,omitempty"`
	LastLocalizedAt string `json:"LastLocalizedAt,omitempty"`
	// v1.0.37 NeverSink 过滤器 Release tag 更新检测
	NSFilterTag     string `json:"NSFilterTag,omitempty"`     // 本地已下载版本 tag
	NSFilterDate    string `json:"NSFilterDate,omitempty"`    // 本地版本发布日期 YYYY-MM-DD
	NSFilterTier    string `json:"NSFilterTier,omitempty"`    // 本地下载档位
	NSRemoteTag     string `json:"NSRemoteTag,omitempty"`     // 远程最新 tag（缓存）
	NSRemoteDate    string `json:"NSRemoteDate,omitempty"`    // 远程最新发布日期
	NSRemoteChecked string `json:"NSRemoteChecked,omitempty"` // 上次查远程时间 RFC3339（限流缓存）
}

func defaultPatchOpts() PatchOpts {
	return PatchOpts{
		FontBold:       false,
		QuestFont:      "large",
		MarkMainQuests: true,
		Glossary:       false,
	}
}

func normalizePatchOpts(o PatchOpts) PatchOpts {
	switch o.QuestFont {
	case "std", "large", "xl":
	default:
		o.QuestFont = "large"
	}
	return o
}

func loadAppConfig() appConfig {
	cfg := appConfig{Opts: defaultPatchOpts()}
	b, err := os.ReadFile(cfgFile())
	if err != nil {
		return cfg
	}
	// 先探测 Opts 字段是否存在，兼容旧版仅包含 Path 的 config.json
	var raw map[string]json.RawMessage
	if json.Unmarshal(b, &raw) != nil {
		return cfg
	}
	if _, hasOpts := raw["Opts"]; !hasOpts {
		var old appConfig
		if json.Unmarshal(b, &old) == nil {
			old.Opts = cfg.Opts
			return old
		}
		return cfg
	}
	_ = json.Unmarshal(b, &cfg)
	cfg.Opts = normalizePatchOpts(cfg.Opts)
	return cfg
}

func saveAppConfig(cfg appConfig) error {
	cfg.Opts = normalizePatchOpts(cfg.Opts)
	if err := os.MkdirAll(filepath.Dir(cfgFile()), 0o755); err != nil {
		return err
	}
	b, err := json.MarshalIndent(cfg, "", "  ")
	if err != nil {
		return err
	}
	return os.WriteFile(cfgFile(), append(b, '\n'), 0o644)
}

func (s *Svc) GetOpts() PatchOpts {
	return loadAppConfig().Opts
}

func (s *Svc) SaveOpts(o PatchOpts) error {
	cfg := loadAppConfig()
	cfg.Opts = normalizePatchOpts(o)
	return saveAppConfig(cfg)
}

func patchOptsArgs(o PatchOpts, sc bool) []string {
	o = normalizePatchOpts(o)
	if !sc {
		return nil
	}
	args := []string{"--sc", "--quest-font", o.QuestFont}
	if o.FontBold {
		args = append(args, "--font-bold")
	}
	if !o.MarkMainQuests {
		args = append(args, "--no-mark-main-quests")
	}
	if o.Glossary {
		args = append(args, "--poe2-glossary")
	}
	return args
}

// ── 游戏 .ini 配置：画面预设 & 中英双语显示 ──

type GameIniInfo struct {
	Exists         bool   `json:"exists"`
	Path           string `json:"path"`
	HasBackup      bool   `json:"hasBackup"`
	Width          string `json:"width"`
	Height         string `json:"height"`
	Upscale        string `json:"upscale"`
	UpscaleQuality string `json:"upscaleQuality"`
	Screenspace    string `json:"screenspace"`
	TexFilter      string `json:"texFilter"`
	ChatFont       string `json:"chatFont"`
	EngItems       bool   `json:"engItems"`
	EngSkills      bool   `json:"engSkills"`
	PerfCompact    bool   `json:"perfCompact"`
	MapClear       bool   `json:"mapClear"`
	MapGeoAlpha    string `json:"mapGeoAlpha"`
	MapWalkAlpha   string `json:"mapWalkAlpha"`
	QolEnhanced    bool   `json:"qolEnhanced"`
	MiniLifeBar    bool   `json:"miniLifeBar"`
	LifeLevels     bool   `json:"lifeLevels"`
	AlwaysSockets  bool   `json:"alwaysSockets"`
	AuraIcons      bool   `json:"auraIcons"`
	MuteBg         bool   `json:"muteBg"`
	TripleBuf      bool   `json:"tripleBuf"`
	Running        bool   `json:"running"`
}

func gameIniPath(g string) string {
	if g == "" {
		return ""
	}
	p := filepath.Join(g, "Preferences/poe2_production_Config.ini")
	if fileExists(p) {
		return p
	}
	alt := filepath.Join(home(), "Library/Application Support/Path of Exile 2/Preferences/poe2_production_Config.ini")
	if gameMode(g) == "standalone" && fileExists(alt) {
		return alt
	}
	return p
}

func iniBackupPath(ini string) string {
	return ini + ".poe2zh.bak"
}

func parseIniMap(raw string) map[string]map[string]string {
	res := map[string]map[string]string{}
	sec := ""
	for _, line := range strings.Split(strings.ReplaceAll(raw, "\r\n", "\n"), "\n") {
		t := strings.TrimSpace(line)
		if strings.HasPrefix(t, "[") && strings.HasSuffix(t, "]") && len(t) > 2 {
			sec = t[1 : len(t)-1]
			if _, ok := res[sec]; !ok {
				res[sec] = map[string]string{}
			}
			continue
		}
		if sec != "" {
			if idx := strings.IndexByte(line, '='); idx > 0 {
				k := strings.TrimSpace(line[:idx])
				v := strings.TrimSpace(line[idx+1:])
				res[sec][k] = v
			}
		}
	}
	return res
}

func updateIniValues(raw string, updates map[string]map[string]string) string {
	nl := "\n"
	if strings.Contains(raw, "\r\n") {
		nl = "\r\n"
	}
	trailing := strings.HasSuffix(raw, "\n")
	lines := strings.Split(strings.ReplaceAll(raw, "\r\n", "\n"), "\n")
	if trailing && len(lines) > 0 && lines[len(lines)-1] == "" {
		lines = lines[:len(lines)-1]
	}

	// 记录已写入的键，若原文件缺少某键则追加到对应 section 末尾
	written := map[string]map[string]bool{}
	for sec, kv := range updates {
		written[sec] = map[string]bool{}
		for k := range kv {
			written[sec][k] = false
		}
	}

	flushMissing := func(out *[]string, sec string) {
		kv, ok := updates[sec]
		if !ok {
			return
		}
		keys := make([]string, 0, len(kv))
		for k := range kv {
			if !written[sec][k] {
				keys = append(keys, k)
			}
		}
		sort.Strings(keys)
		for _, k := range keys {
			*out = append(*out, k+"="+kv[k])
			written[sec][k] = true
		}
	}

	var out []string
	curSec := ""
	for _, line := range lines {
		t := strings.TrimSpace(line)
		if strings.HasPrefix(t, "[") && strings.HasSuffix(t, "]") && len(t) > 2 {
			if curSec != "" {
				flushMissing(&out, curSec)
			}
			curSec = t[1 : len(t)-1]
			out = append(out, line)
			continue
		}
		if curSec != "" {
			if kv, ok := updates[curSec]; ok {
				if idx := strings.IndexByte(line, '='); idx > 0 {
					k := strings.TrimSpace(line[:idx])
					if nv, hit := kv[k]; hit {
						out = append(out, k+"="+nv)
						written[curSec][k] = true
						continue
					}
				}
			}
		}
		out = append(out, line)
	}
	if curSec != "" {
		flushMissing(&out, curSec)
	}
	// 原文件完全缺少的 section 追加到文末
	secs := make([]string, 0, len(updates))
	for sec := range updates {
		secs = append(secs, sec)
	}
	sort.Strings(secs)
	for _, sec := range secs {
		need := false
		for _, done := range written[sec] {
			if !done {
				need = true
				break
			}
		}
		if need {
			out = append(out, "["+sec+"]")
			flushMissing(&out, sec)
		}
	}
	res := strings.Join(out, nl)
	if trailing {
		res += nl
	}
	return res
}

func (s *Svc) GetGameIni() GameIniInfo {
	s.mu.Lock()
	g := s.path
	s.mu.Unlock()
	p := gameIniPath(g)
	in := GameIniInfo{Path: p, Running: gameRunning()}
	if p == "" || !fileExists(p) {
		return in
	}
	in.Exists = true
	in.HasBackup = fileExists(iniBackupPath(p))
	b, err := os.ReadFile(p)
	if err != nil {
		return in
	}
	m := parseIniMap(string(b))
	in.Width = m["DISPLAY"]["resolution_width"]
	in.Height = m["DISPLAY"]["resolution_height"]
	in.Upscale = m["DISPLAY"]["upscale"]
	in.UpscaleQuality = m["DISPLAY"]["upscale_quality"]
	in.Screenspace = m["DISPLAY"]["screenspace_effects"]
	in.TexFilter = m["DISPLAY"]["texture_filtering"]
	in.ChatFont = m["UI"]["chat_box_font_size"]
	in.EngItems = strings.EqualFold(m["UI"]["show_english_item_names"], "true")
	in.EngSkills = strings.EqualFold(m["UI"]["show_english_skill_names"], "true")
	in.PerfCompact = strings.EqualFold(m["UI"]["performance_metrics_graph_mode"], "single")
	in.MapGeoAlpha = m["UI"]["minimap_geometry_alpha"]
	in.MapWalkAlpha = m["UI"]["minimap_walkability_alpha"]
	in.MapClear = mapClearFromIni(m)
	in.MiniLifeBar = strings.EqualFold(m["UI"]["show_player_mini_life_bar"], "true")
	in.LifeLevels = strings.EqualFold(m["UI"]["show_life_levels"], "true")
	in.AlwaysSockets = strings.EqualFold(m["UI"]["always_show_sockets"], "true")
	in.AuraIcons = strings.EqualFold(m["UI"]["show_aura_icons"], "true")
	in.MuteBg = strings.EqualFold(m["SOUND"]["mute_in_background"], "true")
	// 游戏默认开启三重缓冲；未显式设为 false 时视为开启
	in.TripleBuf = !strings.EqualFold(m["DISPLAY"]["triple_buffering"], "false")
	in.QolEnhanced = in.MiniLifeBar && in.LifeLevels && in.AlwaysSockets && in.AuraIcons && in.MuteBg
	return in
}

func (s *Svc) editGameIni(fn func(raw string) (string, string, error)) (string, error) {
	s.mu.Lock()
	g := s.path
	s.mu.Unlock()
	if !validGame(g) {
		return "", errors.New("还没有找到游戏目录")
	}
	if gameRunning() {
		return "", errors.New("请先完全退出游戏（Cmd+Q）再修改配置，否则游戏退出时会覆盖")
	}
	p := gameIniPath(g)
	if !fileExists(p) {
		return "", errors.New("找不到 poe2_production_Config.ini（请先启动过一次游戏）")
	}
	bak := iniBackupPath(p)
	if !fileExists(bak) {
		if err := copyFileAtomic(p, bak); err != nil {
			return "", fmt.Errorf("备份原配置失败：%v", err)
		}
	}
	b, err := os.ReadFile(p)
	if err != nil {
		return "", err
	}
	next, msg, err := fn(string(b))
	if err != nil {
		return "", err
	}
	tmp := p + ".poe2zh.tmp"
	if err := os.WriteFile(tmp, []byte(next), 0o644); err != nil {
		return "", err
	}
	if err := os.Rename(tmp, p); err != nil {
		os.Remove(tmp)
		return "", err
	}
	return msg, nil
}

func (s *Svc) ApplyIniPreset(preset string) (string, error) {
	if preset == "restore" {
		s.mu.Lock()
		g := s.path
		s.mu.Unlock()
		if !validGame(g) {
			return "", errors.New("还没有找到游戏目录")
		}
		if gameRunning() {
			return "", errors.New("请先完全退出游戏（Cmd+Q）再恢复配置")
		}
		p := gameIniPath(g)
		bak := iniBackupPath(p)
		if !fileExists(bak) {
			return "", errors.New("尚未创建 .poe2zh.bak 备份")
		}
		if err := copyFileAtomic(bak, p); err != nil {
			return "", err
		}
		return "✅ 已恢复 poe2_production_Config.ini 到初次修改前的备份。", nil
	}
	updates, label, err := iniPresetUpdates(preset)
	if err != nil {
		return "", err
	}
	return s.editGameIni(func(raw string) (string, string, error) {
		return updateIniValues(raw, updates), "✅ 已应用画面预设：" + label, nil
	})
}

// iniPresetUpdates 返回预设要写入 ini 的键值与说明文案。
func iniPresetUpdates(preset string) (map[string]map[string]string, string, error) {
	var updates map[string]map[string]string
	var label string
	switch preset {
	case "m4perf":
		label = "M4 保帧优化（1080p + MetalFX Quality + 关全局光照/低阴影 + 动态分辨率保 60 + 低声音通道/关混响 + 关震屏 + 过滤物品隐藏/大号粉色光标/低血闪烁/时钟）"
		updates = map[string]map[string]string{
			"DISPLAY": {
				"resolution_width":                   "1920",
				"resolution_height":                  "1080",
				"upscale":                            "MetalFX",
				"upscale_quality":                    "Quality",
				"screenspace_effects":                "0",
				"screenspace_effects_resolution":     "0",
				"texture_filtering":                  "8",
				"texture_quality":                    "TextureQualityMedium",
				"shadow_type":                        "Low",
				"global_illumination_detail":         "0",
				"light_quality":                      "0",
				"water_detail":                       "0",
				"use_dynamic_particle_culling2":      "true",
				"use_dynamic_resolution":             "true",
				"dynamic_resolution_fps":             "60",
				"framerate_limit":                    "60",
				"framerate_limit_enabled":            "true",
				"background_framerate_limit":         "30",
				"background_framerate_limit_enabled": "true",
				"screen_shake_v2":                    "false",
				"camera_zrotation":                   "false",
				"bloom_strength":                     "0.25",
				"triple_buffering":                   "true",
			},
			"SOUND": {
				"channel_count":      "low",
				"reverb_enabled2":    "false",
				"mute_in_background": "true",
			},
			"UI": {
				"reduce_user_interface_animations": "true",
				"hide_all_filtered_ground_items":   "true",
				"mouse_cursor_size":                "1.5",
				"default_mouse_cursor":             "ContrastPinkArmour",
				"pulse_player_life_when_low":       "true",
				"show_clock":                       "true",
			},
			"GENERAL": {
				"engine_multithreading_mode": "enabled",
			},
		}
	case "fps60":
		label = "保 60 帧（1920×1080 + MetalFX Quality + 关闭屏幕空间特效）"
		updates = map[string]map[string]string{
			"DISPLAY": {
				"resolution_width":    "1920",
				"resolution_height":   "1080",
				"upscale":             "MetalFX",
				"upscale_quality":     "Quality",
				"screenspace_effects": "0",
				"texture_filtering":   "4",
			},
		}
	case "sharp2k":
		label = "清晰 2K（2560×1440 + MetalFX Balanced + 关闭屏幕空间特效）"
		updates = map[string]map[string]string{
			"DISPLAY": {
				"resolution_width":    "2560",
				"resolution_height":   "1440",
				"upscale":             "MetalFX",
				"upscale_quality":     "Balanced",
				"screenspace_effects": "0",
				"texture_filtering":   "4",
			},
		}
	default:
		return nil, "", errors.New("未知预设：" + preset)
	}
	return updates, label, nil
}

func (s *Svc) SetBilingual(items, skills bool) (string, error) {
	bstr := func(v bool) string {
		if v {
			return "true"
		}
		return "false"
	}
	return s.editGameIni(func(raw string) (string, string, error) {
		next := updateIniValues(raw, map[string]map[string]string{
			"UI": {
				"show_english_item_names":  bstr(items),
				"show_english_skill_names": bstr(skills),
			},
		})
		return next, fmt.Sprintf("✅ 已更新双语显示：物品英文=%v，技能英文=%v（重启游戏生效）", items, skills), nil
	})
}

func (s *Svc) SetPerfOverlay(compact bool) (string, error) {
	mode, bars, label := "all", "true", "完整图表（all）"
	if compact {
		mode, bars, label = "single", "false", "精简模式（single）"
	}
	return s.editGameIni(func(raw string) (string, string, error) {
		next := updateIniValues(raw, map[string]map[string]string{
			"UI": {
				"performance_metrics_graph_mode": mode,
				"performance_metrics_bars":       bars,
			},
		})
		return next, "✅ 已切换 F1 性能面板样式：" + label + "（重启游戏生效，按 F1 唤出）", nil
	})
}

// mapClearFromIni 只看地图透明度（minimap_walkability_alpha）。
// >= 0.9 视为开启，兼容旧版误写反时的 1 / 1 与正确的 0.15 / 1（0.16 / 1）。
func mapClearFromIni(m map[string]map[string]string) bool {
	walk, err := strconv.ParseFloat(m["UI"]["minimap_walkability_alpha"], 64)
	return err == nil && walk >= 0.9
}

func parseAlphaValue(raw string) (string, error) {
	s := strings.TrimSpace(raw)
	if s == "" {
		return "", errors.New("地图透明度/地形透明度不能为空（请输入 0 到 1 之间的数字）")
	}
	v, err := strconv.ParseFloat(s, 64)
	if err != nil || v < 0 || v > 1 || v != v {
		return "", fmt.Errorf("无效数值 %q：请输入 0 到 1 之间的数字", raw)
	}
	return strconv.FormatFloat(v, 'f', -1, 64), nil
}

func (s *Svc) SetMapAlpha(geoRaw, walkRaw string) (string, error) {
	geo, err := parseAlphaValue(geoRaw)
	if err != nil {
		return "", fmt.Errorf("地形透明度设置无效：%w", err)
	}
	walk, err := parseAlphaValue(walkRaw)
	if err != nil {
		return "", fmt.Errorf("地图透明度设置无效：%w", err)
	}
	return s.editGameIni(func(raw string) (string, string, error) {
		next := updateIniValues(raw, map[string]map[string]string{
			"UI": {
				"minimap_geometry_alpha":    geo,
				"minimap_walkability_alpha": walk,
			},
		})
		return next, fmt.Sprintf("✅ 已更新 Tab 地图参数：地形透明度 %s / 地图透明度 %s（重启游戏生效）", geo, walk), nil
	})
}

func (s *Svc) SetMapClear(clear bool) (string, error) {
	geo, walk, label := "0.55", "0.55", "默认（地形 0.55 / 地图 0.55）"
	if clear {
		geo, walk, label = "0.15", "1", "高对比边界（地形 0.15 / 地图 1）"
	}
	return s.editGameIni(func(raw string) (string, string, error) {
		next := updateIniValues(raw, map[string]map[string]string{
			"UI": {
				"minimap_geometry_alpha":    geo,
				"minimap_walkability_alpha": walk,
			},
		})
		return next, "✅ 已更新 Tab 地图透明度：" + label + "（重启游戏生效）", nil
	})
}

// ── 开全图（小地图可见性着色器同长度补丁）──

type FullMapInfo struct {
	Applied    bool     `json:"applied"`
	Stock      bool     `json:"stock"`
	HasBackup  bool     `json:"hasBackup"`
	Bundle     string   `json:"bundle"`
	MetalFiles []string `json:"metalFiles"`
	BackupDir  string   `json:"backupDir"`
	Running    bool     `json:"running"`
	ToolsOK    bool     `json:"toolsOK"`
	Error      string   `json:"error,omitempty"`
}

func (s *Svc) runFullMapTool(cmd string) (map[string]any, error) {
	s.mu.Lock()
	g := s.path
	s.mu.Unlock()
	if !validGame(g) {
		return nil, errors.New("还没有找到游戏目录")
	}
	root := toolsRoot()
	if root == "" {
		return nil, errors.New("找不到汉化工具目录（tools/patch_fullmap.py 与 lib/libooz.dylib）")
	}
	script := filepath.Join(root, "tools/patch_fullmap.py")
	if !fileExists(script) {
		return nil, errors.New("缺少 tools/patch_fullmap.py，请更新助手")
	}
	if !fileExists(filepath.Join(root, "lib/libooz.dylib")) {
		return nil, errors.New("缺少 lib/libooz.dylib")
	}
	if msg := envProblem(false); msg != "" {
		return nil, errors.New(msg)
	}
	c := exec.Command(python(), "-I", script, cmd, g)
	c.Dir = root
	var se bytes.Buffer
	c.Stderr = &se
	out, err := c.Output()
	if err != nil {
		msg := strings.TrimSpace(se.String())
		if msg == "" {
			msg = strings.TrimSpace(string(out))
		}
		if msg == "" {
			msg = err.Error()
		}
		// tool prints JSON even on failure
		var fail map[string]any
		if json.Unmarshal(out, &fail) == nil {
			if e, ok := fail["error"].(string); ok && e != "" {
				return fail, errors.New(e)
			}
		}
		return nil, errors.New(msg)
	}
	var res map[string]any
	if err := json.Unmarshal(out, &res); err != nil {
		return nil, fmt.Errorf("解析开全图工具输出失败: %w", err)
	}
	if ok, _ := res["ok"].(bool); !ok {
		if e, ok := res["error"].(string); ok && e != "" {
			return res, errors.New(e)
		}
		return res, errors.New("开全图工具失败")
	}
	return res, nil
}

func (s *Svc) GetFullMap() FullMapInfo {
	info := FullMapInfo{Running: gameRunning(), ToolsOK: toolsRoot() != ""}
	res, err := s.runFullMapTool("status")
	if err != nil {
		info.Error = err.Error()
		return info
	}
	info.Applied, _ = res["applied"].(bool)
	info.Stock, _ = res["stock"].(bool)
	info.HasBackup, _ = res["hasBackup"].(bool)
	info.Bundle, _ = res["bundle"].(string)
	info.BackupDir, _ = res["backupDir"].(string)
	if arr, ok := res["metalFiles"].([]any); ok {
		for _, v := range arr {
			if s, ok := v.(string); ok {
				info.MetalFiles = append(info.MetalFiles, s)
			}
		}
	}
	return info
}

func (s *Svc) SetFullMap(on bool) (string, error) {
	if gameRunning() {
		return "", errors.New("请先完全退出《流亡黯道2》再开关全图")
	}
	cmd := "restore"
	if on {
		cmd = "apply"
	}
	res, err := s.runFullMapTool(cmd)
	if err != nil {
		return "", err
	}
	if on {
		sec, _ := res["seconds"].(float64)
		bundle, _ := res["bundle"].(string)
		return fmt.Sprintf("✅ 已开启全图（补丁分包 %s，耗时 %.1fs）。请重启游戏使着色器生效。改的是本地小地图着色器，可能不符合 GGG 服务条款，有账号风险；游戏更新后需重新开启。", bundle, sec), nil
	}
	return "✅ 已关闭全图并还原备份的着色器分包（重启游戏生效）", nil
}

// ── 个人定位亮金色（只改 MyPlayer 图标的 BC7 端点颜色）──

type MarkerGoldInfo struct {
	Applied   bool   `json:"applied"`
	State     string `json:"state"`
	HasBackup bool   `json:"hasBackup"`
	Bundle    string `json:"bundle"`
	BackupDir string `json:"backupDir"`
	Running   bool   `json:"running"`
	ToolsOK   bool   `json:"toolsOK"`
	Error     string `json:"error,omitempty"`
}

func (s *Svc) runMarkerGoldTool(cmd string) (map[string]any, error) {
	s.mu.Lock()
	g := s.path
	s.mu.Unlock()
	if !validGame(g) {
		return nil, errors.New("还没有找到游戏目录")
	}
	root := toolsRoot()
	if root == "" {
		return nil, errors.New("找不到汉化工具目录（tools/patch_marker_gold.py 与 lib/libooz.dylib）")
	}
	script := filepath.Join(root, "tools/patch_marker_gold.py")
	if !fileExists(script) {
		return nil, errors.New("缺少 tools/patch_marker_gold.py，请更新助手")
	}
	if !fileExists(filepath.Join(root, "lib/libooz.dylib")) {
		return nil, errors.New("缺少 lib/libooz.dylib")
	}
	if msg := envProblem(false); msg != "" {
		return nil, errors.New(msg)
	}
	c := exec.Command(python(), "-I", script, cmd, g)
	c.Dir = root
	var se bytes.Buffer
	c.Stderr = &se
	out, err := c.Output()
	if err != nil {
		msg := strings.TrimSpace(se.String())
		if msg == "" {
			msg = strings.TrimSpace(string(out))
		}
		if msg == "" {
			msg = err.Error()
		}
		var fail map[string]any
		if json.Unmarshal(out, &fail) == nil {
			if e, ok := fail["error"].(string); ok && e != "" {
				return fail, errors.New(e)
			}
		}
		return nil, errors.New(msg)
	}
	var res map[string]any
	if err := json.Unmarshal(out, &res); err != nil {
		return nil, fmt.Errorf("解析个人定位工具输出失败: %w", err)
	}
	if ok, _ := res["ok"].(bool); !ok {
		if e, ok := res["error"].(string); ok && e != "" {
			return res, errors.New(e)
		}
		return res, errors.New("个人定位工具失败")
	}
	return res, nil
}

func (s *Svc) GetMarkerGold() MarkerGoldInfo {
	info := MarkerGoldInfo{Running: gameRunning(), ToolsOK: toolsRoot() != ""}
	res, err := s.runMarkerGoldTool("status")
	if err != nil {
		info.Error = err.Error()
		return info
	}
	info.Applied, _ = res["applied"].(bool)
	info.State, _ = res["state"].(string)
	info.HasBackup, _ = res["hasBackup"].(bool)
	info.Bundle, _ = res["bundle"].(string)
	info.BackupDir, _ = res["backupDir"].(string)
	return info
}

func (s *Svc) SetMarkerGold(on bool) (string, error) {
	if gameRunning() {
		return "", errors.New("请先完全退出《流亡黯道2》再开关个人定位亮金色")
	}
	cmd := "restore"
	if on {
		cmd = "apply"
	}
	res, err := s.runMarkerGoldTool(cmd)
	if err != nil {
		return "", err
	}
	if on {
		sec, _ := res["seconds"].(float64)
		return fmt.Sprintf("✅ 已把个人定位标记改成亮金色（只改 MyPlayer，耗时 %.1fs）。原分包备份在 .poe2-marker-gold，关闭开关即可还原。重启游戏生效。", sec), nil
	}
	return "✅ 已还原个人定位标记为原来的橙色（重启游戏生效）", nil
}

// ── 个人定位放大（只改 MyPlayer 的 MinimapIconRadius / LargemapIconRadius：1 → 2）──

type MarkerSizeInfo struct {
	Applied   bool   `json:"applied"`
	State     string `json:"state"`
	HasBackup bool   `json:"hasBackup"`
	Bundle    string `json:"bundle"`
	BackupDir string `json:"backupDir"`
	Running   bool   `json:"running"`
	ToolsOK   bool   `json:"toolsOK"`
	Error     string `json:"error,omitempty"`
}

func (s *Svc) runMarkerSizeTool(cmd string) (map[string]any, error) {
	s.mu.Lock()
	g := s.path
	s.mu.Unlock()
	if !validGame(g) {
		return nil, errors.New("还没有找到游戏目录")
	}
	root := toolsRoot()
	if root == "" {
		return nil, errors.New("找不到汉化工具目录（tools/patch_marker_size.py 与 lib/libooz.dylib）")
	}
	script := filepath.Join(root, "tools/patch_marker_size.py")
	if !fileExists(script) {
		return nil, errors.New("缺少 tools/patch_marker_size.py，请更新助手")
	}
	if !fileExists(filepath.Join(root, "lib/libooz.dylib")) {
		return nil, errors.New("缺少 lib/libooz.dylib")
	}
	if msg := envProblem(false); msg != "" {
		return nil, errors.New(msg)
	}
	c := exec.Command(python(), "-I", script, cmd, g)
	c.Dir = root
	var se bytes.Buffer
	c.Stderr = &se
	out, err := c.Output()
	if err != nil {
		msg := strings.TrimSpace(se.String())
		if msg == "" {
			msg = strings.TrimSpace(string(out))
		}
		if msg == "" {
			msg = err.Error()
		}
		var fail map[string]any
		if json.Unmarshal(out, &fail) == nil {
			if e, ok := fail["error"].(string); ok && e != "" {
				return fail, errors.New(e)
			}
		}
		return nil, errors.New(msg)
	}
	var res map[string]any
	if err := json.Unmarshal(out, &res); err != nil {
		return nil, fmt.Errorf("解析个人定位大小工具输出失败: %w", err)
	}
	if ok, _ := res["ok"].(bool); !ok {
		if e, ok := res["error"].(string); ok && e != "" {
			return res, errors.New(e)
		}
		return res, errors.New("个人定位大小工具失败")
	}
	return res, nil
}

func (s *Svc) GetMarkerSize() MarkerSizeInfo {
	info := MarkerSizeInfo{Running: gameRunning(), ToolsOK: toolsRoot() != ""}
	res, err := s.runMarkerSizeTool("status")
	if err != nil {
		info.Error = err.Error()
		return info
	}
	info.Applied, _ = res["applied"].(bool)
	info.State, _ = res["state"].(string)
	info.HasBackup, _ = res["hasBackup"].(bool)
	info.Bundle, _ = res["bundle"].(string)
	info.BackupDir, _ = res["backupDir"].(string)
	return info
}

func (s *Svc) SetMarkerSize(on bool) (string, error) {
	if gameRunning() {
		return "", errors.New("请先完全退出《流亡黯道2》再开关个人定位放大")
	}
	cmd := "restore"
	if on {
		cmd = "apply"
	}
	res, err := s.runMarkerSizeTool(cmd)
	if err != nil {
		return "", err
	}
	if on {
		sec, _ := res["seconds"].(float64)
		return fmt.Sprintf("✅ 已把个人定位的半径从 1 改成 2（只改 MyPlayer，耗时 %.1fs）。原分包备份在 .poe2-marker-size，关闭开关即可还原。金色贴图不会被改动。重启游戏生效。半径是否等于显示倍率尚未在游戏里确认。", sec), nil
	}
	return "✅ 已还原个人定位半径为原来的 1（重启游戏生效）", nil
}

var iniToggleAllowlist = map[string]struct {
	sec   string
	key   string
	label string
}{
	"miniLifeBar":   {"UI", "show_player_mini_life_bar", "头顶血蓝条"},
	"lifeLevels":    {"UI", "show_life_levels", "血球数值"},
	"alwaysSockets": {"UI", "always_show_sockets", "常驻插槽"},
	"auraIcons":     {"UI", "show_aura_icons", "光环图标"},
	"muteBg":        {"SOUND", "mute_in_background", "切后台静音"},
	"tripleBuf":     {"DISPLAY", "triple_buffering", "三重缓冲"},
}

func (s *Svc) SetIniToggle(id string, on bool) (string, error) {
	spec, ok := iniToggleAllowlist[id]
	if !ok {
		return "", errors.New("不支持的配置开关：" + id)
	}
	v, state := "false", "关闭"
	if on {
		v, state = "true", "开启"
	}
	return s.editGameIni(func(raw string) (string, string, error) {
		next := updateIniValues(raw, map[string]map[string]string{
			spec.sec: {spec.key: v},
		})
		return next, fmt.Sprintf("✅ 已%s：%s（重启游戏生效）", state, spec.label), nil
	})
}

func (s *Svc) SetQolEnhanced(on bool) (string, error) {
	v, label := "false", "已关闭（5 项已还原，三重缓冲保持默认开启）"
	if on {
		v, label = "true", "已应用推荐配置（头顶血蓝条 / 血球数值 / 常驻插槽 / 光环图标 / 切后台静音 / 三重缓冲=开）"
	}
	return s.editGameIni(func(raw string) (string, string, error) {
		updates := map[string]map[string]string{
			"UI": {
				"show_player_mini_life_bar": v,
				"show_life_levels":          v,
				"always_show_sockets":       v,
				"show_aura_icons":           v,
			},
			"SOUND": {
				"mute_in_background": v,
			},
		}
		if on {
			updates["DISPLAY"] = map[string]string{"triple_buffering": "true"}
		}
		next := updateIniValues(raw, updates)
		return next, "✅ 战斗与刷图体验增强：" + label + "（重启游戏生效）", nil
	})
}

var quickLinks = map[string]string{
	"trade":       "https://www.pathofexile.com/trade2",
	"poe2db":      "https://poe2db.tw/cn/",
	"filterblade": "https://www.filterblade.xyz/?game=Poe2",
	"maxroll":     "https://maxroll.gg/poe2",
}

func (s *Svc) OpenQuickLink(id string) error {
	u, ok := quickLinks[id]
	if !ok {
		return errors.New("未知快捷链接：" + id)
	}
	return exec.Command("/usr/bin/open", u).Start()
}

func (s *Svc) OpenPrefsDir() error {
	s.mu.Lock()
	g := s.path
	s.mu.Unlock()
	if !validGame(g) {
		return errors.New("还没有找到游戏目录")
	}
	dir := filepath.Dir(gameIniPath(g))
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return err
	}
	return exec.Command("/usr/bin/open", dir).Start()
}

// ── 官方物品过滤器（.filter）管理 ──

type FilterItem struct {
	Name    string `json:"name"`
	Size    int64  `json:"size"`
	ModTime string `json:"modTime"`
}

var neverSinkTiers = map[string]bool{
	"0-SOFT":             true,
	"1-REGULAR":          true,
	"2-SEMI-STRICT":      true,
	"3-STRICT":           true,
	"4-VERY-STRICT":      true,
	"5-UBER-STRICT":      true,
	"6-UBER-PLUS-STRICT": true,
}

func filtersDir(g string) string {
	return filepath.Join(g, "Preferences/ItemFilters")
}

type filterTranslateStats struct {
	Lang         string   `json:"lang"`
	ChangedLines int      `json:"changed_lines"`
	Unresolved   []string `json:"unresolved"`
}

func localizeFilterFilename(name, lang string) string {
	ext := filepath.Ext(name)
	stem := strings.TrimSuffix(name, ext)
	stem = strings.TrimSuffix(stem, " [简中]")
	stem = strings.TrimSuffix(stem, " [繁中]")
	switch lang {
	case "sc":
		return stem + " [简中]" + ext
	case "tw":
		return stem + " [繁中]" + ext
	default:
		return name
	}
}

func translateFilterFile(g, src, dst string) (filterTranslateStats, error) {
	var st filterTranslateStats
	root := toolsRoot()
	if root == "" {
		return st, errors.New("找不到内置 tools/translate_filter.py")
	}
	script := filepath.Join(root, "tools/translate_filter.py")
	if !fileExists(script) {
		return st, errors.New("缺少脚本 tools/translate_filter.py")
	}
	ctx, cancel := context.WithTimeout(context.Background(), 60*time.Second)
	defer cancel()
	cmd := exec.CommandContext(ctx, python(), "-I", script, g, src, dst)
	var stdout, stderr bytes.Buffer
	cmd.Stdout = &stdout
	cmd.Stderr = &stderr
	if err := cmd.Run(); err != nil {
		msg := strings.TrimSpace(stderr.String())
		if msg == "" {
			msg = err.Error()
		}
		return st, fmt.Errorf("过滤器语言适配失败：%s", msg)
	}
	lines := strings.Split(strings.TrimSpace(stdout.String()), "\n")
	if len(lines) == 0 || lines[len(lines)-1] == "" {
		return st, errors.New("过滤器语言适配未返回结果")
	}
	if err := json.Unmarshal([]byte(lines[len(lines)-1]), &st); err != nil {
		return st, fmt.Errorf("解析适配结果失败：%v", err)
	}
	return st, nil
}

func formatFilterTranslateMsg(prefix, name string, st filterTranslateStats) string {
	msg := prefix + name
	if st.Lang == "sc" || st.Lang == "tw" {
		langName := "简中"
		if st.Lang == "tw" {
			langName = "繁中"
		}
		msg += fmt.Sprintf("（已自动适配%s，转换 %d 行", langName, st.ChangedLines)
		if len(st.Unresolved) > 0 {
			msg += fmt.Sprintf("，%d 项未匹配", len(st.Unresolved))
		}
		msg += "）"
	}
	return msg + "。进游戏 Esc → 选项 → 界面 → 物品过滤器 选择。"
}

func (s *Svc) ListFilters() ([]FilterItem, error) {
	s.mu.Lock()
	g := s.path
	s.mu.Unlock()
	if !validGame(g) {
		return nil, nil
	}
	dir := filtersDir(g)
	ents, err := os.ReadDir(dir)
	if err != nil {
		if os.IsNotExist(err) {
			return []FilterItem{}, nil
		}
		return nil, err
	}
	var out []FilterItem
	for _, e := range ents {
		if e.IsDir() || strings.HasPrefix(e.Name(), "._") || !strings.HasSuffix(strings.ToLower(e.Name()), ".filter") {
			continue
		}
		st, err := e.Info()
		if err != nil {
			continue
		}
		out = append(out, FilterItem{
			Name:    e.Name(),
			Size:    st.Size(),
			ModTime: formatLocalTime(st.ModTime()),
		})
	}
	sort.Slice(out, func(i, j int) bool { return out[i].Name < out[j].Name })
	return out, nil
}

func (s *Svc) OpenFiltersDir() error {
	s.mu.Lock()
	g := s.path
	s.mu.Unlock()
	if !validGame(g) {
		return errors.New("还没有找到游戏目录")
	}
	dir := filtersDir(g)
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return err
	}
	return exec.Command("/usr/bin/open", dir).Start()
}

func (s *Svc) ImportFilter(ctx context.Context) (string, error) {
	s.mu.Lock()
	g := s.path
	s.mu.Unlock()
	if !validGame(g) {
		return "", errors.New("还没有找到游戏目录")
	}
	paths, err := mygo.Dialog.Open(mygo.OpenDialogOptions{
		Parent:  mygo.CallerWindow(ctx),
		Title:   "导入 PoE 2 物品过滤器",
		Message: "请选择 .filter 文件（将复制到 Preferences/ItemFilters/）",
	})
	if err != nil {
		return "", err
	}
	if len(paths) == 0 {
		return "", nil
	}
	src := paths[0]
	name := filepath.Base(src)
	if !strings.HasSuffix(strings.ToLower(name), ".filter") {
		return "", errors.New("请选择后缀为 .filter 的文件")
	}
	st, err := os.Stat(src)
	if err != nil || st.Size() == 0 || st.Size() > 5<<20 {
		return "", errors.New("过滤器文件为空或超过 5 MB")
	}
	dir := filtersDir(g)
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return "", err
	}
	tmpOut := filepath.Join(dir, name+".poe2zh.tmp")
	defer os.Remove(tmpOut)
	tr, err := translateFilterFile(g, src, tmpOut)
	if err != nil {
		return "", err
	}
	finalName := localizeFilterFilename(name, tr.Lang)
	dst := filepath.Join(dir, finalName)
	if err := os.Rename(tmpOut, dst); err != nil {
		return "", err
	}
	return formatFilterTranslateMsg("✅ 已导入过滤器：", finalName, tr), nil
}

func (s *Svc) TranslateFilter(name string) (string, error) {
	s.mu.Lock()
	g := s.path
	s.mu.Unlock()
	if !validGame(g) {
		return "", errors.New("还没有找到游戏目录")
	}
	if name == "" || filepath.Base(name) != name || !strings.HasSuffix(strings.ToLower(name), ".filter") {
		return "", errors.New("无效的过滤器文件名")
	}
	dir := filtersDir(g)
	src := filepath.Join(dir, name)
	if !fileExists(src) {
		return "", errors.New("找不到过滤器文件：" + name)
	}
	tmpOut := filepath.Join(dir, name+".poe2zh.tmp")
	defer os.Remove(tmpOut)
	tr, err := translateFilterFile(g, src, tmpOut)
	if err != nil {
		return "", err
	}
	if tr.Lang == "en" {
		return "当前游戏为英文原版，无需转中文。", nil
	}
	finalName := localizeFilterFilename(name, tr.Lang)
	dst := filepath.Join(dir, finalName)
	if err := os.Rename(tmpOut, dst); err != nil {
		return "", err
	}
	return formatFilterTranslateMsg("✅ 已生成适配过滤器：", finalName, tr), nil
}

// ── NeverSink Release tag 更新检测（v1.0.37）──
// 远程查 GitHub API releases/latest，未认证限流 60 次/小时/IP，
// 故结果缓存 6 小时存 config；失败静默回退缓存，绝不挡路。

const nsLatestReleaseURL = "https://api.github.com/repos/NeverSinkDev/NeverSink-Filter-for-PoE2/releases/latest"
const nsRemoteCacheTTL = 6 * time.Hour

type NeverSinkVersionInfo struct {
	LocalTag   string `json:"localTag"`
	LocalDate  string `json:"localDate"`
	LocalTier  string `json:"localTier"`
	RemoteTag  string `json:"remoteTag"`
	RemoteDate string `json:"remoteDate"`
	HasUpdate  bool   `json:"hasUpdate"`
}

func parseNSRelease(body []byte) (tag, date string, err error) {
	var rel struct {
		TagName     string `json:"tag_name"`
		PublishedAt string `json:"published_at"`
	}
	if err := json.Unmarshal(body, &rel); err != nil {
		return "", "", err
	}
	tag = strings.TrimSpace(rel.TagName)
	if tag == "" {
		return "", "", errors.New("release 无 tag_name")
	}
	if t, e := time.Parse(time.RFC3339, rel.PublishedAt); e == nil {
		date = t.Format("2006-01-02")
	}
	return tag, date, nil
}

func fetchNSLatestRelease() (tag, date string, err error) {
	req, err := http.NewRequest("GET", nsLatestReleaseURL, nil)
	if err != nil {
		return "", "", err
	}
	req.Header.Set("User-Agent", "poe2zh-helper/"+version)
	req.Header.Set("Accept", "application/vnd.github+json")
	resp, err := (&http.Client{Timeout: 8 * time.Second}).Do(req)
	if err != nil {
		return "", "", err
	}
	defer resp.Body.Close()
	if resp.StatusCode != 200 {
		return "", "", fmt.Errorf("HTTP %d", resp.StatusCode)
	}
	body, err := io.ReadAll(io.LimitReader(resp.Body, 1<<20))
	if err != nil {
		return "", "", err
	}
	return parseNSRelease(body)
}

// refreshNSRemote 按缓存策略更新远程 tag；force 时绕过缓存（下载成功后用）。
// 失败静默：保留旧缓存。返回更新后的 cfg（已落盘则为落盘版）。
func refreshNSRemote(cfg appConfig, force bool) appConfig {
	if !force && cfg.NSRemoteTag != "" {
		if t, err := time.Parse(time.RFC3339, cfg.NSRemoteChecked); err == nil && time.Since(t) < nsRemoteCacheTTL {
			return cfg
		}
	}
	tag, date, err := fetchNSLatestRelease()
	if err != nil {
		return cfg
	}
	cfg.NSRemoteTag, cfg.NSRemoteDate = tag, date
	cfg.NSRemoteChecked = time.Now().Format(time.RFC3339)
	_ = saveAppConfig(cfg)
	return cfg
}

func nsVersionInfo(cfg appConfig) NeverSinkVersionInfo {
	return NeverSinkVersionInfo{
		LocalTag:   cfg.NSFilterTag,
		LocalDate:  cfg.NSFilterDate,
		LocalTier:  cfg.NSFilterTier,
		RemoteTag:  cfg.NSRemoteTag,
		RemoteDate: cfg.NSRemoteDate,
		HasUpdate:  cfg.NSFilterTag != "" && cfg.NSRemoteTag != "" && cfg.NSFilterTag != cfg.NSRemoteTag,
	}
}

// NeverSinkVersion 供过滤器页显示；查远程失败静默，不返回 error 挡路。
func (s *Svc) NeverSinkVersion() NeverSinkVersionInfo {
	return nsVersionInfo(refreshNSRemote(loadAppConfig(), false))
}

func (s *Svc) DownloadNeverSink(tier string) (string, error) {
	s.mu.Lock()
	g := s.path
	s.mu.Unlock()
	if !validGame(g) {
		return "", errors.New("还没有找到游戏目录")
	}
	tier = strings.TrimSpace(tier)
	if !neverSinkTiers[tier] {
		return "", errors.New("不支持的 NeverSink 档位：" + tier)
	}
	filename := "NeverSink's filter 2 - " + tier + ".filter"
	rawURL := "https://raw.githubusercontent.com/NeverSinkDev/NeverSink-Filter-for-PoE2/main/" + url.PathEscape(filename)
	req, err := http.NewRequest("GET", rawURL, nil)
	if err != nil {
		return "", err
	}
	req.Header.Set("User-Agent", "poe2zh-helper/"+version)
	resp, err := (&http.Client{Timeout: 20 * time.Second}).Do(req)
	if err != nil {
		return "", fmt.Errorf("下载失败（检查网络/代理）：%v", err)
	}
	defer resp.Body.Close()
	if resp.StatusCode != 200 {
		return "", fmt.Errorf("下载失败（HTTP %d）", resp.StatusCode)
	}
	data, err := io.ReadAll(io.LimitReader(resp.Body, 5<<20+1))
	if err != nil {
		return "", err
	}
	if len(data) == 0 || len(data) > 5<<20 {
		return "", errors.New("下载内容异常（空文件或超过 5 MB）")
	}
	txt := string(data)
	if !strings.Contains(txt, "Show") && !strings.Contains(txt, "Hide") {
		return "", errors.New("下载内容不是有效的 PoE 2 过滤器")
	}
	dir := filtersDir(g)
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return "", err
	}
	rawTmp := filepath.Join(dir, filename+".raw.poe2zh.tmp")
	outTmp := filepath.Join(dir, filename+".poe2zh.tmp")
	defer os.Remove(rawTmp)
	defer os.Remove(outTmp)
	if err := os.WriteFile(rawTmp, data, 0o644); err != nil {
		return "", err
	}
	tr, err := translateFilterFile(g, rawTmp, outTmp)
	if err != nil {
		return "", err
	}
	finalName := localizeFilterFilename(filename, tr.Lang)
	dst := filepath.Join(dir, finalName)
	if err := os.Rename(outTmp, dst); err != nil {
		return "", err
	}
	// 记录本地版本 = 官方最新 Release tag（查不到也不影响下载成功）
	cfg := refreshNSRemote(loadAppConfig(), true)
	verNote := ""
	if cfg.NSRemoteTag != "" {
		cfg.NSFilterTag, cfg.NSFilterDate, cfg.NSFilterTier = cfg.NSRemoteTag, cfg.NSRemoteDate, tier
		_ = saveAppConfig(cfg)
		verNote = "（NeverSink " + cfg.NSFilterTag + "）"
	}
	return formatFilterTranslateMsg(fmt.Sprintf("✅ 已下载并安装%s（%.0f KB）：", verNote, float64(len(data))/1024), finalName, tr), nil
}

func (s *Svc) DeleteFilter(name string) error {
	s.mu.Lock()
	g := s.path
	s.mu.Unlock()
	if !validGame(g) {
		return errors.New("还没有找到游戏目录")
	}
	if name == "" || filepath.Base(name) != name || !strings.HasSuffix(strings.ToLower(name), ".filter") {
		return errors.New("无效的过滤器文件名")
	}
	return os.Remove(filepath.Join(filtersDir(g), name))
}

// ── 一键日志体检 ──

var reDiagTime = regexp.MustCompile(`Path of Exile 2-(\d{4}-\d{2}-\d{2}-\d{6})`)

func readTailBytes(path string, maxBytes int64) (string, error) {
	f, err := os.Open(path)
	if err != nil {
		return "", err
	}
	defer f.Close()
	st, err := f.Stat()
	if err != nil {
		return "", err
	}
	off := st.Size() - maxBytes
	if off < 0 {
		off = 0
	}
	if _, err := f.Seek(off, io.SeekStart); err != nil {
		return "", err
	}
	b, err := io.ReadAll(f)
	if err != nil {
		return "", err
	}
	return string(b), nil
}

func (s *Svc) DiagnoseLogs() ([]string, error) {
	s.mu.Lock()
	g := s.path
	st := s.state
	s.mu.Unlock()
	if !validGame(g) {
		return nil, errors.New("还没有找到游戏目录")
	}
	var out []string
	mode := gameMode(g)
	out = append(out, fmt.Sprintf("开始体检：%s 模式 · 状态=%s · 助手=v%s", mode, st, version))

	// 1. 备份与指纹
	if mode == "steam" {
		bakDir := filepath.Join(g, steamBackupDir)
		bm, err := readSteamManifest(filepath.Join(bakDir, "manifest.json"))
		if err != nil {
			out = append(out, "⚠️ Steam 原版备份不存在（首次汉化时会自动创建）")
		} else {
			local, _, _ := steamBuildVer(g)
			ov := officialVer(g)
			out = append(out, fmt.Sprintf("  备份 Build：%s · 当前 Steam Build：%s · 目标分包：%s", ov, "Build "+local, bm.HostBundle))
			if ok, reason := steamBackupFilesMatchPatched(g, bakDir, bm); ok {
				out = append(out, "  补丁指纹：正常（"+reason+"）")
			} else if st == "EN" {
				out = append(out, "  补丁指纹：当前为英文原版")
			} else {
				out = append(out, "⚠️ 补丁指纹提示："+reason)
			}
		}
	}

	// 2. 最近一次汉化日志
	if b, err := os.ReadFile(logPath()); err != nil {
		out = append(out, "  最近一次汉化日志：暂无")
	} else {
		lst, _ := os.Stat(logPath())
		when := ""
		if lst != nil {
			when = formatLocalTime(lst.ModTime())
		}
		txt := string(b)
		verdict := "未见 OVERALL 结论"
		if strings.Contains(txt, "OVERALL: PASS") {
			verdict = "OVERALL: PASS"
		} else if strings.Contains(txt, "OVERALL: FAIL") {
			verdict = "OVERALL: FAIL"
		}
		out = append(out, fmt.Sprintf("  最近汉化日志（%s）：%s", when, verdict))
		for _, ln := range strings.Split(txt, "\n") {
			ln = strings.TrimSpace(ln)
			if strings.Contains(ln, "opencc t2s chars") || strings.Contains(ln, "0 corrupted") || strings.Contains(ln, "main quests marked") || strings.Contains(ln, "Quest Tracker fonts") {
				out = append(out, "  "+ln)
			}
		}
	}

	// 3. Client.txt 尾部错误统计
	clientLog := filepath.Join(g, "Cache/Logs/Client.txt")
	if tail, err := readTailBytes(clientLog, 512<<10); err != nil {
		out = append(out, "  Client.txt：未找到")
	} else {
		cWstr := strings.Count(tail, "Unable to convert wstring to string")
		cGen := strings.Count(tail, "[Failed to generate message]")
		cEpk := strings.Count(tail, "Using fallback EPK file")
		cNet := strings.Count(tail, "DeserialisationFailure")
		if cWstr == 0 && cGen == 0 && cEpk == 0 && cNet == 0 {
			out = append(out, "  Client.txt 尾部 512 KB：未发现异常错误")
		} else {
			if cWstr > 0 || cGen > 0 || cEpk > 0 {
				out = append(out, fmt.Sprintf("⚠️ Client.txt 检测到资源/编码错误：wstring=%d，FailedMsg=%d，MissingEPK=%d（建议用最新版重打简中）", cWstr, cGen, cEpk))
			}
			if cNet > 0 {
				out = append(out, fmt.Sprintf("⚠️ Client.txt 检测到已知 Mac 聊天反序列化错误：%d 次（建议游戏内输入 /dnd）", cNet))
			}
		}
	}

	// 4. 最近崩溃报告
	diagDir := filepath.Join(home(), "Library/Logs/DiagnosticReports")
	if ents, err := os.ReadDir(diagDir); err == nil {
		var reports []string
		for _, e := range ents {
			if strings.HasPrefix(e.Name(), "Path of Exile 2-") && strings.HasSuffix(e.Name(), ".ips") {
				reports = append(reports, e.Name())
			}
		}
		sort.Strings(reports)
		if len(reports) == 0 {
			out = append(out, "  崩溃报告：无")
		} else {
			last := reports[len(reports)-1]
			label := last
			if m := reDiagTime.FindStringSubmatch(last); m != nil {
				label = m[1]
			}
			out = append(out, fmt.Sprintf("  崩溃报告：共 %d 份，最新为 %s", len(reports), label))
		}
	}

	// 5. 当前 .ini 与过滤器概况
	ini := s.GetGameIni()
	if ini.Exists {
		perf := "all"
		if ini.PerfCompact {
			perf = "single"
		}
		out = append(out, fmt.Sprintf("  画面配置：%s×%s · %s (%s) · 屏幕空间特效=%s · F1面板=%s · 物品英文=%v · 技能英文=%v", ini.Width, ini.Height, ini.Upscale, ini.UpscaleQuality, ini.Screenspace, perf, ini.EngItems, ini.EngSkills))
	}
	if fs, err := s.ListFilters(); err == nil {
		out = append(out, fmt.Sprintf("  物品过滤器：已安装 %d 个（%s）", len(fs), filtersDir(g)))
	}
	out = append(out, "✅ 体检完成（纯只读检查，未改动任何文件）。")
	return out, nil
}
