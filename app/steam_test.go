package main

import (
	"encoding/binary"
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
	// Saved officialGGG version older than serverVer => newer ONLY when backup build matches current build
	effSame := steamEffectiveOfficialGGG("Build 27353744", "Build 27353744", "1.0.0.3.3")
	if !steamHasNewerGGG(effSame, "1.0.0.4", updatedAt, oldMod) {
		t.Fatal("higher serverVer than matching-build officialGGG should trigger newer")
	}
	// Steam already updated to a newer build while backup still holds an older build => stale officialGGG must be ignored
	effStale := steamEffectiveOfficialGGG("Build 27464856", "Build 27379638", "1.0.0.4")
	if effStale != "" {
		t.Fatalf("expected stale officialGGG to be ignored, got %q", effStale)
	}
	if steamHasNewerGGG(effStale, "1.0.0.5.2", updatedAt, oldMod) {
		t.Fatal("stale backup ggg_version must not false-positive after Steam updates to a new build")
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

func makeFakeBundle(chunkMagic byte, chunkMagic2 byte) []byte {
	headLen := uint32(52)
	buf := make([]byte, 12+int(headLen)+4)
	binary.LittleEndian.PutUint32(buf[8:12], headLen)
	buf[12+headLen] = chunkMagic
	buf[12+headLen+1] = chunkMagic2
	return buf
}

func TestSteamBackupFilesMatchPatched(t *testing.T) {
	tmp := t.TempDir()
	bakDir := filepath.Join(tmp, steamBackupDir)
	rel := "Bundles2/_.index.bin"
	liveFile := filepath.Join(tmp, filepath.FromSlash(rel))
	bakFile := filepath.Join(bakDir, filepath.FromSlash(rel))
	os.MkdirAll(filepath.Dir(liveFile), 0o755)
	os.MkdirAll(filepath.Dir(bakFile), 0o755)

	rawPatched := makeFakeBundle(0xcc, 0x06)
	os.WriteFile(liveFile, rawPatched, 0o644)
	os.WriteFile(bakFile, makeFakeBundle(0x8c, 0x06), 0o644)
	os.WriteFile(filepath.Join(bakDir, "manifest.json"), []byte(`{"host_bundle":"x","files":["Bundles2/_.index.bin"]}`), 0o644)
	m := steamManifest{HostBundle: "x", Files: []string{rel}}

	// 1. Legacy backup (no patched_state.json): raw uncompressed bundle + untouched mtime => OK
	if ok, why := steamBackupFilesMatchPatched(tmp, bakDir, m); !ok {
		t.Fatalf("expected legacy raw bundle match, got false: %s", why)
	}

	// 2. Legacy backup with newer live mtime => reject
	future := time.Now().Add(2 * time.Minute)
	os.Chtimes(liveFile, future, future)
	if ok, _ := steamBackupFilesMatchPatched(tmp, bakDir, m); ok {
		t.Fatal("expected legacy check to reject newer mtime")
	}

	// 3. Legacy backup with non-raw (Kraken-compressed) bundle => reject
	past := time.Now().Add(-10 * time.Second)
	os.WriteFile(liveFile, makeFakeBundle(0x8c, 0x06), 0o644)
	os.Chtimes(liveFile, past, past)
	if ok, _ := steamBackupFilesMatchPatched(tmp, bakDir, m); ok {
		t.Fatal("expected legacy check to reject non-raw bundle")
	}

	// 4. With patched_state.json: exact SHA-256 match => OK even if mtime changed
	os.WriteFile(liveFile, rawPatched, 0o644)
	if err := writeSteamPatchedState(tmp, bakDir, m, "Build 27491293", "1.0.0.5.3"); err != nil {
		t.Fatalf("writeSteamPatchedState err: %v", err)
	}
	os.Chtimes(liveFile, future, future)
	if ok, why := steamBackupFilesMatchPatched(tmp, bakDir, m); !ok {
		t.Fatalf("expected SHA-256 match to succeed, got false: %s", why)
	}

	// 5. Modify live file bytes => SHA-256 mismatch => reject
	tampered := append([]byte(nil), rawPatched...)
	tampered[len(tampered)-1] ^= 0xff
	os.WriteFile(liveFile, tampered, 0o644)
	if ok, _ := steamBackupFilesMatchPatched(tmp, bakDir, m); ok {
		t.Fatal("expected SHA-256 mismatch to reject modified live file")
	}
}
