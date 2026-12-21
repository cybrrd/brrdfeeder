// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
package main

import (
	"bytes"
	"encoding/json"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"regexp"
	"sort"
	"strconv"
	"strings"
	"syscall"
	"time"
)

// Only decoder output is displayed in full. Keep the node, heartbeat and
// operational credentials outside that boundary. RawMessage preserves exact
// integer and decimal tokens when a new decoder adds fields.
type activityReport struct {
	Sampled *uint64 `json:"sampled_boottime_secs"`
	Hour    *uint64 `json:"detections_last_hour"`
	Today   *uint64 `json:"aircraft_today"`
	Recent  []struct {
		Sequence uint64          `json:"sequence"`
		Heard    int64           `json:"heard_ms"`
		First    int64           `json:"first_ms"`
		Last     int64           `json:"last_ms"`
		Data     json.RawMessage `json:"data"`
	} `json:"recent"`
}

type observation struct {
	Sequence                                       uint64
	ID, Radio, Signal, Heard, First, Last, Decoded string
}

type activityView struct {
	Hour, Today string
	Known       bool
	Rows        []observation
}

func (s status) activityView() activityView {
	unknown := activityView{Hour: "Unknown", Today: "Unknown"}
	a := s.Activity
	if a == nil || a.Recent == nil || len(a.Recent) > 32 || a.Hour == nil {
		return unknown
	}
	v := activityView{Known: true, Hour: strconv.FormatUint(*a.Hour, 10), Today: "Unknown"}
	if a.Today != nil {
		v.Today = strconv.FormatUint(*a.Today, 10)
	}
	for _, r := range a.Recent {
		var d struct {
			ID        string `json:"drone_id"`
			Transport string `json:"transport"`
			RSSI      *int   `json:"signal_rssi_dbm"`
		}
		if r.Sequence == 0 || r.Heard <= 0 || r.First <= 0 || r.Last <= 0 || json.Unmarshal(r.Data, &d) != nil || d.RSSI == nil {
			return unknown
		}
		var pretty bytes.Buffer
		if json.Indent(&pretty, r.Data, "", "  ") != nil {
			return unknown
		}
		radio := "Unknown"
		switch d.Transport {
		case "wifi_beacon":
			radio = "Wi-Fi beacon"
		case "wifi_nan":
			radio = "Wi-Fi NAN"
		case "bt4_legacy":
			radio = "Bluetooth 4"
		case "bt5_long_range":
			radio = "Bluetooth 5 · Long range"
		}
		if d.ID == "" || d.ID == "UNKNOWN" {
			d.ID = "Unidentified"
		}
		stamp := func(ms int64) string { return time.UnixMilli(ms).UTC().Format("02 Jan 15:04:05.000") }
		v.Rows = append(v.Rows, observation{
			Sequence: r.Sequence, ID: sanitize(d.ID), Radio: radio,
			Signal: fmt.Sprintf("%d dBm", *d.RSSI),
			Heard:  stamp(r.Heard), First: stamp(r.First), Last: stamp(r.Last),
			Decoded: pretty.String(),
		})
	}
	sort.SliceStable(v.Rows, func(i, j int) bool { return v.Rows[i].Sequence > v.Rows[j].Sequence })
	return v
}

// A local sensor can operate without GPS time discipline. Check its same-host
// elapsed time as well as the usual wall-time budget before accepting a report.
func (s status) recentLocalSample() bool {
	if s.Links.NATS != "disabled" || s.Activity == nil || s.Activity.Sampled == nil {
		return false
	}
	raw, err := os.ReadFile("/proc/uptime")
	if err != nil {
		return false
	}
	first, _, ok := strings.Cut(string(raw), ".")
	now, err := strconv.ParseUint(first, 10, 64)
	return ok && err == nil && now >= *s.Activity.Sampled && now-*s.Activity.Sampled <= 3*s.Interval
}

var releaseNumber = regexp.MustCompile(`^(0|[1-9][0-9]{0,8})\.(0|[1-9][0-9]{0,8})\.(0|[1-9][0-9]{0,8})$`)

func updateState(path string, now time.Time, running, channel string) (string, string) {
	if channel != "latest" && channel != "stable" {
		channel = "Unknown"
	}
	f, err := os.OpenFile(filepath.Join(filepath.Dir(path), "update.json"), os.O_RDONLY|syscall.O_NOFOLLOW|syscall.O_NONBLOCK, 0)
	if err != nil {
		return channel, "Unknown"
	}
	defer f.Close()
	info, err := f.Stat()
	if err != nil || !info.Mode().IsRegular() || info.Size() > 4096 {
		return channel, "Unknown"
	}
	raw, err := io.ReadAll(io.LimitReader(f, 4097))
	var check struct {
		Channel, Available string
		Checked            int64
	}
	if err != nil || len(raw) > 4096 || json.Unmarshal(raw, &check) != nil || (check.Channel != "latest" && check.Channel != "stable") {
		return channel, "Unknown"
	}
	// The configured channel may have changed without an engine restart.
	age := now.Sub(time.Unix(check.Checked, 0))
	if age < 0 || age > 36*time.Hour || !releaseNumber.MatchString(check.Available) || !releaseNumber.MatchString(running) {
		return check.Channel, "Unknown"
	}
	current := strings.Split(running, ".")
	for i, n := range strings.Split(check.Available, ".") {
		a, _ := strconv.Atoi(n)
		b, _ := strconv.Atoi(current[i])
		if a > b {
			return check.Channel, "Pending · " + check.Available
		}
		if a < b {
			break
		}
	}
	return check.Channel, "Up to date"
}

func (v *view) localDetails(path string, now time.Time) {
	v.Activity = v.Status.activityView()
	v.Channel, v.Update, v.Uptime = "Unknown", "Unknown", "Unknown"
	if !v.Live {
		return
	}
	h := v.Status.Heartbeat
	v.Channel, v.Update = updateState(path, now, h.ProductVersion, h.Channel)
	if h.Uptime != nil {
		sec := *h.Uptime
		v.Uptime = fmt.Sprintf("%dh %dm %ds", sec/3600, sec/60%60, sec%60)
	}
}
