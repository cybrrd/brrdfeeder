// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
package main

import (
	"errors"
	"fmt"
	"os"
	"runtime"
	"time"
)

// Each admitted digest gets one install. Only a first install is supported:
// rollback restores absence. Never purge an unrecognized package.
type debBackend interface {
	preflight(hostPackageManifest) error
	install(string) error
	status(hostPackageManifest) (string, error)
	verify(hostPackageManifest) error
	purge(hostPackageManifest) error
	clean(hostPackageManifest) error
}

func (u *Updater) recordPackage(h *packageHistory, phase string) error {
	h.Phase = phase
	if err := u.savePackage(h); err != nil {
		return err
	}
	u.point("package-" + phase)
	return nil
}

func (u *Updater) revertPackage(h *packageHistory, d debBackend) error {
	m := *h.Highest
	status, err := d.status(m)
	if err != nil {
		return err
	}
	if status != "absent" {
		if h.Purges >= 2 {
			return errors.New("package purge budget exhausted; intervention required")
		}
		h.Purges++
		if err = u.savePackage(h); err != nil {
			return err
		}
		u.point("package-before-purge")
		if err = d.purge(m); err != nil {
			return err
		}
		u.point("package-after-purge")
		if status, err = d.status(m); err != nil || status != "absent" {
			return errors.New("package still present after rollback")
		}
	}
	if err = d.clean(m); err != nil {
		return err
	}
	if h.Phase == "proof-purge" {
		h.Proof = h.Highest
		return u.recordPackage(h, "proved")
	}
	if err = u.recordPackage(h, "rolled-back"); err != nil {
		return err
	}
	return errors.New("package rolled back; digest quarantined")
}

func (u *Updater) installPackage(h *packageHistory, d debBackend, path, arch, build string) error {
	if h.Phase != "seen" || h.Highest == nil || h.Attempts != 0 {
		return errors.New("package not installable")
	}
	m := *h.Highest
	if err := d.preflight(m); err != nil {
		return err
	}
	if err := u.packageFloors(m, arch, build); err != nil {
		return err
	}
	if err := u.packageSpace(m); err != nil {
		return err
	}
	if err := u.inspectPackage(m, path); err != nil {
		return err
	}
	h.Attempts++
	if err := u.recordPackage(h, "installing"); err != nil {
		return err
	}
	err := d.install(path)
	u.point("package-after-install")
	if err == nil {
		var state string
		if state, err = d.status(m); err == nil && state != "installed" {
			err = errors.New("incomplete package installation")
		}
	}
	if err == nil {
		err = d.verify(m)
	}
	if err == nil && m.Version == "0.1.0" {
		return u.recordPackage(h, "applied")
	}
	// Exercise rollback only after the inert install and its readback passed.
	// An interrupted or unsuccessful install can never earn a proof.
	phase := "reverting"
	if err == nil {
		phase = "proof-purge"
	}
	if e := u.recordPackage(h, phase); e != nil {
		return e
	}
	return errors.Join(err, u.revertPackage(h, d))
}

func (u *Updater) reconcilePackage(h *packageHistory, d debBackend) error {
	if h.Phase == "installing" {
		// A crash before the commit receipt means the outcome was not witnessed.
		if err := u.recordPackage(h, "reverting"); err != nil {
			return err
		}
	}
	if h.Phase != "reverting" && h.Phase != "proof-purge" {
		return errors.New("no package recovery pending")
	}
	return u.revertPackage(h, d)
}

func (u *Updater) recoverHostPackage() (bool, error) {
	h, err := u.readPackageHistory()
	if os.IsNotExist(err) {
		return false, nil
	}
	if err != nil {
		return true, err
	}
	if h.Phase != "installing" && h.Phase != "reverting" && h.Phase != "proof-purge" {
		return false, nil
	}
	return true, withDebLock(time.Now().Add(240*time.Second), func(d *systemDeb) error { return u.reconcilePackage(h, d) })
}

func (u *Updater) hostTick() error {
	deadline := time.Now().Add(260 * time.Second)
	u.hostSwapped = false
	hostErr := u.pollHost()
	return u.afterHost(hostErr, runtime.GOARCH, deadline)
}

func (u *Updater) afterHost(hostErr error, arch string, deadline time.Time) error {
	if u.hostSwapped || hostErr != nil && !onlyClockDefer(hostErr) || arch != "arm64" {
		return hostErr
	}
	h, err := u.readPackageHistory()
	if os.IsNotExist(err) {
		if _, e := os.Lstat(u.packagePath("candidate.deb")); !os.IsNotExist(e) {
			return errors.New("missing history for staged host package")
		}
		fmt.Fprintln(os.Stderr, "host-package: no enrollment or history; installation disabled")
		return hostErr
	}
	if err != nil {
		return err
	}
	if h.Phase == "rolled-back" {
		return errors.New("host package quarantined after rollback")
	}
	if h.Phase == "applied" {
		return hostErr
	}
	// All subprocesses in the package lane share a monotonic deadline. The two
	// HTTPS reads each already have a 30 second limit.
	previous := u.run
	defer func() { u.run = previous }()
	u.run = debCommands{deadline}
	path, err := u.preparePackage(h, arch, updaterBuild)
	if err != nil {
		return err
	}
	if path == "" {
		return hostErr
	}
	if time.Until(deadline) < 150*time.Second {
		return errors.New("insufficient tick budget for package transaction")
	}
	return withDebLock(deadline, func(d *systemDeb) error {
		return u.installPackage(h, d, path, arch, updaterBuild)
	})
}
