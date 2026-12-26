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
	out = updateIniValues(out, map[string]map[string]string{
		"UI": {
			"minimap_geometry_alpha":    "0.55",
			"minimap_walkability_alpha": "0.55",
		},
	})
	m = parseIniMap(out)
	if m["UI"]["minimap_geometry_alpha"] != "0.55" || m["UI"]["minimap_walkability_alpha"] != "0.55" {
		t.Fatalf("unexpected default minimap values: %#v", m["UI"])
	}
}

func TestMapClearDetectedFromWalkability(t *testing.T) {
	cases := []struct {
		geo, walk string
		want      bool
	}{
		{"0.15", "1", true},
		{"0.16", "1", true},
		{"1", "1", true},
		{"0.55", "0.55", false},
		{"1", "0.15", false},
	}
	for _, c := range cases {
		raw := "[UI]\nminimap_geometry_alpha=" + c.geo + "\nminimap_walkability_alpha=" + c.walk + "\n"
		got := mapClearFromIni(parseIniMap(raw))
		if got != c.want {
			t.Fatalf("geometry %s walkability %s: got %v want %v", c.geo, c.walk, got, c.want)
		}
	}
}

func TestParseAlphaValue(t *testing.T) {
	cases := []struct {
		in   string
		want string
		ok   bool
	}{
		{"1", "1", true},
		{"1.0", "1", true},
		{" 0.15 ", "0.15", true},
		{"0", "0", true},
		{"0.55", "0.55", true},
		{"", "", false},
		{"-0.1", "", false},
		{"1.01", "", false},
		{"abc", "", false},
		{"NaN", "", false},
		{"Inf", "", false},
	}
	for _, tc := range cases {
		got, err := parseAlphaValue(tc.in)
		if tc.ok && (err != nil || got != tc.want) {
			t.Fatalf("parseAlphaValue(%q) = (%q, %v), want (%q, nil)", tc.in, got, err, tc.want)
		}
		if !tc.ok && err == nil {
			t.Fatalf("parseAlphaValue(%q) expected error, got %q", tc.in, got)
		}
	}
}

func TestQolEnhancedIniUpdate(t *testing.T) {
	raw := "[DISPLAY]\ntriple_buffering=true\n[SOUND]\nmute_in_background=false\n[UI]\nshow_player_mini_life_bar=false\nshow_life_levels=false\nalways_show_sockets=false\nshow_aura_icons=false\n"
	out := updateIniValues(raw, map[string]map[string]string{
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
	if m["DISPLAY"]["triple_buffering"] != "true" {
		t.Fatalf("DISPLAY.triple_buffering = %q, want true (untouched)", m["DISPLAY"]["triple_buffering"])
	}
	for _, k := range []string{"show_player_mini_life_bar", "show_life_levels", "always_show_sockets", "show_aura_icons"} {
		if m["UI"][k] != "true" {
			t.Fatalf("UI.%s = %q, want true", k, m["UI"][k])
		}
	}
	if m["SOUND"]["mute_in_background"] != "true" {
		t.Fatalf("SOUND.mute_in_background = %q, want true", m["SOUND"]["mute_in_background"])
	}
	if _, ok := iniToggleAllowlist["bad_key"]; ok {
		t.Fatalf("unexpected allowlist hit for bad_key")
	}
	if len(iniToggleAllowlist) != 6 {
		t.Fatalf("expected 6 toggle items, got %d", len(iniToggleAllowlist))
	}
}

func TestM4PerfPresetIniUpdate(t *testing.T) {
	updates, label, err := iniPresetUpdates("m4perf")
	if err != nil {
		t.Fatalf("m4perf preset error: %v", err)
	}
	if label == "" {
		t.Fatalf("m4perf label empty")
	}
	raw := "[DISPLAY]\nresolution_width=3840\ntexture_filtering=4\nshadow_type=High\n[SOUND]\nchannel_count=high\nreverb_enabled2=true\n[UI]\nreduce_user_interface_animations=false\n[GENERAL]\nengine_multithreading_mode=disabled\n"
	m := parseIniMap(updateIniValues(raw, updates))
	want := map[string]map[string]string{
		"DISPLAY": {
			"resolution_width": "1920", "resolution_height": "1080",
			"upscale": "MetalFX", "upscale_quality": "Quality",
			"screenspace_effects": "0", "screenspace_effects_resolution": "0",
			"texture_filtering": "8", "texture_quality": "TextureQualityMedium",
			"shadow_type": "Low", "global_illumination_detail": "0",
			"light_quality": "0", "water_detail": "0",
			"use_dynamic_particle_culling2": "true",
			"use_dynamic_resolution":        "true", "dynamic_resolution_fps": "60",
			"framerate_limit": "60", "framerate_limit_enabled": "true",
			"background_framerate_limit": "30", "background_framerate_limit_enabled": "true",
			"screen_shake_v2": "false", "camera_zrotation": "false",
			"bloom_strength": "0.25", "triple_buffering": "true",
		},
		"SOUND": {"channel_count": "low", "reverb_enabled2": "false", "mute_in_background": "true"},
		"UI": {
			"reduce_user_interface_animations": "true",
			"hide_all_filtered_ground_items":   "true",
			"mouse_cursor_size":                "1.5",
			"default_mouse_cursor":             "ContrastPinkArmour",
			"pulse_player_life_when_low":       "true",
			"show_clock":                       "true",
		},
		"GENERAL": {"engine_multithreading_mode": "enabled"},
	}
	for sec, kv := range want {
		for k, v := range kv {
			if m[sec][k] != v {
				t.Fatalf("%s.%s = %q, want %q", sec, k, m[sec][k], v)
			}
		}
	}
	if _, _, err := iniPresetUpdates("nope"); err == nil {
		t.Fatalf("expected error for unknown preset")
	}
}

func TestOpenQuickLinkRejectsUnknown(t *testing.T) {
	s := &Svc{}
	if err := s.OpenQuickLink("evil"); err == nil {
		t.Fatalf("expected error for unknown quick link id")
	}
}

func TestParseNSReleaseAndUpdate(t *testing.T) {
	tag, date, err := parseNSRelease([]byte(`{"tag_name":"v1.0.3","published_at":"2026-12-23T10:00:00Z"}`))
	if err != nil || tag != "v1.0.3" || date != "2026-12-23" {
		t.Fatalf("parse = %q %q %v", tag, date, err)
	}
	if _, _, err := parseNSRelease([]byte(`{}`)); err == nil {
		t.Fatalf("expected error for missing tag")
	}
	if !nsVersionInfo(appConfig{NSFilterTag: "v1.0.2", NSRemoteTag: "v1.0.3"}).HasUpdate {
		t.Fatalf("expected hasUpdate")
	}
	if nsVersionInfo(appConfig{NSFilterTag: "v1.0.3", NSRemoteTag: "v1.0.3"}).HasUpdate {
		t.Fatalf("unexpected hasUpdate when equal")
	}
	if nsVersionInfo(appConfig{NSRemoteTag: "v1.0.3"}).HasUpdate {
		t.Fatalf("unexpected hasUpdate without local record")
	}
}
