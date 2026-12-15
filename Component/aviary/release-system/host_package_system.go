// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
package main

import (
	"context"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"strings"
	"syscall"
	"time"
)

type debCommands struct{ deadline time.Time }

func (r debCommands) Run(bin string, args ...string) ([]byte, error) {
	timeout := 10 * time.Second
	if bin == "dpkg" {
		timeout = 60 * time.Second
	}
	ctx, cancel := context.WithTimeout(context.Background(), min(timeout, time.Until(r.deadline)))
	defer cancel()
	cmd := exec.CommandContext(ctx, bin, args...)
	cmd.Env = []string{"PATH=/usr/sbin:/usr/bin:/sbin:/bin", "LC_ALL=C", "DEBIAN_FRONTEND=noninteractive", "DPKG_FRONTEND_LOCKED=1"}
	cmd.SysProcAttr = &syscall.SysProcAttr{Setpgid: true}
	cmd.Cancel = func() error { return syscall.Kill(-cmd.Process.Pid, syscall.SIGKILL) }
	cmd.WaitDelay = time.Second
	out := &boundedOutput{cancel: cancel}
	cmd.Stdout = out
	if err := cmd.Run(); err != nil {
		return nil, fmt.Errorf("package %s failed: %w", bin, err)
	}
	if out.overflow {
		return nil, errOutputBound
	}
	return out.buf.Bytes(), nil
}

type systemDeb struct {
	Runner
	deadline time.Time
}

func withDebLock(deadline time.Time, fn func(*systemDeb) error) error {
	// Cooperate with apt. dpkg itself still takes the database lock.
	f, err := os.OpenFile("/var/lib/dpkg/lock-frontend", os.O_RDWR|os.O_CREATE|syscall.O_NOFOLLOW, 0600)
	if err != nil {
		return err
	}
	defer f.Close()
	if err = syscall.FcntlFlock(f.Fd(), syscall.F_SETLK, &syscall.Flock_t{Type: syscall.F_WRLCK}); err != nil {
		return err
	}
	return fn(&systemDeb{Runner: debCommands{deadline}, deadline: deadline})
}

func (d *systemDeb) status(m hostPackageManifest) (string, error) {
	// Enumerate rather than treating a query failure as proof of absence.
	b, err := d.Run("dpkg-query", "-W", "-f=${Package}|${Version}|${Architecture}|${db:Status-Status}|${db:Status-Eflag}|${db:Status-Want}\\n")
	if err != nil {
		return "", err
	}
	seenDpkg := false
	state := "absent"
	for _, line := range strings.Split(strings.TrimSuffix(string(b), "\n"), "\n") {
		fields := strings.Split(line, "|")
		if len(fields) != 6 {
			return "", errors.New("invalid package database response")
		}
		if fields[0] == "dpkg" && fields[3] == "installed" {
			seenDpkg = true
		}
		if fields[0] != m.Name {
			continue
		}
		if state != "absent" || fields[1] != m.Version || fields[2] != m.Architecture || fields[5] == "hold" {
			return "", errors.New("unrecognized or held package; refusing mutation")
		}
		state = "partial"
		if fields[3] == "installed" && fields[4] == "ok" && fields[5] == "install" {
			state = "installed"
		}
	}
	if !seenDpkg {
		return "", errors.New("package database unavailable")
	}
	return state, nil
}

const proofFile = "/usr/share/brrdhostutils/proof.txt"

// No pre-existing state may be destroyed by rollback. Check ownership even
// when a path is currently absent, and include parent directories in trigger
// checks for the inert proof. The reviewed service package may run triggers.
const packagePaths = `
import os,sys
from pathlib import Path
mode,version,*paths=sys.argv[1:]
targets=set(paths)
blocked=targets|{'/var/lib/brrd-hostd','/var/lib/.brrdhostutils-purge','/usr/share/brrdhostutils','/usr/share/doc/brrdhostutils','/etc/systemd/system/brrd-hostd.service','/run/systemd/system/brrd-hostd.service','/etc/systemd/system/brrd-hostd.service.d','/run/systemd/system/brrd-hostd.service.d','/etc/systemd/system/multi-user.target.wants/brrd-hostd.service'}
for name in blocked:
    try: os.lstat(name)
    except FileNotFoundError: pass
    else: sys.exit(1)
    if os.path.realpath(name)!=name: sys.exit(1)
if mode=='clean': sys.exit(0)
if any(Path('/var/lib/dpkg/info').glob('brrdhostutils.*')): sys.exit(1)
db=Path('/var/lib/dpkg')
lists=list((db/'info').glob('*.list'))
if not lists: sys.exit(1)
for file in lists+[db/'diversions',*(db/'alternatives').iterdir()]:
    if blocked.intersection(file.read_text(errors='replace').splitlines()): sys.exit(1)
if version=='0.0.1':
    for row in (db/'triggers/File').read_text().splitlines():
        trigger=row.split()[0].rstrip('/')
        if any(p==trigger or p.startswith(trigger+'/') for p in targets): sys.exit(1)
`

func (d *systemDeb) paths(m hostPackageManifest, mode string) error {
	args := []string{"-I", "-S", "-c", packagePaths, mode, m.Version, proofFile}
	for path := range reviewedFiles {
		args = append(args, path)
	}
	_, err := d.Run("/usr/bin/python3", args...)
	return err
}

func (d *systemDeb) preflight(m hostPackageManifest) error {
	state, err := d.status(m)
	if err != nil || state != "absent" {
		return errors.New("first install requires proven absence")
	}
	b, err := d.Run("dpkg", "--audit")
	if err != nil || len(b) != 0 {
		return errors.New("dpkg audit not clean")
	}
	if err = d.paths(m, "preflight"); err != nil {
		return errors.New("package path, ownership or trigger conflict")
	}
	if m.Version == "0.1.0" {
		if _, err = d.Run("runuser", "-u", "nobody", "--", "/usr/bin/python3", "-I", "-S", "-c", "import sqlite3,time; time.clock_gettime(time.CLOCK_BOOTTIME)"); err != nil {
			return errors.New("observer health reader unavailable")
		}
	}
	return nil
}
func (d *systemDeb) install(path string) error {
	if time.Until(d.deadline) < 130*time.Second {
		return errors.New("package install budget expired")
	}
	_, err := d.Run("dpkg", "--no-triggers", "--install", path)
	return err
}

// Recovery may run after another administrator has changed the database.
// A matching version alone cannot authorize executing arbitrary scripts.
func (d *systemDeb) purge(m hostPackageManifest) error {
	if time.Until(d.deadline) < 65*time.Second {
		return errors.New("package rollback deferred to next tick")
	}
	if err := checkInstalledScripts("/var/lib/dpkg/info", m.Version == "0.0.1"); err != nil {
		return err
	}
	_, err := d.Run("dpkg", "--no-triggers", "--purge", "brrdhostutils")
	return err
}
func (d *systemDeb) clean(m hostPackageManifest) error { return d.paths(m, "clean") }

const observePackage = `
import sqlite3,time
with open('/proc/sys/kernel/random/boot_id') as f: boot=f.read().strip()
db=sqlite3.connect('file:/var/lib/brrd-hostd/state.db?mode=ro',uri=True,timeout=1)
db.execute('pragma trusted_schema=off')
now=time.clock_gettime_ns(time.CLOCK_BOOTTIME)//1000000
rows=db.execute("""select c.covered_source from coverage c join history_window w
on c.writer_id=w.writer_id and c.boot_id=w.boot_id
where w.lifecycle='running' and w.replay_state='complete' and w.boot_id=?
and w.lease_until_ms>=? and c.coverage_state='observing'
and c.last_positive_ms<=? and c.deadline_ms>=? order by 1""",(boot,now,now,now)).fetchall()
if rows!=[('containers',),('engine',),('host',),('writer',)]: raise SystemExit(1)
print('fresh')
`

func (d *systemDeb) verify(m hostPackageManifest) error {
	if err := checkInstalledScripts("/var/lib/dpkg/info", m.Version == "0.0.1"); err != nil {
		return err
	}
	if m.Version == "0.0.1" {
		b, err := readBounded(proofFile, int64(m.InstalledSize))
		if err != nil || uint64(len(b)) != m.InstalledSize {
			return errors.New("proof file missing or truncated")
		}
		return nil
	}
	for path, pin := range reviewedFiles {
		b, err := readBounded(path, hostUtilsInstalledBytes)
		if err != nil || contentHash(b) != pin {
			return errors.New("installed package bytes differ")
		}
	}
	until := time.Now().Add(35 * time.Second)
	for time.Now().Before(until) && time.Until(d.deadline) > 75*time.Second {
		a, e := d.Run("systemctl", "is-active", "brrd-hostd.service")
		if e == nil && string(a) == "active\n" {
			b, err := d.Run("runuser", "-u", "nobody", "--", "/usr/bin/python3", "-I", "-S", "-c", observePackage)
			if err == nil && string(b) == "fresh\n" {
				return nil
			}
		}
		time.Sleep(time.Second)
	}
	return errors.New("package observer health unproven")
}

// Regular payload members of the byte-pinned 0.1.0 archive.
var reviewedFiles = map[string]string{
	"/usr/bin/brrd-config":                                  "930c588a6880df42c0a2197e769378ed7464b51ec6f51c2fb51992b5fa0eec3d",
	"/usr/bin/brrdctl":                                      "ab30836486adc89b4425bf6dbab0f9c7d13e623c22a21b5a1304d58eb0767874",
	"/usr/lib/systemd/system/brrd-hostd.service":            "1f7bc7b888e86378d2aa7118542d5c382bf053d57055414c10d1aee070868dfe",
	"/usr/libexec/brrd-hostd":                               "7a2172a7f17111b4cbc0b2c59cd3e7ed52d2de11a6355f7db958f5a311fdb53e",
	"/usr/share/brrdhostutils/catalogue/RBM-0003.json":      "45cdf7521b5a37ba8624b80172b7a706c4122974783ed75690d81f134a779568",
	"/usr/share/brrdhostutils/catalogue/RBM-0003.json.sig":  "b584772fe98bd7a821c29fecb9e6b864dab3a25eacb2458c6fd0f520dfa14f85",
	"/usr/share/brrdhostutils/catalogue/RBM-0008.json":      "f5a6f8077dd2374d3b65db8863a00652be203886387023af5a0aea4015c8251a",
	"/usr/share/brrdhostutils/catalogue/RBM-0008.json.sig":  "bd8d1984626e4fd0829d8a1b6a03753a3aeff6c829591e6d6e25c7cb86995a46",
	"/usr/share/brrdhostutils/catalogue/catalogue.json":     "c8453699eba981dfe403287df0a1511537d7ffcd80cac87dfd322d589c63c9f1",
	"/usr/share/brrdhostutils/catalogue/catalogue.json.sig": "ddfeda540ec6b0e9053669e7b99ae6c1fd27743792b5a9252a0a44608629dbb0",
	"/usr/share/doc/brrdhostutils/changelog.gz":             "b210bb11543f88f36d5da25df433141296d5e68ead2ab8606fd61897a33a6c43",
	"/usr/share/doc/brrdhostutils/copyright":                "f362123b4b1899f397d783c71d08a303fd76c99ac3ddb8eefb25a2ac597f6bc0",
}

var reviewedScripts = map[string]string{
	"postinst": "73610b4521d63dbddffa0eea5dab7c15b92f5db8c990cf026ec86fcd1920719b",
	"postrm":   "7727bd77ef09556cf9715e054ed2aca35b4387dc1d4f2b3e2cbe52a8caf8c494",
	"preinst":  "e243829704a3a35756ad175c0f2c84770f69116711ebc124d172ec5ccff872cf",
	"prerm":    "164559e0017185fdf0fbfc2473378fc290db3acf19e4ad52aaaaf98f90508e62",
}

func checkInstalledScripts(dir string, inert bool) error {
	for _, name := range []string{"preinst", "postinst", "prerm", "postrm", "triggers", "config"} {
		path := dir + "/brrdhostutils." + name
		raw, err := readBounded(path, 1<<16)
		if os.IsNotExist(err) {
			continue
		} // a partial unpack or purge may lack scripts
		if err != nil || inert || reviewedScripts[name] != contentHash(raw) {
			return errors.New("unexpected installed package script")
		}
	}
	return nil
}
