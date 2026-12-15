// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
package main

import (
	"bytes"
	"encoding/json"
	"errors"
	"net/http"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"syscall"
)

// Enrollment is a separate, root-only provisioning act after proving first use.
// Never manufacture a baseline from missing files or an empty dpkg database.
// The signed offer is retained even for excluded nodes and failed downloads.
type packageHistory struct {
	Schema   int                  `json:"schema"`
	Node     string               `json:"node_id"`
	Ring     string               `json:"ring"`
	Inert    string               `json:"inert_sha256"`
	Highest  *hostPackageManifest `json:"highest"`
	Phase    string               `json:"phase"`
	Proof    *hostPackageManifest `json:"rollback_proof"`
	Purges   uint32               `json:"purges"`
	Attempts uint32               `json:"attempts"`
}

func (u *Updater) packagePath(name string) string {
	return filepath.Join(u.cfg.PrivateDir, "host-package-"+name)
}

func (u *Updater) readPackageHistory() (*packageHistory, error) {
	path := u.packagePath("state.json")
	info, err := os.Lstat(path)
	if err != nil {
		return nil, err
	}
	if !info.Mode().IsRegular() || info.Mode().Perm() != 0600 || info.Sys().(*syscall.Stat_t).Uid != uint32(os.Geteuid()) {
		return nil, errors.New("unsafe package history")
	}
	raw, err := readBounded(path, maxDocument)
	if err != nil {
		return nil, err
	}
	var h packageHistory
	if strictJSON(raw, &h) != nil || h.Schema != 1 || h.Node != u.cfg.Node || h.Ring != u.cfg.Ring || (h.Ring == "dev" && h.Inert == "") || (h.Inert != "" && (h.Ring != "dev" || !imageIDRE.MatchString(h.Inert))) {
		return nil, errors.New("invalid package history or enrollment")
	}
	// Reject omitted fields and partial records, including attempts reset by null.
	canonical, _ := json.Marshal(h)
	if !bytes.Equal(raw, canonical) {
		return nil, errors.New("noncanonical package history")
	}
	if h.Highest != nil {
		signed, _ := json.Marshal(h.Highest)
		if _, err = verifyHostPackage(signed, u.keys, h.Ring); err != nil {
			return nil, err
		}
		if h.Highest.Version == "0.0.1" && h.Inert != h.Highest.SHA256 {
			return nil, errors.New("inert history pin mismatch")
		}
	}
	if h.Proof != nil {
		b, _ := json.Marshal(h.Proof)
		if _, err = verifyHostPackage(b, u.keys, h.Ring); err != nil || h.Proof.Version != "0.0.1" || h.Proof.SHA256 != h.Inert || h.Highest == nil || h.Proof.Build > h.Highest.Build || h.Proof.Sequence > h.Highest.Sequence {
			return nil, errors.New("invalid rollback receipt")
		}
	}
	if h.Purges > 2 || (h.Purges > 0 && h.Attempts != 1) {
		return nil, errors.New("invalid package retry count")
	}
	switch h.Phase {
	case "installing", "reverting", "proof-purge", "proved", "rolled-back", "applied":
		if h.Highest != nil && h.Attempts == 1 {
			if (h.Phase == "proof-purge" || h.Phase == "proved") && h.Highest.Version != "0.0.1" || h.Phase == "proved" && h.Proof == nil || h.Phase == "applied" && h.Highest.Version != "0.1.0" {
				return nil, errors.New("wrong package transaction identity")
			}
			return &h, nil
		}
	case "enrolled":
		if h.Highest == nil && h.Attempts == 0 {
			return &h, nil
		}
	case "seen":
		if h.Highest != nil && h.Attempts == 0 {
			return &h, nil
		}
	}
	return nil, errors.New("inconsistent package journal")
}

func (u *Updater) savePackage(h *packageHistory) error {
	b, err := json.Marshal(h)
	if err != nil {
		return err
	}
	return u.writeFile(u.packagePath("state.json"), b, 0600)
}

func (u *Updater) rememberPackage(h *packageHistory, m hostPackageManifest) error {
	if m.Version == "0.0.1" && h.Inert != m.SHA256 {
		return errors.New("unapproved inert digest")
	}
	if p := h.Highest; p != nil {
		if m.Sequence < p.Sequence || (m.Sequence == p.Sequence && !bytes.Equal(m.canonical(), p.canonical())) || m.Build < p.Build ||
			(m.Build == p.Build && (m.SHA256 != p.SHA256 || m.Version != p.Version || m.Size != p.Size || m.InstalledSize != p.InstalledSize)) ||
			(m.Build > p.Build && m.Version <= p.Version) {
			return errors.New("package replay, equivocation or downgrade")
		}
		if m.Sequence == p.Sequence {
			return nil
		}
		if m.Build == p.Build && (m.Salt != p.Salt || m.Rollout < p.Rollout || m.MinHelper < p.MinHelper || m.MinEngine < p.MinEngine || m.MinConsole < p.MinConsole) {
			return errors.New("package rollout or floor regression")
		}
	}
	if h.Highest == nil || m.Build > h.Highest.Build {
		h.Phase = "seen"
		h.Attempts = 0
		h.Purges = 0
	}
	h.Highest = &m
	return u.savePackage(h)
}

// Read the actual running image in each namespace. No expiry or dependency on
// status.json, which may be stale or explicitly report an untrusted clock.
func (u *Updater) packageFloors(m hostPackageManifest, arch, helper string) error {
	build, err := strconv.ParseUint(helper, 10, 64)
	if err != nil || build < m.MinHelper || arch != m.Architecture || u.state.Active != nil {
		return errors.New("package helper, architecture or workload gate")
	}
	for _, console := range []bool{false, true} {
		name, repo, label, minBuild := u.cfg.Container, repository, "com.macawi.brrdfeeder.build_seq", max(m.MinEngine, u.state.AppliedBuild)
		if console {
			name, repo, label, minBuild = "brrdhouse", consoleRepository, "com.macawi.brrdhouse.build_seq", max(m.MinConsole, u.cfg.ConsoleBuild, u.state.AppliedConsoleBuild)
		}
		b, err := u.componentRun(console, "podman", "inspect", "--type", "container", name)
		var running []struct {
			Image string
			State struct{ Running bool }
		}
		if err != nil || json.Unmarshal(b, &running) != nil || len(running) != 1 || !running[0].State.Running {
			return errors.New("package requires running components")
		}
		id := strings.TrimPrefix(running[0].Image, "sha256:")
		if !imageIDRE.MatchString(id) {
			return errors.New("invalid running component id")
		}
		b, err = u.componentRun(console, "podman", "image", "inspect", id)
		var images []struct {
			Image
			Labels map[string]string
		}
		if err != nil || json.Unmarshal(b, &images) != nil || len(images) != 1 {
			return errors.New("package component identity missing")
		}
		im := images[0]
		n, err := strconv.ParseUint(im.Labels[label], 10, 64)
		if err != nil || n < minBuild || strings.TrimPrefix(im.ID, "sha256:") != id || !digestRE.MatchString(im.Digest) || !contains(im.RepoDigests, repo+"@"+im.Digest) {
			return errors.New("package component identity or build refused")
		}
	}
	return nil
}

func (u *Updater) packageSpace(m hostPackageManifest) error {
	measure := u.space
	if measure == nil {
		measure = freeSpace
	}
	for _, path := range []string{u.cfg.PrivateDir, "/usr", "/var/lib/dpkg", "/var/lib", "/etc", "/tmp"} {
		size, inodes, err := measure(path)
		if err != nil || size < metadataReserve+2*(m.Size+m.InstalledSize) || inodes < 2*inodeReserve {
			return errors.New("insufficient package transaction space")
		}
	}
	return nil
}

// Caller holds the updater lock. The returned candidate is in an owner-only
// directory. Revalidate its bytes after staging and again before mutation.
func (u *Updater) preparePackage(h *packageHistory, arch, helper string) (string, error) {
	b, err := u.getReleaseBytes("package manifest", u.cfg.Ring+"/package.json", maxDocument)
	if err != nil {
		var status *hostHTTPError
		if errors.As(err, &status) && status.status == http.StatusNotFound {
			return "", nil
		}
		return "", err
	}
	m, err := verifyHostPackage(b, u.keys, u.cfg.Ring)
	if err != nil {
		return "", err
	}
	if m.Version == "0.1.0" && h.Inert != "" && h.Proof == nil {
		return "", errors.New("dev rollback proof required")
	}
	if err = u.rememberPackage(h, m); err != nil {
		return "", err
	}
	if h.Phase != "seen" || cohort(u.cfg.Node, m.Salt) >= m.Rollout {
		return "", nil
	}
	if err = u.packageFloors(m, arch, helper); err != nil {
		return "", err
	}
	if err = u.packageSpace(m); err != nil {
		return "", err
	}
	b, err = u.getReleaseBytes("package", "package/"+m.SHA256+"/linux-arm64/brrdhostutils.deb", int64(m.Size))
	if err != nil {
		return "", err
	}
	if uint64(len(b)) != m.Size || contentHash(b) != m.SHA256 {
		return "", errors.New("package byte identity refused")
	}
	path := u.packagePath("candidate.deb")
	if err = u.writeFile(path, b, 0600); err != nil {
		return "", err
	}
	if err = u.inspectPackage(m, path); err != nil {
		return "", err
	}
	return path, nil
}
