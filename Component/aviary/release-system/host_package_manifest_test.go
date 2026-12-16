// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
package main

import (
	"crypto/ed25519"
	"crypto/rand"
	"encoding/hex"
	"encoding/json"
	"strings"
	"testing"
	"time"
)

func TestHostPackageManifest(t *testing.T) {
	pub, priv, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	keys := []ed25519.PublicKey{pub}
	m := hostPackageManifest{
		Schema: "cybrrd.host-package.v1", PackageOnly: true, Ring: "dev", Audience: "configured-ring:dev",
		Name: "brrdhostutils", Version: "0.1.0", Architecture: "arm64",
		SHA256: "6133aef934c97592a0621811c0fd3f8819082a8f7289ac033625fc253f8a2982",
		Size:   1896696, InstalledSize: 13707153, Build: 2, Sequence: 19, MinHelper: 8, MinEngine: 1001, MinConsole: 1002, Rollout: 100, Salt: "sample",
	}
	const vector = `["cybrrd.host-package.v1",true,"dev","configured-ring:dev","brrdhostutils","0.1.0","arm64","6133aef934c97592a0621811c0fd3f8819082a8f7289ac033625fc253f8a2982",1896696,13707153,2,19,8,1001,1002,100,"sample"]`
	if string(m.canonical()) != vector {
		t.Fatal("package canonical bytes changed")
	}
	sign := func(v hostPackageManifest) []byte {
		v.Signature = hex.EncodeToString(ed25519.Sign(priv, v.canonical()))
		b, e := json.Marshal(v)
		if e != nil {
			t.Fatal(e)
		}
		return b
	}
	raw := sign(m)
	general := m
	general.Ring = "general"
	general.Audience = "configured-ring:general"
	general.Rollout = 0
	inert := m
	inert.Version = "0.0.1"
	inert.SHA256 = strings.Repeat("a", 64)
	inert.Size = 512
	inert.InstalledSize = 1
	inert.Build = 1
	for _, offer := range []hostPackageManifest{m, inert, general} {
		got, e := verifyHostPackage(sign(offer), keys, offer.Ring)
		if e != nil || string(got.canonical()) != string(offer.canonical()) {
			t.Fatalf("valid offer refused or altered: %v", e)
		}
	}
	if _, e := verifyHost(raw, keys, time.Now()); e == nil {
		t.Fatal("updater accepted package domain")
	}
	if _, e := verifyRelease(raw, keys, time.Now()); e == nil {
		t.Fatal("workload accepted package domain")
	}
	if _, e := verifyHostPackage(raw, keys, "staging"); e == nil {
		t.Fatal("wrong local ring accepted")
	}
	if _, e := verifyHostPackage(raw, nil, "dev"); e == nil {
		t.Fatal("signature accepted without a key")
	}
	for name, edit := range map[string]func(*hostPackageManifest){
		"schema":          func(x *hostPackageManifest) { x.Schema = hostSchema },
		"boolean":         func(x *hostPackageManifest) { x.PackageOnly = false },
		"audience":        func(x *hostPackageManifest) { x.Audience = "configured-ring:general" },
		"architecture":    func(x *hostPackageManifest) { x.Architecture = "amd64" },
		"package":         func(x *hostPackageManifest) { x.Name = "other" },
		"version":         func(x *hostPackageManifest) { x.Version = "0.1.1" },
		"digest":          func(x *hostPackageManifest) { x.SHA256 = strings.Repeat("a", 64) },
		"size":            func(x *hostPackageManifest) { x.Size++ },
		"installedSize":   func(x *hostPackageManifest) { x.InstalledSize++ },
		"build":           func(x *hostPackageManifest) { x.Build = 0 },
		"sequence":        func(x *hostPackageManifest) { x.Sequence = 0 },
		"helperFloor":     func(x *hostPackageManifest) { x.MinHelper = 7 },
		"engineFloor":     func(x *hostPackageManifest) { x.MinEngine = 0 },
		"consoleFloor":    func(x *hostPackageManifest) { x.MinConsole = 0 },
		"salt":            func(x *hostPackageManifest) { x.Salt = "bad salt" },
		"rollout":         func(x *hostPackageManifest) { x.Rollout = 99 },
		"inertOutsideDev": func(x *hostPackageManifest) { *x = inert; x.Ring = "staging"; x.Audience = "configured-ring:staging" },
	} {
		t.Run(name, func(t *testing.T) {
			bad := m
			edit(&bad)
			if _, e := verifyHostPackage(sign(bad), keys, bad.Ring); e == nil {
				t.Fatal("invalid signed offer accepted")
			}
		})
	}
	zero := string(sign(general))
	replace := func(old, new string) string {
		if strings.Count(zero, old) != 1 {
			t.Fatalf("fixture drift: %s", old)
		}
		return strings.Replace(zero, old, new, 1)
	}
	for name, bad := range map[string]string{
		"missing":   replace(`"rollout_pct":0,`, ""),
		"null":      replace(`"rollout_pct":0`, `"rollout_pct":null`),
		"case":      replace(`"rollout_pct"`, `"Rollout_Pct"`),
		"duplicate": replace(`"rollout_pct":0`, `"rollout_pct":99,"rollout_pct":0`),
		"unknown":   replace(`"rollout_pct":0`, `"rollout_pct":0,"url":"other"`),
		"tamper":    replace(`"sequence":19`, `"sequence":20`),
		"wrongType": replace(`"sequence":19`, `"sequence":"19"`),
		"overflow":  replace(`"sequence":19`, `"sequence":18446744073709551616`),
		"trailing":  zero + "{}",
		"oversize":  zero + strings.Repeat(" ", maxDocument),
	} {
		t.Run(name, func(t *testing.T) {
			if _, e := verifyHostPackage([]byte(bad), keys, "general"); e == nil {
				t.Fatal("altered package offer accepted")
			}
		})
	}
}
