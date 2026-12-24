package main

import (
	_ "embed"
	"os"
	"path/filepath"
	"regexp"
	"strings"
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
	reGenArea    = regexp.MustCompile(`^(\d{4}/\d{2}/\d{2} \d{2}:\d{2}:\d{2}) .*Generating level (\d+) area "([^"]+)"`)
	reLoadScreen = regexp.MustCompile(`^(\d{4}/\d{2}/\d{2} \d{2}:\d{2}:\d{2}) .*\[LOADING SCREEN\] \(([^)]+)\)`)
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
