package main

import (
	"os/exec"
	"path/filepath"
	"testing"
)

func TestMarkerSizePatchScriptPresent(t *testing.T) {
	root, err := filepath.Abs("..")
	if err != nil {
		t.Fatal(err)
	}
	script := filepath.Join(root, "tools", "patch_marker_size.py")
	if out, err := exec.Command(python(), "-I", "-m", "py_compile", script).CombinedOutput(); err != nil {
		t.Fatalf("py_compile failed: %v\n%s", err, out)
	}
}

func TestSetMarkerSizeRequiresGamePath(t *testing.T) {
	s := &Svc{}
	if _, err := s.SetMarkerSize(true); err == nil {
		t.Fatal("expected error without game path")
	}
}
