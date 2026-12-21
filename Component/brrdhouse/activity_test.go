// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
package main

import (
	"bytes"
	"encoding/json"
	"html"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func activityFixture(t *testing.T, path string, age time.Duration, rows []any) {
	t.Helper()
	fixture(t, path, age, 30, false)
	b, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	var doc map[string]any
	if err := json.Unmarshal(b, &doc); err != nil {
		t.Fatal(err)
	}
	hb := doc["heartbeat"].(map[string]any)
	hb["product_version"] = "0.95.1"
	hb["channel"] = "latest"
	hb["uptime_seconds"] = 7261
	hb["os_clock_trusted"] = false
	doc["links"].(map[string]any)["nats_state"] = "disabled"
	delete(doc["inventory"].(map[string]any), "gps")
	uptime, err := os.ReadFile("/proc/uptime")
	if err != nil {
		t.Fatal(err)
	}
	doc["activity"] = map[string]any{"sampled_boottime_secs": json.Number(strings.Split(string(uptime), ".")[0]), "detections_last_hour": len(rows), "aircraft_today": len(rows), "recent": rows}
	writeReport(t, path, doc)
}

func writeReport(t *testing.T, path string, doc any) {
	t.Helper()
	var buf bytes.Buffer
	enc := json.NewEncoder(&buf)
	enc.SetEscapeHTML(false)
	err := enc.Encode(doc)
	if err != nil {
		t.Fatal(err)
	}
	if err = os.WriteFile(path, buf.Bytes(), 0644); err != nil {
		t.Fatal(err)
	}
}

func requireText(t *testing.T, body string, values ...string) {
	t.Helper()
	for _, s := range values {
		if !strings.Contains(body, s) {
			t.Errorf("missing page text %q", s)
		}
	}
}

func TestEmptyActivityLocalWithoutGPS(t *testing.T) {
	c, path := testConsole(t)
	activityFixture(t, path, time.Second, []any{})
	body := render(c, "/").Body.String()
	requireText(t, body, "Sensor activity", "No Remote ID detections yet", "Engine running", "GPS: None", "2h 1m 1s", "latest", "0.95.1", `data-count="hour">0<`, `data-count="today">0<`)
	if strings.Contains(body, "Put the GPS") {
		t.Fatal("optional GPS prompted for repair")
	}
}

func TestActivityNewestFirstAndComplete(t *testing.T) {
	c, path := testConsole(t)
	var rows []any
	for i, radio := range []string{"wifi_beacon", "wifi_nan", "bt4_legacy", "bt5_long_range"} {
		rows = append(rows, map[string]any{"sequence": i + 1, "heard_ms": proofNow.UnixMilli() - 4000 + int64(i)*1000, "first_ms": proofNow.UnixMilli() - 8000, "last_ms": proofNow.UnixMilli() - 1000, "data": map[string]any{
			"transport": radio, "drone_id": "TEST-" + radio, "signal_rssi_dbm": -48, "self_id": map[string]any{"description": "<script>unsafe</script>"}, "new_decoded_field": json.Number("9007199254740993"), "operator_id": "OPERATOR-101", "auth": map[string]any{"auth_type": 3},
		}})
	}
	activityFixture(t, path, time.Second, rows)
	for _, route := range []string{"/", "/status"} {
		body := render(c, route).Body.String()
		requireText(t, html.UnescapeString(body), "TEST-wifi_beacon", "Wi-Fi beacon", "Wi-Fi NAN", "Bluetooth 4", "Bluetooth 5", "-48 dBm", "11:59:52", "11:59:59", "OPERATOR-101", "auth_type", "new_decoded_field", "9007199254740993", "<script>unsafe</script>", `data-count="hour">4<`)
		if strings.Index(body, "TEST-bt5_long_range") > strings.Index(body, "TEST-wifi_beacon") || strings.Contains(body, "<script>unsafe") || strings.Contains(body, "PRIVATE_") {
			t.Fatal("ordering or disclosure regression")
		}
	}
}

func TestUnknownActivityIsNeverZero(t *testing.T) {
	c, path := testConsole(t)
	unknown := func() {
		body := render(c, "/").Body.String()
		requireText(t, body, `data-count="hour">Unknown<`, `data-count="today">Unknown<`)
		if strings.Contains(body, "No Remote ID detections yet") || strings.Contains(body, "OLD-ID") {
			t.Fatal("invented or stale activity")
		}
	}
	unknown()
	fixture(t, path, time.Second, 30, false)
	unknown()
	activityFixture(t, path, 2*time.Minute, []any{map[string]any{"sequence": 1, "heard_ms": 1, "first_ms": 1, "last_ms": 1, "data": map[string]any{"drone_id": "OLD-ID", "signal_rssi_dbm": -55}}})
	unknown()
	activityFixture(t, path, time.Second, nil)
	unknown()
}

func TestVerifiedUpdateCheckAndExpiry(t *testing.T) {
	c, path := testConsole(t)
	activityFixture(t, path, time.Second, []any{})
	for _, tc := range []struct {
		available string
		age       time.Duration
		want      string
	}{
		{"0.95.10", time.Minute, "Pending · 0.95.10"},
		{"0.95.1", time.Minute, "Up to date"},
		{"0.95.0", time.Minute, "Up to date"},
		{"0.95.10", 48 * time.Hour, "Unknown"},
		{"", time.Minute, "Unknown"},
	} {
		writeReport(t, filepath.Join(filepath.Dir(path), "update.json"), map[string]any{"channel": "stable", "available": tc.available, "checked": proofNow.Add(-tc.age).Unix()})
		body := render(c, "/").Body.String()
		requireText(t, body, `data-update>`+tc.want+`<`, "stable")
	}
}

func TestLocalClockRequiresRecentSample(t *testing.T) {
	c, path := testConsole(t)
	activityFixture(t, path, time.Second, []any{})
	b, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	var doc map[string]any
	if err = json.Unmarshal(b, &doc); err != nil {
		t.Fatal(err)
	}
	a := doc["activity"].(map[string]any)
	for _, sample := range []any{nil, a["sampled_boottime_secs"].(float64) + 3600} {
		a["sampled_boottime_secs"] = sample
		writeReport(t, path, doc)
		body := render(c, "/").Body.String()
		requireText(t, body, `data-engine-state="offline"`, `data-count="hour">Unknown<`)
	}
}
