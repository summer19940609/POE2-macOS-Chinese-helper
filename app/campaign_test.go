package main

import (
	"encoding/json"
	"testing"
)

func TestCampaignJSONAndRegex(t *testing.T) {
	var data struct {
		Source  string `json:"source"`
		License string `json:"license"`
		Acts    []struct {
			Act   int `json:"act"`
			Zones []struct {
				ID    string `json:"id"`
				ZH    string `json:"zh"`
				Steps []struct {
					ID   string `json:"id"`
					Text string `json:"text"`
				} `json:"steps"`
			} `json:"zones"`
		} `json:"acts"`
	}
	if err := json.Unmarshal([]byte(campaignJSON), &data); err != nil {
		t.Fatalf("campaign.json invalid: %v", err)
	}
	if len(data.Acts) != 6 {
		t.Fatalf("expected 6 acts, got %d", len(data.Acts))
	}
	seenSteps := map[string]bool{}
	for _, a := range data.Acts {
		if len(a.Zones) == 0 {
			t.Fatalf("act %d has no zones", a.Act)
		}
		for _, z := range a.Zones {
			if z.ID == "" || z.ZH == "" || len(z.Steps) == 0 {
				t.Fatalf("act %d invalid zone: %+v", a.Act, z)
			}
			for _, s := range z.Steps {
				if s.ID == "" || s.Text == "" {
					t.Fatalf("zone %s invalid step: %+v", z.ID, s)
				}
				if seenSteps[s.ID] {
					t.Fatalf("duplicate step id: %s", s.ID)
				}
				seenSteps[s.ID] = true
			}
		}
	}

	genLine := `2026/12/20 22:07:38 2479328696 8e5113 [DEBUG Client 89671] Generating level 34 area "G3_3" with seed 2065019891`
	if m := reGenArea.FindStringSubmatch(genLine); m == nil || m[2] != "34" || m[3] != "G3_3" {
		t.Fatalf("reGenArea failed: %v", m)
	}
	loadLine := `2026/12/20 22:07:40 2479330842 5ad73b26 [INFO Client 89671] [LOADING SCREEN] (丛林遗迹) Duration = 2.29569 seconds`
	if m := reLoadScreen.FindStringSubmatch(loadLine); m == nil || m[2] != "丛林遗迹" {
		t.Fatalf("reLoadScreen failed: %v", m)
	}
}
