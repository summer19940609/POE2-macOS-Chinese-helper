package main

import (
	"reflect"
	"strings"
	"testing"
)

func TestPatchOptsArgs(t *testing.T) {
	if got := patchOptsArgs(defaultPatchOpts(), false); got != nil {
		t.Fatalf("expected nil for TW mode, got %v", got)
	}
	got := patchOptsArgs(defaultPatchOpts(), true)
	want := []string{"--sc", "--quest-font", "large"}
	if !reflect.DeepEqual(got, want) {
		t.Fatalf("default SC args = %v, want %v", got, want)
	}
	got = patchOptsArgs(PatchOpts{
		FontBold:       true,
		QuestFont:      "xl",
		MarkMainQuests: false,
		Glossary:       true,
	}, true)
	want = []string{"--sc", "--quest-font", "xl", "--font-bold", "--no-mark-main-quests", "--poe2-glossary"}
	if !reflect.DeepEqual(got, want) {
		t.Fatalf("custom SC args = %v, want %v", got, want)
	}
}

func TestUpdateIniValuesPreservesFormattingAndAddsMissing(t *testing.T) {
	raw := "[DISPLAY]\r\nresolution_width=1920\r\nupscale=Bilinear\r\n[UI]\r\nchat_box_font_size=small\r\n"
	out := updateIniValues(raw, map[string]map[string]string{
		"DISPLAY": {
			"resolution_width":    "2560",
			"screenspace_effects": "0",
		},
		"UI": {
			"show_english_item_names": "true",
		},
	})
	if !strings.Contains(out, "\r\n") {
		t.Fatalf("expected CRLF preserved")
	}
	m := parseIniMap(out)
	if m["DISPLAY"]["resolution_width"] != "2560" {
		t.Fatalf("width not updated: %q", m["DISPLAY"]["resolution_width"])
	}
	if m["DISPLAY"]["upscale"] != "Bilinear" {
		t.Fatalf("untouched key changed: %q", m["DISPLAY"]["upscale"])
	}
	if m["DISPLAY"]["screenspace_effects"] != "0" {
		t.Fatalf("missing key not inserted: %#v", m["DISPLAY"])
	}
	if m["UI"]["show_english_item_names"] != "true" {
		t.Fatalf("missing UI key not inserted: %#v", m["UI"])
	}
	if m["UI"]["chat_box_font_size"] != "small" {
		t.Fatalf("untouched UI key changed")
	}
}

func TestDeleteFilterRejectsTraversal(t *testing.T) {
	s := &Svc{path: t.TempDir()}
	for _, bad := range []string{"", "../secret.filter", "a/b.filter", "notes.txt"} {
		if err := s.DeleteFilter(bad); err == nil {
			t.Fatalf("expected error for %q", bad)
		}
	}
}
