package main

import (
	_ "embed"
	"encoding/json"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"strings"
	"sync"
	"time"

	"github.com/egoist/mygo"
)

//go:embed web/campaign.json
var campaignJSON string

// ZoneInfo describes the latest area entered by the player, read strictly read-only from Cache/Logs/Client.txt.
type ZoneInfo struct {
	Found   bool   `json:"found"`
	AreaID  string `json:"areaId"`
	Name    string `json:"name"`
	Level   string `json:"level"`
	Time    string `json:"time"`
	Running bool   `json:"running"`
	Error   string `json:"error,omitempty"`
}

var (
	reGenArea     = regexp.MustCompile(`^(\d{4}/\d{2}/\d{2} \d{2}:\d{2}:\d{2}) .*Generating level (\d+) area "([^"]+)"`)
	reLoadScreen  = regexp.MustCompile(`^(\d{4}/\d{2}/\d{2} \d{2}:\d{2}:\d{2}) .*\[LOADING SCREEN\] \(([^)]+)\)`)
)

func (s *Svc) GetCampaignData() string {
	return campaignJSON
}

func (s *Svc) GetCurrentZone() ZoneInfo {
	s.mu.Lock()
	g := s.path
	s.mu.Unlock()
	zi := ZoneInfo{Running: gameRunning()}
	if !validGame(g) {
		zi.Error = "还没有找到游戏目录"
		return zi
	}
	tail, err := readTailBytes(filepath.Join(g, "Cache/Logs/Client.txt"), 96<<10)
	if err != nil {
		if os.IsNotExist(err) {
			zi.Error = "未找到 Client.txt（请先进入游戏一次）"
			return zi
		}
		zi.Error = err.Error()
		return zi
	}
	lines := strings.Split(tail, "\n")
	var lastGenIdx, lastLoadIdx = -1, -1
	var genTime, genLevel, genID string
	var loadTime, loadName string
	for i, raw := range lines {
		ln := strings.TrimSpace(raw)
		if m := reGenArea.FindStringSubmatch(ln); m != nil {
			lastGenIdx = i
			genTime, genLevel, genID = m[1], m[2], m[3]
			continue
		}
		if m := reLoadScreen.FindStringSubmatch(ln); m != nil {
			lastLoadIdx = i
			loadTime, loadName = m[1], m[2]
		}
	}
	if lastGenIdx < 0 && lastLoadIdx < 0 {
		// Fall back to a larger read if the player stayed in one zone for a long time.
		if larger, err2 := readTailBytes(filepath.Join(g, "Cache/Logs/Client.txt"), 512<<10); err2 == nil {
			for i, raw := range strings.Split(larger, "\n") {
				ln := strings.TrimSpace(raw)
				if m := reGenArea.FindStringSubmatch(ln); m != nil {
					lastGenIdx = i
					genTime, genLevel, genID = m[1], m[2], m[3]
				} else if m := reLoadScreen.FindStringSubmatch(ln); m != nil {
					lastLoadIdx = i
					loadTime, loadName = m[1], m[2]
				}
			}
		}
	}
	if lastGenIdx < 0 && lastLoadIdx < 0 {
		return zi
	}
	zi.Found = true
	if lastGenIdx >= 0 {
		zi.AreaID = genID
		zi.Level = genLevel
		zi.Time = genTime
	}
	if lastLoadIdx >= 0 && lastLoadIdx >= lastGenIdx {
		zi.Name = loadName
		zi.Time = loadTime
	} else if lastGenIdx < 0 {
		zi.Name = loadName
		zi.Time = loadTime
	}
	return zi
}

// ── 进图 macOS 系统通知（方案 B：零注入、无悬浮窗，仅在进入含重要奖励的新地图时提示）──

type campTag struct {
	K string `json:"k"`
	T string `json:"t"`
}
type campStep struct {
	ID   string    `json:"id"`
	Text string    `json:"text"`
	Tags []campTag `json:"tags"`
}
type campZone struct {
	ID      string     `json:"id"`
	ZH      string     `json:"zh"`
	Lvl     string     `json:"lvl"`
	Aliases []string   `json:"aliases"`
	Steps   []campStep `json:"steps"`
}
type campDoc struct {
	Acts []struct {
		Act   int        `json:"act"`
		Title string     `json:"title"`
		Zones []campZone `json:"zones"`
	} `json:"acts"`
}

var (
	campParseOnce sync.Once
	campParsed    campDoc
)

func getParsedCampaign() *campDoc {
	campParseOnce.Do(func() {
		_ = json.Unmarshal([]byte(campaignJSON), &campParsed)
	})
	return &campParsed
}

func isKeyRewardTag(k string) bool {
	return k == "perm" || k == "asc" || k == "choice" || k == "craft"
}

func findCampaignZone(zi ZoneInfo) (int, *campZone) {
	if !zi.Found {
		return 0, nil
	}
	doc := getParsedCampaign()
	for _, a := range doc.Acts {
		for i := range a.Zones {
			z := &a.Zones[i]
			if zi.AreaID != "" {
				if z.ID == zi.AreaID {
					return a.Act, z
				}
				for _, al := range z.Aliases {
					if al == zi.AreaID {
						return a.Act, z
					}
				}
			}
			if zi.Name != "" && z.ZH == zi.Name {
				return a.Act, z
			}
		}
	}
	return 0, nil
}

func buildZoneNotification(zi ZoneInfo) (title, subtitle, body string, ok bool) {
	act, z := findCampaignZone(zi)
	if z == nil {
		return "", "", "", false
	}
	var items []string
	for _, st := range z.Steps {
		var labels []string
		for _, tg := range st.Tags {
			if isKeyRewardTag(tg.K) && tg.T != "" {
				labels = append(labels, tg.T)
			}
		}
		if len(labels) == 0 {
			continue
		}
		items = append(items, fmt.Sprintf("• %s [%s]", st.Text, strings.Join(labels, " / ")))
	}
	if len(items) == 0 {
		return "", "", "", false
	}
	if len(items) > 3 {
		extra := len(items) - 3
		items = append(items[:3], fmt.Sprintf("…另有 %d 项（切回助手查看）", extra))
	}
	title = fmt.Sprintf("第 %d 幕 · %s", act, z.ZH)
	subtitle = fmt.Sprintf("Lv.%s · 本图永久/重要奖励提醒", z.Lvl)
	body = strings.Join(items, "\n")
	return title, subtitle, body, true
}

func sendZoneNotification(title, subtitle, body string) (string, error) {
	n := mygo.NewNotification(mygo.NotificationOptions{
		ID:       "poe2zh-zone",
		Title:    title,
		Subtitle: subtitle,
		Body:     body,
		Silent:   true,
		Group:    "poe2zh-campaign",
	})
	if err := n.Show(); err == nil {
		return "macOS 原生通知", nil
	} else {
		// 签名或权限原因导致原生通知失败时，回退到 osascript（argv 传参，无注入风险）
		script1 := "on run argv"
		script2 := "display notification (item 1 of argv) with title (item 2 of argv) subtitle (item 3 of argv)"
		script3 := "end run"
		cmd := exec.Command("/usr/bin/osascript", "-e", script1, "-e", script2, "-e", script3, "--", body, title, subtitle)
		if out, err2 := cmd.CombinedOutput(); err2 != nil {
			return "", fmt.Errorf("%v (fallback: %v %s)", err, err2, strings.TrimSpace(string(out)))
		}
		return "系统横幅 (osascript)", nil
	}
}

func (s *Svc) GetZoneNotify() bool {
	return zoneNotifyEnabled(loadAppConfig())
}

func (s *Svc) SetZoneNotify(on bool) (bool, error) {
	cfg := loadAppConfig()
	v := on
	cfg.ZoneNotify = &v
	if err := saveAppConfig(cfg); err != nil {
		return false, err
	}
	return on, nil
}

func (s *Svc) TestZoneNotify() (string, error) {
	zi := s.GetCurrentZone()
	title, sub, body, ok := buildZoneNotification(zi)
	if !ok {
		title = "第 3 幕 · 丛林遗迹（测试）"
		sub = "Lv.30–31 · 进图奖励提醒示例"
		body = "• 击杀「强力银拳」（Mighty Silverfist） [+2 天赋点]"
	}
	via, err := sendZoneNotification(title, sub, body)
	if err != nil {
		return "", fmt.Errorf("发送通知失败：%v（请在系统设置 → 通知 中检查是否允许）", err)
	}
	return fmt.Sprintf("✅ 已发送测试通知（%s）：%s", via, title), nil
}

func (s *Svc) startZoneWatcher() {
	go func() {
		lastKey := ""
		if cur := s.GetCurrentZone(); cur.Found {
			lastKey = cur.AreaID + "|" + cur.Name
		}
		ticker := time.NewTicker(2500 * time.Millisecond)
		defer ticker.Stop()
		for range ticker.C {
			if !s.GetZoneNotify() || !gameRunning() {
				continue
			}
			zi := s.GetCurrentZone()
			if !zi.Found {
				continue
			}
			key := zi.AreaID + "|" + zi.Name
			if key == lastKey {
				continue
			}
			lastKey = key
			if title, sub, body, ok := buildZoneNotification(zi); ok {
				_, _ = sendZoneNotification(title, sub, body)
			}
		}
	}()
}
