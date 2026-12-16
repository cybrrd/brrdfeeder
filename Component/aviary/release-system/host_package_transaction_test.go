// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
package main

import (
	"errors"
	"os"
	"testing"
	"time"
)

type fixtureDeb struct {
	state, fault             string
	installs, purges, checks int
}

func (d *fixtureDeb) fail(point string) error {
	if point == d.fault {
		return errors.New(point)
	}
	return nil
}
func (d *fixtureDeb) preflight(hostPackageManifest) error { return d.fail("preflight") }
func (d *fixtureDeb) install(string) error {
	d.installs++
	d.state = "installed"
	if d.fault == "partial" {
		d.state = "partial"
	}
	return d.fail("install")
}
func (d *fixtureDeb) status(hostPackageManifest) (string, error) { return d.state, d.fail("unknown") }
func (d *fixtureDeb) verify(hostPackageManifest) error           { d.checks++; return d.fail("health") }
func (d *fixtureDeb) purge(hostPackageManifest) error {
	d.purges++
	if err := d.fail("purge"); err != nil {
		return err
	}
	d.state = "absent"
	return nil
}
func (d *fixtureDeb) clean(hostPackageManifest) error { return d.fail("residue") }

func prepared(t *testing.T) (*Updater, *packageHistory, string) {
	t.Helper()
	f := proofPackage(t)
	path, err := f.prepare()
	if err != nil {
		t.Fatal(err)
	}
	return f.u, historyForTest(t, f.u), path
}

func historyForTest(t *testing.T, u *Updater) *packageHistory {
	t.Helper()
	h, err := u.readPackageHistory()
	if err != nil {
		t.Fatal(err)
	}
	return h
}

func TestHostPackageTransaction(t *testing.T) {
	for _, fault := range []string{"normal", "preflight", "install", "partial", "unknown", "health", "purge", "residue", "rewrite", "journal", "deadline"} {
		t.Run(fault, func(t *testing.T) {
			u, h, path := prepared(t)
			db := &fixtureDeb{state: "absent", fault: fault}
			if fault == "rewrite" {
				if err := os.WriteFile(path, []byte("wrong"), 0600); err != nil {
					t.Fatal(err)
				}
			}
			if fault == "journal" {
				u.write = func(string, []byte, os.FileMode) error { return errors.New("disk full") }
			}
			if fault == "deadline" {
				d := systemDeb{deadline: time.Now()}
				if d.install(path) == nil || d.purge(*h.Highest) == nil {
					t.Fatal("expired budget accepted")
				}
				return
			}
			err := u.installPackage(h, db, path, "arm64", "8")
			h = historyForTest(t, u)
			if (err == nil) != (fault == "normal") {
				t.Fatal("unexpected transaction result", err)
			}
			if fault != "normal" && h.Proof != nil {
				t.Fatal("failure earned a proof")
			}
			switch fault {
			case "normal":
				if db.checks != 1 || db.installs != 1 || db.purges != 1 || db.state != "absent" || h.Phase != "proved" || h.Proof == nil {
					t.Fatal("incomplete inert proof")
				}
				if u.installPackage(h, db, path, "arm64", "8") == nil || db.installs != 1 {
					t.Fatal("attempt repeated")
				}
			case "journal", "preflight", "rewrite":
				if db.installs != 0 || h.Phase != "seen" {
					t.Fatal("mutated before admission")
				}
			case "unknown":
				if db.purges != 0 || h.Phase != "reverting" {
					t.Fatal("unidentified package purge")
				}
			case "purge":
				for range 3 {
					if u.reconcilePackage(historyForTest(t, u), db) == nil {
						t.Fatal("failed purge accepted")
					}
				}
				if db.purges != 2 {
					t.Fatal("purge budget", db.purges)
				}
			case "residue":
				if h.Phase != "proof-purge" {
					t.Fatal("dirty rollback reported clean")
				}
			default:
				if db.state != "absent" || db.purges != 1 || h.Phase != "rolled-back" || h.Attempts != 1 {
					t.Fatal("failed install not quarantined")
				}
			}
		})
	}
}

func TestHostPackageRestart(t *testing.T) {
	for _, point := range []string{"installing", "after-install", "proof-purge", "before-purge", "after-purge", "proved"} {
		t.Run(point, func(t *testing.T) {
			u, h, path := prepared(t)
			db := &fixtureDeb{state: "absent"}
			u.checkpoint = func(p string) {
				if p == "package-"+point {
					panic(point)
				}
			}
			func() {
				defer func() {
					if recover() != point {
						t.Fatal("checkpoint not reached")
					}
				}()
				_ = u.installPackage(h, db, path, "arm64", "8")
			}()
			// Discard all in-memory updater state. Only the database and disk survive.
			next := newUpdater(u.cfg)
			next.keys = u.keys
			persisted := historyForTest(t, next)
			if point != "proved" {
				_ = next.reconcilePackage(persisted, db)
			}
			final := historyForTest(t, next)
			if db.installs > 1 || db.purges > 1 || db.state != "absent" || final.Attempts != 1 {
				t.Fatal("unbounded recovery")
			}
			if point == "installing" || point == "after-install" {
				if final.Phase != "rolled-back" || final.Proof != nil {
					t.Fatal("unobserved proof")
				}
			} else if final.Phase != "proved" || final.Proof == nil || db.purges != 1 {
				t.Fatal("incomplete rollback proof")
			}
		})
	}
}

type debQuery string

func (r debQuery) Run(string, ...string) ([]byte, error) { return []byte(r), nil }
func TestHostPackageDatabase(t *testing.T) {
	const base = "dpkg|1|arm64|installed|ok|install\n"
	const installed = "brrdhostutils|0.1.0|arm64|installed|ok|install\n"
	m := hostPackageManifest{Name: "brrdhostutils", Version: "0.1.0", Architecture: "arm64"}
	for _, tc := range []struct{ name, data, want string }{
		{"empty", "", ""}, {"missing", base, "absent"}, {"good", base + installed, "installed"},
		{"other", base + "brrdhostutils|2|arm64|installed|ok|install\n", ""},
		{"hold", base + "brrdhostutils|0.1.0|arm64|installed|ok|hold\n", ""},
		{"duplicate", base + installed + installed, ""},
		{"incomplete", base + "brrdhostutils|0.1.0|arm64|unpacked|ok|install\n", "partial"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			d := systemDeb{Runner: debQuery(tc.data)}
			got, err := d.status(m)
			if got != tc.want || (err == nil) != (tc.want != "") {
				t.Fatal(got, err)
			}
		})
	}
}

func TestHostPackageScriptPins(t *testing.T) {
	dir := t.TempDir()
	for _, inert := range []bool{true, false} {
		for _, name := range []string{"prerm", "postrm", "triggers", "config", "preinst", "postinst"} {
			p := dir + "/brrdhostutils." + name
			if err := os.WriteFile(p, []byte("wrong"), 0600); err != nil {
				t.Fatal(err)
			}
			if checkInstalledScripts(dir, inert) == nil {
				t.Fatal("script accepted", name)
			}
			if err := os.Remove(p); err != nil {
				t.Fatal(err)
			}
		}
	}
	if checkInstalledScripts(dir, true) != nil {
		t.Fatal("inert baseline refused")
	}
}

func TestHostPackageTick(t *testing.T) {
	f := proofPackage(t)
	u := f.u
	deadline := time.Now().Add(time.Minute)
	u.hostSwapped = true
	if err := u.afterHost(nil, "arm64", deadline); err != nil || len(f.requests) != 0 {
		t.Fatal("work on swap tick", err)
	}
	u.hostSwapped = false
	if err := u.afterHost(errors.New("switch failed"), "arm64", deadline); err == nil || len(f.requests) != 0 {
		t.Fatal("work after failure")
	}
	// An excluded general offer exercises the real post-clock path without
	// inspecting or mutating the test host.
	u.cfg.Ring = "general"
	f.m.Ring = u.cfg.Ring
	f.m.Audience = audienceFor(u.cfg.Ring)
	f.m.Version = "0.1.0"
	f.m.Build = 2
	f.m.Size = hostUtilsBytes
	f.m.InstalledSize = hostUtilsInstalledBytes
	f.m.SHA256 = hostUtilsSHA256
	f.m.Rollout = 0
	f.enroll(t)
	if err := u.afterHost(errClockUntrusted, "arm64", deadline); err != errClockUntrusted || len(f.requests) != 1 || historyForTest(t, u).Highest == nil {
		t.Fatal("clock defer suppressed package watermark", err)
	}
}
