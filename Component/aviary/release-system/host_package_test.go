// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
package main

import (
	"archive/tar"
	"bytes"
	"crypto/ed25519"
	"encoding/hex"
	"encoding/json"
	"errors"
	"io"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
)

type proofFixture struct {
	u        *Updater
	key      ed25519.PrivateKey
	m        hostPackageManifest
	deb      []byte
	requests []string
}

func proofPackage(t *testing.T) *proofFixture {
	t.Helper()
	u, _, key := setup(t)
	u.cfg.Ring = "dev"
	u.space = func(string) (uint64, uint64, error) { return 1 << 30, 1024, nil }
	dir := t.TempDir()
	root := filepath.Join(dir, "root")
	control := "Package: brrdhostutils\nVersion: 0.0.1\nArchitecture: arm64\nMaintainer: Test <test@example.invalid>\nDescription: Proof\n"
	for file, data := range map[string]string{"DEBIAN/control": control, "usr/share/brrdhostutils/proof.txt": "proof\n"} {
		p := filepath.Join(root, file)
		if err := os.MkdirAll(filepath.Dir(p), 0755); err != nil {
			t.Fatal(err)
		}
		for d := filepath.Dir(p); d != dir; d = filepath.Dir(d) {
			if err := os.Chmod(d, 0755); err != nil {
				t.Fatal(err)
			}
		}
		if err := os.WriteFile(p, []byte(data), 0644); err != nil {
			t.Fatal(err)
		}
		if err := os.Chmod(p, 0644); err != nil {
			t.Fatal(err)
		}
	}
	path := filepath.Join(dir, "proof.deb")
	if out, err := exec.Command("dpkg-deb", "--build", "--root-owner-group", root, path).CombinedOutput(); err != nil {
		t.Fatal(err, string(out))
	}
	deb, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	m := hostPackageManifest{Schema: hostPackageSchema, PackageOnly: true, Ring: "dev", Audience: audienceFor("dev"), Name: "brrdhostutils", Version: "0.0.1", Architecture: "arm64", SHA256: contentHash(deb), Size: uint64(len(deb)), InstalledSize: 6, Build: 1, Sequence: 5, MinHelper: 8, MinEngine: 1, MinConsole: 1, Rollout: 100, Salt: "stable"}
	f := &proofFixture{u: u, key: key, m: m, deb: deb}
	u.run = gateRunner{Runner: u.run, after: func(bin string, args []string, b []byte, e error) ([]byte, error) {
		if bin == "dpkg-deb" {
			return commands{}.Run(bin, args...)
		}
		return b, e
	}}
	u.client.Transport = receiptTransport(func(r *http.Request) (*http.Response, error) {
		f.requests = append(f.requests, r.URL.Path)
		var b []byte
		switch r.URL.Path {
		case "/releases/v1/" + u.cfg.Ring + "/package.json":
			b, _ = json.Marshal(f.signed())
		case "/releases/v1/package/" + f.m.SHA256 + "/linux-arm64/brrdhostutils.deb":
			h, err := u.readPackageHistory()
			if err != nil || h.Highest == nil || *h.Highest != f.signed() {
				t.Fatal("download preceded durable seen", err)
			}
			b = f.deb
		default:
			t.Fatalf("unexpected path %q", r.URL.Path)
		}
		return &http.Response{StatusCode: 200, Body: io.NopCloser(bytes.NewReader(b))}, nil
	})
	f.enroll(t)
	return f
}

func (f *proofFixture) enroll(t *testing.T) {
	h := packageHistory{Schema: 1, Node: f.u.cfg.Node, Ring: f.u.cfg.Ring, Phase: "enrolled"}
	if h.Ring == "dev" {
		h.Inert = f.m.SHA256
	}
	if err := f.u.savePackage(&h); err != nil {
		t.Fatal(err)
	}
}

func (f *proofFixture) signed() hostPackageManifest {
	m := f.m
	m.Signature = hex.EncodeToString(ed25519.Sign(f.key, m.canonical()))
	return m
}

func (f *proofFixture) prepare() (string, error) {
	h, err := f.u.readPackageHistory()
	if err != nil {
		return "", err
	}
	return f.u.preparePackage(h, "arm64", "8")
}

func TestHostPackageProof(t *testing.T) {
	f := proofPackage(t)
	if err := os.Remove(f.u.cfg.StatusFile); err != nil {
		t.Fatal(err)
	}
	path, err := f.prepare()
	if err != nil || path == "" || len(f.requests) != 2 {
		t.Fatal("no-clock proof", path, err, f.requests)
	}
	if err = os.WriteFile(path, []byte("changed"), 0600); err != nil {
		t.Fatal(err)
	}
	if f.u.inspectPackage(f.signed(), path) == nil {
		t.Fatal("staging tamper accepted")
	}
	for name, change := range map[string]func(*proofFixture){
		"sequence":     func(f *proofFixture) { f.m.Sequence-- },
		"equivocation": func(f *proofFixture) { f.m.MinHelper++ },
		"relabel":      func(f *proofFixture) { f.m.Sequence++; f.m.Build++ },
		"pin":          func(f *proofFixture) { f.m.SHA256 = strings.Repeat("1", 64) },
		"salt":         func(f *proofFixture) { f.m.Sequence++; f.m.Salt = "other" },
		"helper":       func(f *proofFixture) { f.m.Sequence++; f.m.MinHelper++ },
		"engine":       func(f *proofFixture) { f.m.Sequence++; f.m.MinEngine++ },
		"console":      func(f *proofFixture) { f.m.Sequence++; f.m.MinConsole++ },
		"bytes":        func(f *proofFixture) { f.u.space = func(string) (uint64, uint64, error) { return 0, 1024, nil } },
		"inodes":       func(f *proofFixture) { f.u.space = func(string) (uint64, uint64, error) { return 1 << 30, 0, nil } },
		"unmeasured": func(f *proofFixture) {
			f.u.space = func(string) (uint64, uint64, error) { return 0, 0, errors.New("statfs") }
		},
		"same-length": func(f *proofFixture) { f.deb[0] ^= 1 },
		"short":       func(f *proofFixture) { f.deb = f.deb[1:] },
		"oversize":    func(f *proofFixture) { f.deb = append(f.deb, 0) },
		"history-loss": func(f *proofFixture) {
			if e := os.Remove(f.u.packagePath("state.json")); e != nil {
				t.Fatal(e)
			}
		},
		"history-corrupt": func(f *proofFixture) {
			if e := os.WriteFile(f.u.packagePath("state.json"), []byte("{}"), 0600); e != nil {
				t.Fatal(e)
			}
		},
		"history-node": func(f *proofFixture) { f.u.cfg.Node += "2" },
		"history-ring": func(f *proofFixture) { f.u.cfg.Ring = "general" },
		"active":       func(f *proofFixture) { f.u.state.Active = &Transaction{} },
	} {
		t.Run(name, func(t *testing.T) {
			f := proofPackage(t)
			if _, err := f.prepare(); err != nil {
				t.Fatal(err)
			}
			change(f)
			if path, err := f.prepare(); err == nil || path != "" {
				t.Fatal("unsafe offer admitted", path)
			}
		})
	}
}

func TestHostPackageExcluded(t *testing.T) {
	f := proofPackage(t)
	f.u.cfg.Ring = "general"
	f.m.Ring = "general"
	f.m.Audience = audienceFor("general")
	f.m.Version = "0.1.0"
	f.m.Build = 3
	f.m.Size = hostUtilsBytes
	f.m.InstalledSize = hostUtilsInstalledBytes
	f.m.SHA256 = hostUtilsSHA256
	f.m.Rollout = cohort(f.u.cfg.Node, f.m.Salt)
	f.enroll(t)
	if p, err := f.prepare(); err != nil || p != "" || len(f.requests) != 1 {
		t.Fatal("excluded cohort", err)
	}
	h, err := f.u.readPackageHistory()
	if err != nil || h.Highest == nil || h.Highest.Sequence != 5 {
		t.Fatal("missing excluded watermark", err)
	}
	f.m.Sequence++
	f.m.Build--
	if _, err = f.prepare(); err == nil {
		t.Fatal("lower build accepted after exclusion")
	}
	f.m.Build++
	f.m.Rollout = 100
	if err = f.u.rememberPackage(h, f.signed()); err != nil {
		t.Fatal("widening refused", err)
	}
	if err = f.u.packageFloors(f.m, "amd64", "8"); err == nil {
		t.Fatal("wrong architecture")
	}
}

func TestHostPackageInertMembers(t *testing.T) {
	for name, edit := range map[string]func(*tar.Header){
		"link":       func(h *tar.Header) { h.Typeflag = tar.TypeLink; h.Linkname = "/bin/sh"; h.Size = 0 },
		"symlink":    func(h *tar.Header) { h.Typeflag = tar.TypeSymlink; h.Linkname = "x"; h.Size = 0 },
		"executable": func(h *tar.Header) { h.Mode = 0755 },
		"setuid":     func(h *tar.Header) { h.Mode = 04644 },
		"capability": func(h *tar.Header) { h.Xattrs = map[string]string{"security.capability": "bad"} },
		"owner":      func(h *tar.Header) { h.Uid = 1 },
		"outside":    func(h *tar.Header) { h.Name = "./usr/share/brrdhostutils/../other" },
		"absolute":   func(h *tar.Header) { h.Name = "/usr/share/brrdhostutils/proof.txt" },
		"service":    func(h *tar.Header) { h.Name = "./usr/lib/systemd/system/x.service" },
		"fifo":       func(h *tar.Header) { h.Typeflag = tar.TypeFifo; h.Size = 0 },
		"device":     func(h *tar.Header) { h.Typeflag = tar.TypeChar; h.Size = 0 },
		"duplicate":  func(h *tar.Header) {},
	} {
		t.Run(name, func(t *testing.T) {
			var b bytes.Buffer
			w := tar.NewWriter(&b)
			h := &tar.Header{Name: "./usr/share/brrdhostutils/proof.txt", Typeflag: tar.TypeReg, Size: 1, Mode: 0644}
			edit(h)
			if name == "duplicate" {
				for range 2 {
					if err := w.WriteHeader(&tar.Header{Name: "./usr/", Typeflag: tar.TypeDir, Mode: 0755}); err != nil {
						t.Fatal(err)
					}
				}
			}
			if err := w.WriteHeader(h); err != nil {
				t.Fatal(err)
			}
			if h.Size > 0 {
				if _, err := w.Write([]byte("x")); err != nil {
					t.Fatal(err)
				}
			}

			if err := w.Close(); err != nil {
				t.Fatal(err)
			}
			if inspectInertTar(b.Bytes(), false, 1) == nil {
				t.Fatal("unsafe member accepted")
			}
		})
	}
}
