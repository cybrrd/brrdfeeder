// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
package main

import (
	"bytes"
	"crypto/ed25519"
	"encoding/hex"
	"encoding/json"
	"errors"
	"strings"
)

const (
	hostPackageSchema = "cybrrd.host-package.v1"
	// The only permitted maintainer scripts are those of the reviewed arm64 package.
	hostUtilsSHA256         = "6133aef934c97592a0621811c0fd3f8819082a8f7289ac033625fc253f8a2982"
	hostUtilsBytes          = 1896696
	hostUtilsInstalledBytes = 13707153
)

type hostPackageManifest struct {
	Schema        string `json:"schema"`
	PackageOnly   bool   `json:"package_only"`
	Ring          string `json:"ring"`
	Audience      string `json:"audience"`
	Name          string `json:"name"`
	Version       string `json:"version"`
	Architecture  string `json:"architecture"`
	SHA256        string `json:"sha256"`
	Size          uint64 `json:"size"`
	InstalledSize uint64 `json:"installed_size"`
	Build         uint64 `json:"build_seq"`
	Sequence      uint64 `json:"sequence"`
	MinHelper     uint64 `json:"min_helper_build"`
	MinEngine     uint64 `json:"min_engine_build"`
	MinConsole    uint64 `json:"min_console_build"`
	Rollout       uint32 `json:"rollout_pct"`
	Salt          string `json:"salt"`
	Signature     string `json:"sig"`
}

func (m hostPackageManifest) canonical() []byte {
	b, _ := json.Marshal([]any{
		m.Schema, m.PackageOnly, m.Ring, m.Audience, m.Name, m.Version, m.Architecture, m.SHA256,
		m.Size, m.InstalledSize, m.Build, m.Sequence, m.MinHelper, m.MinEngine, m.MinConsole, m.Rollout, m.Salt,
	})
	return b
}

func (m hostPackageManifest) valid(ring string) error {
	if m.Schema != hostPackageSchema || !m.PackageOnly || m.Name != "brrdhostutils" || m.Architecture != "arm64" {
		return errors.New("unexpected host package domain or target")
	}
	if m.Ring != ring || audienceFor(ring) == "" || m.Audience != audienceFor(ring) || m.Rollout > 100 || (ring != "general" && m.Rollout != 100) || !tokenRE.MatchString(m.Salt) {
		return errors.New("invalid host package rollout")
	}
	if m.Build == 0 || m.Sequence == 0 || m.MinHelper < 8 || m.MinEngine == 0 || m.MinConsole == 0 {
		return errors.New("invalid host package build or sequence")
	}
	switch m.Version {
	case "0.0.1":
		// The inert proof is dev-only. The installer must separately inspect
		// the archive and refuse scripts, triggers and executable content.
		if ring != "dev" || !imageIDRE.MatchString(m.SHA256) || m.Size == 0 || m.Size > 1<<20 || m.InstalledSize == 0 || m.InstalledSize > 1<<20 {
			return errors.New("invalid inert host package")
		}
	case "0.1.0":
		if m.SHA256 != hostUtilsSHA256 || m.Size != hostUtilsBytes || m.InstalledSize != hostUtilsInstalledBytes {
			return errors.New("host utilities differ from reviewed package")
		}
	default:
		return errors.New("unsupported host package version")
	}
	return nil
}

// verifyHostPackage authenticates the offer only. Durable replay state,
// local build floors and cohort membership must be checked before install.
func verifyHostPackage(raw []byte, keys []ed25519.PublicKey, ring string) (hostPackageManifest, error) {
	var m hostPackageManifest
	var fields map[string]json.RawMessage
	if err := strictJSON(raw, &fields); err != nil {
		return m, err
	}
	// encoding/json accepts alternate case, and omitting or nulling a zero
	// rollout would otherwise preserve the canonical signature.
	required := [...]string{"schema", "package_only", "ring", "audience", "name", "version", "architecture", "sha256", "size", "installed_size", "build_seq", "sequence", "min_helper_build", "min_engine_build", "min_console_build", "rollout_pct", "salt", "sig"}
	if len(fields) != len(required) {
		return m, errors.New("unexpected host package fields")
	}
	for _, name := range required {
		if value, ok := fields[name]; !ok || bytes.Equal(value, []byte("null")) {
			return m, errors.New("missing or null host package field")
		}
	}
	if err := json.Unmarshal(raw, &m); err != nil {
		return hostPackageManifest{}, err
	}
	if err := m.valid(ring); err != nil {
		return hostPackageManifest{}, err
	}
	sig, err := hex.DecodeString(m.Signature)
	if err != nil || len(sig) != ed25519.SignatureSize || strings.ToLower(m.Signature) != m.Signature {
		return hostPackageManifest{}, errors.New("invalid host package signature encoding")
	}
	msg := m.canonical()
	for _, key := range keys {
		if len(key) == ed25519.PublicKeySize && ed25519.Verify(key, msg, sig) {
			return m, nil
		}
	}
	return hostPackageManifest{}, errors.New("host package signature refused")
}
