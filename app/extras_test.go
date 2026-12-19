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

func TestPerfOverlayIniUpdate(t *testing.T) {
	raw := "[UI]\nperformance_metrics_graph_mode=all\nperformance_metrics_bars=true\n"
	out := updateIniValues(raw, map[string]map[string]string{
		"UI": {
			"performance_metrics_graph_mode": "single",
			"performance_metrics_bars":       "false",
		},
	})
	m := parseIniMap(out)
	if m["UI"]["performance_metrics_graph_mode"] != "single" || m["UI"]["performance_metrics_bars"] != "false" {
		t.Fatalf("unexpected perf overlay values: %#v", m["UI"])
	}
}

func TestMapClearIniUpdate(t *testing.T) {
	raw := "[UI]\nminimap_geometry_alpha=0.55\nminimap_walkability_alpha=0.55\n"
	out := updateIniValues(raw, map[string]map[string]string{
		"UI": {
			"minimap_geometry_alpha":    "1",
			"minimap_walkability_alpha": "0.15",
		},
	})
	m := parseIniMap(out)
	if m["UI"]["minimap_geometry_alpha"] != "1" || m["UI"]["minimap_walkability_alpha"] != "0.15" {
		t.Fatalf("unexpected minimap values: %#v", m["UI"])
	}
}

func TestQolEnhancedIniUpdate(t *testing.T) {
	raw := "[DISPLAY]\ntriple_buffering=true\n[SOUND]\nmute_in_background=false\n[UI]\nshow_player_mini_life_bar=false\nshow_life_levels=false\nalways_show_sockets=false\nshow_aura_icons=false\n"
	out := updateIniValues(raw, map[string]map[string]string{
		"DISPLAY": {
			"triple_buffering": "false",
		},
		"UI": {
			"show_player_mini_life_bar": "true",
			"show_life_levels":          "true",
			"always_show_sockets":       "true",
			"show_aura_icons":           "true",
		},
		"SOUND": {
			"mute_in_background": "true",
		},
	})
	m := parseIniMap(out)
	if m["DISPLAY"]["triple_buffering"] != "false" {
		t.Fatalf("DISPLAY.triple_buffering = %q, want false", m["DISPLAY"]["triple_buffering"])
	}
	for _, k := range []string{"show_player_mini_life_bar", "show_life_levels", "always_show_sockets", "show_aura_icons"} {
		if m["UI"][k] != "true" {
			t.Fatalf("UI.%s = %q, want true", k, m["UI"][k])
		}
	}
	if m["SOUND"]["mute_in_background"] != "true" {
		t.Fatalf("SOUND.mute_in_background = %q, want true", m["SOUND"]["mute_in_background"])
	}
}

func TestOpenQuickLinkRejectsUnknown(t *testing.T) {
	s := &Svc{}
	if err := s.OpenQuickLink("evil"); err == nil {
		t.Fatalf("expected error for unknown quick link id")
	}
}
