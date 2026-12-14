package main

import (
	"os"
	"path/filepath"
	"testing"
	"time"
)

func TestGameModeDetection(t *testing.T) {
	tmp := t.TempDir()

	// Empty directory
	if got := gameMode(tmp); got != "" {
		t.Fatalf("empty dir: got %q, want empty", got)
	}

	// Standalone layout
	standalone := filepath.Join(tmp, "standalone")
	if err := os.MkdirAll(filepath.Join(standalone, filepath.Dir(appExe)), 0o755); err != nil {
		t.Fatal(err)
	}
	os.WriteFile(filepath.Join(standalone, "Content.ggpk"), []byte("x"), 0o644)
	os.WriteFile(filepath.Join(standalone, appExe), []byte("x"), 0o755)
	if got := gameMode(standalone); got != "standalone" {
		t.Fatalf("standalone: got %q, want standalone", got)
	}

	// Steam layout
	steam := filepath.Join(tmp, "steam")
	if err := os.MkdirAll(filepath.Join(steam, "Bundles2"), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.MkdirAll(filepath.Join(steam, filepath.Dir(steamExe)), 0o755); err != nil {
		t.Fatal(err)
	}
	os.WriteFile(filepath.Join(steam, "Bundles2/_.index.bin"), []byte("x"), 0o644)
	os.WriteFile(filepath.Join(steam, steamExe), []byte("x"), 0o755)
	if got := gameMode(steam); got != "steam" {
		t.Fatalf("steam: got %q, want steam", got)
	}
}

func TestSteamBuildVerAndAtomicCopy(t *testing.T) {
	tmp := t.TempDir()
	gameDir := filepath.Join(tmp, "steamapps/common/Path of Exile 2")
	if err := os.MkdirAll(gameDir, 0o755); err != nil {
		t.Fatal(err)
	}
	acf := filepath.Join(tmp, "steamapps/appmanifest_2694490.acf")
	os.WriteFile(acf, []byte("\"AppState\"\n{\n\t\"buildid\"\t\"27353744\"\n\t\"TargetBuildID\"\t\"27353744\"\n\t\"LastUpdated\"\t\"1797207880\"\n}\n"), 0o644)

	local, target, updatedAt := steamBuildVer(gameDir)
	if local != "27353744" || target != "27353744" || updatedAt.Unix() != 1797207880 {
		t.Fatalf("steamBuildVer: got (%q, %q, %v)", local, target, updatedAt)
	}

	// Official patch older than local Steam update => not newer
	oldMod := time.Unix(1797108463, 0)
	if steamHasNewerGGG("", "1.0.0.3.3", updatedAt, oldMod) {
		t.Fatal("older server patch should not trigger newer")
	}
	// Official patch newer than local Steam update by >10m => newer even if Steam closed
	newMod := updatedAt.Add(30 * time.Minute)
	if !steamHasNewerGGG("", "1.0.0.4", updatedAt, newMod) {
		t.Fatal("newer server patch timestamp should trigger newer")
	}
	// Saved officialGGG version older than serverVer => newer
	if !steamHasNewerGGG("1.0.0.3.3", "1.0.0.4", updatedAt, oldMod) {
		t.Fatal("higher serverVer than saved officialGGG should trigger newer")
	}

	src := filepath.Join(tmp, "src.bin")
	dst := filepath.Join(tmp, "sub/dst.bin")
	os.WriteFile(src, []byte("hello-poe2"), 0o644)
	if err := copyFileAtomic(src, dst); err != nil {
		t.Fatalf("copyFileAtomic: %v", err)
	}
	got, err := os.ReadFile(dst)
	if err != nil || string(got) != "hello-poe2" {
		t.Fatalf("copied content mismatch: %q, err=%v", got, err)
	}
}
