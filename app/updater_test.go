package main

import (
	"crypto/sha256"
	"encoding/hex"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"testing"
)

func TestCheckUpdateNoReleasesYet(t *testing.T) {
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch r.URL.Path {
		case "/repos/" + repo + "/releases/latest":
			w.WriteHeader(404)
			w.Write([]byte(`{"message":"Not Found"}`))
		case "/repos/" + repo + "/releases":
			w.WriteHeader(200)
			w.Write([]byte(`[]`))
		default:
			w.WriteHeader(404)
		}
	}))
	defer srv.Close()

	oldAPI, oldVer := githubAPIBase, version
	githubAPIBase, version = srv.URL, "1.0.6"
	defer func() { githubAPIBase, version = oldAPI, oldVer }()

	s := &Svc{}
	u, err := s.CheckUpdate()
	if err != nil {
		t.Fatalf("CheckUpdate returned unexpected err: %v", err)
	}
	if !u.NoRelease || u.Newer || u.Latest != "1.0.6" {
		t.Fatalf("unexpected Update for empty releases: %+v", u)
	}
}

func TestCheckUpdateParsesReleaseAssets(t *testing.T) {
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path != "/repos/"+repo+"/releases/latest" {
			w.WriteHeader(404)
			return
		}
		w.WriteHeader(200)
		w.Write([]byte(`{
			"tag_name": "v1.0.7",
			"name": "v1.0.7 上游汉化同步",
			"body": "- 同步最新上游汉化工具",
			"html_url": "https://github.com/` + repo + `/releases/tag/v1.0.7",
			"published_at": "2026-12-15T04:00:00Z",
			"assets": [
				{"name": "poe2zh-macos-arm64.zip", "browser_download_url": "https://github.com/` + repo + `/releases/download/v1.0.7/poe2zh-macos-arm64.zip"},
				{"name": "流放之路2汉化助手.dmg", "browser_download_url": "https://github.com/` + repo + `/releases/download/v1.0.7/dmg"},
				{"name": "SHA256SUMS.txt", "browser_download_url": "https://github.com/` + repo + `/releases/download/v1.0.7/SHA256SUMS.txt"}
			]
		}`))
	}))
	defer srv.Close()

	oldAPI, oldVer := githubAPIBase, version
	githubAPIBase, version = srv.URL, "1.0.6"
	defer func() { githubAPIBase, version = oldAPI, oldVer }()

	s := &Svc{}
	u, err := s.CheckUpdate()
	if err != nil {
		t.Fatalf("CheckUpdate err: %v", err)
	}
	if !u.Newer || u.NoRelease || u.Latest != "1.0.7" || u.Date != "2026-12-15" {
		t.Fatalf("unexpected update fields: %+v", u)
	}
	if u.ZipName != "poe2zh-macos-arm64.zip" || u.DMGName != "流放之路2汉化助手.dmg" || u.SHAURL == "" {
		t.Fatalf("unexpected parsed assets: %+v", u)
	}
}

func TestVerifySHA256AndReplaceAppBundle(t *testing.T) {
	tmp := t.TempDir()
	pkg := filepath.Join(tmp, "poe2zh-macos-arm64.zip")
	payload := []byte("poe2-release-archive-bytes")
	os.WriteFile(pkg, payload, 0o644)
	sum := sha256.Sum256(payload)
	hexSum := hex.EncodeToString(sum[:])

	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path == "/good" {
			w.Write([]byte(hexSum + "  poe2zh-macos-arm64.zip\n"))
			return
		}
		w.Write([]byte("0000000000000000000000000000000000000000000000000000000000000000  poe2zh-macos-arm64.zip\n"))
	}))
	defer srv.Close()

	if err := verifyAssetSHA256(srv.URL+"/good", "poe2zh-macos-arm64.zip", pkg); err != nil {
		t.Fatalf("expected valid sha256, got err: %v", err)
	}
	if err := verifyAssetSHA256(srv.URL+"/bad", "poe2zh-macos-arm64.zip", pkg); err == nil {
		t.Fatalf("expected mismatch error for bad sha256")
	}

	// Test atomic app bundle replacement
	appsDir := filepath.Join(tmp, "Applications")
	curApp := filepath.Join(appsDir, "流放之路2汉化助手.app")
	newApp := filepath.Join(tmp, "extracted", "流放之路2汉化助手.app")
	os.MkdirAll(filepath.Join(curApp, "Contents"), 0o755)
	os.MkdirAll(filepath.Join(newApp, "Contents"), 0o755)
	os.WriteFile(filepath.Join(curApp, "Contents/marker.txt"), []byte("v1.0.6"), 0o644)
	os.WriteFile(filepath.Join(newApp, "Contents/marker.txt"), []byte("v1.0.7"), 0o644)

	if err := replaceAppBundle(newApp, curApp); err != nil {
		t.Fatalf("replaceAppBundle err: %v", err)
	}
	got, err := os.ReadFile(filepath.Join(curApp, "Contents/marker.txt"))
	if err != nil || string(got) != "v1.0.7" {
		t.Fatalf("expected v1.0.7 after replace, got %q (err=%v)", got, err)
	}

	// Test URL allowlist
	if !allowedAssetURL("https://github.com/" + repo + "/releases/download/v1.0.7/poe2zh-macos-arm64.zip") {
		t.Fatal("repo release download URL should be allowed")
	}
	if allowedAssetURL("https://evil.example.com/poe2zh.zip") {
		t.Fatal("external URL must be rejected")
	}
}
