package main

import (
	"os"
	"path/filepath"
	"testing"
)

func TestNeedsRepatch(t *testing.T) {
	cases := []struct {
		name                                                  string
		lastLang, lastBuild, lastSig, curBuild, curSig, state string
		want                                                  bool
	}{
		{"build changed, back to EN", "zh", "Build 100", "sha256:a", "Build 101", "sha256:b", "EN", true},
		{"sig changed, back to EN", "zhs", "", "sha256:a", "", "sha256:b", "EN", true},
		{"still ZH", "zh", "Build 100", "sha256:a", "Build 101", "sha256:b", "ZH", false},
		{"nothing changed", "zh", "Build 100", "sha256:a", "Build 100", "sha256:a", "EN", false},
		{"never localized", "", "", "", "Build 101", "sha256:b", "EN", false},
		{"no evidence (old version upgrade)", "zh", "", "", "Build 101", "sha256:b", "EN", false},
	}
	for _, c := range cases {
		if got := needsRepatch(c.lastLang, c.lastBuild, c.lastSig, c.curBuild, c.curSig, c.state); got != c.want {
			t.Errorf("%s: got %v want %v", c.name, got, c.want)
		}
	}
}

// makeFakeSteam 建一个最小 Steam 版目录：索引 + 可执行文件 + 备份清单与文件。
func makeFakeSteam(t *testing.T) string {
	t.Helper()
	g := t.TempDir()
	must := func(rel, content string) {
		p := filepath.Join(g, filepath.FromSlash(rel))
		if err := os.MkdirAll(filepath.Dir(p), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(p, []byte(content), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	must("Bundles2/_.index.bin", "fake-index")
	must("Bundles2/host.bundle.bin", "fake-host")
	must(steamExe, "fake-exe")
	must(steamBackupDir+"/manifest.json", `{"host_bundle":"Bundles2/host.bundle.bin","files":["Bundles2/_.index.bin","Bundles2/host.bundle.bin"]}`)
	must(steamBackupDir+"/Bundles2/_.index.bin", "orig-index")
	must(steamBackupDir+"/Bundles2/host.bundle.bin", "orig-host")
	return g
}

func TestBackupMetaAndVerify(t *testing.T) {
	g := makeFakeSteam(t)
	writeBackupMeta(g, []string{"Bundles2/_.index.bin", "Bundles2/host.bundle.bin"})
	s := &Svc{path: g}
	bi := s.VerifyBackup()
	if !bi.Exists || !bi.Verified {
		t.Fatalf("expected verified backup, got %+v", bi)
	}
	if bi.CreatedAt == "" {
		t.Fatal("expected createdAt from meta")
	}
	// 篡改备份文件后应校验失败
	if err := os.WriteFile(filepath.Join(g, steamBackupDir, "Bundles2/_.index.bin"), []byte("tampered!!"), 0o644); err != nil {
		t.Fatal(err)
	}
	if bi = s.VerifyBackup(); bi.Verified {
		t.Fatalf("tampered backup should not verify: %+v", bi)
	}
}

func TestIndexSigChanges(t *testing.T) {
	g := makeFakeSteam(t)
	a := indexSig(g)
	if a == "" {
		t.Fatal("empty sig")
	}
	if err := os.WriteFile(filepath.Join(g, "Bundles2/_.index.bin"), []byte("updated-index"), 0o644); err != nil {
		t.Fatal(err)
	}
	if b := indexSig(g); b == a {
		t.Fatal("sig should change after index update")
	}
}

func TestPreflightFakeSteam(t *testing.T) {
	g := makeFakeSteam(t)
	pf := preflightChecks(g, "EN")
	// Linux 测试机上 toolsRoot/envProblem 可能不通过，只断言目录与数据包两项。
	byName := map[string]PreflightItem{}
	for _, it := range pf.Items {
		byName[it.Name] = it
	}
	if !byName["游戏目录"].OK {
		t.Errorf("游戏目录 should pass: %+v", pf.Items)
	}
	if !byName["数据包位置"].OK {
		t.Errorf("数据包位置 should pass: %+v", pf.Items)
	}
	if !byName["Bundles2 分包"].OK {
		t.Errorf("Bundles2 分包 should pass: %+v", pf.Items)
	}
	// 已是中文但备份被破坏时，备份项必须硬失败
	os.Remove(filepath.Join(g, steamBackupDir, "Bundles2/host.bundle.bin"))
	pf = preflightChecks(g, "ZH")
	for _, it := range pf.Items {
		if it.Name == "原版备份" && it.OK {
			t.Errorf("原版备份 should fail when backup file missing")
		}
	}
	if pf.OK {
		t.Errorf("preflight should not pass with broken backup in ZH state")
	}
}
