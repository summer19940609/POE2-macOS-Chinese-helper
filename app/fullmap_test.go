package main

import (
	"os"
	"os/exec"
	"path/filepath"
	"testing"
)

func TestFullMapPatchScriptPresent(t *testing.T) {
	// From app/ during go test, tools live at ../tools
	root, err := filepath.Abs("..")
	if err != nil {
		t.Fatal(err)
	}
	script := filepath.Join(root, "tools", "patch_fullmap.py")
	if _, err := os.Stat(script); err != nil {
		t.Fatalf("missing %s: %v", script, err)
	}
	// Syntax check when python is available
	py := python()
	if out, err := exec.Command(py, "-I", "-m", "py_compile", script).CombinedOutput(); err != nil {
		t.Fatalf("py_compile failed: %v\n%s", err, out)
	}
}

func TestFullMapHLSLSubstitutionLengths(t *testing.T) {
	pairs := [][2]string{
		{"if(visibility_fully_revealed > 0.5f)", "if(visibility_fully_revealed >-1.0f)"},
		{"if(visibility_walkable_revealed > 0.5f)", "if(visibility_walkable_revealed > 9.5f)"},
	}
	for _, p := range pairs {
		if len(p[0]) != len(p[1]) {
			t.Fatalf("length mismatch %q (%d) vs %q (%d)", p[0], len(p[0]), p[1], len(p[1]))
		}
	}
}

func TestSetFullMapRequiresGamePath(t *testing.T) {
	s := &Svc{}
	if _, err := s.SetFullMap(true); err == nil {
		t.Fatal("expected error without game path")
	}
}
