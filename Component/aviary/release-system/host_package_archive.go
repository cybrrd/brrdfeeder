// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
package main

import (
	"archive/tar"
	"bytes"
	"errors"
	"io"
	"strings"
)

// The real archive, including all maintainer scripts and payload members,
// is byte-pinned in the executable. The dev proof additionally has to be
// data-only, even with a valid signature and a locally provisioned pin.
func (u *Updater) inspectPackage(m hostPackageManifest, path string) error {
	raw, err := readBounded(path, int64(m.Size))
	if err != nil || uint64(len(raw)) != m.Size || contentHash(raw) != m.SHA256 {
		return errors.New("staged package changed")
	}
	if m.Version == "0.1.0" && m.SHA256 == hostUtilsSHA256 {
		return nil
	}
	if m.Version != "0.0.1" || m.Ring != "dev" {
		return errors.New("unknown package archive")
	}
	for _, arg := range []string{"--ctrl-tarfile", "--fsys-tarfile"} {
		b, err := u.run.Run("dpkg-deb", arg, path)
		if err != nil {
			return err
		}
		if err = inspectInertTar(b, arg == "--ctrl-tarfile", m.InstalledSize); err != nil {
			return err
		}
	}
	return nil
}

func inspectInertTar(raw []byte, control bool, size uint64) error {
	bad := errors.New("unsafe inert package member")
	r := bytes.NewReader(raw)
	archive := tar.NewReader(r)
	seen := map[string]bool{}
	files := 0
	for {
		h, e := archive.Next()
		if e == io.EOF {
			break
		}
		if e != nil || h.Uid != 0 || h.Gid != 0 || h.Linkname != "" || len(h.PAXRecords) != 0 || len(h.Xattrs) != 0 || seen[h.Name] {
			return bad
		}
		seen[h.Name] = true
		if h.Typeflag == tar.TypeDir && h.Mode == 0755 && h.Size == 0 {
			if h.Name == "./" || !control && (h.Name == "./usr/" || h.Name == "./usr/share/" || h.Name == "./usr/share/brrdhostutils/") {
				continue
			}
			return bad
		}
		if h.Typeflag != tar.TypeReg || h.Mode != 0644 || h.Size <= 0 {
			return bad
		}
		files++
		if !control {
			if h.Name != "./usr/share/brrdhostutils/proof.txt" || uint64(h.Size) != size {
				return bad
			}
			continue
		}
		if h.Name != "./control" || h.Size > 4096 {
			return bad
		}
		b, err := io.ReadAll(archive)
		if err != nil {
			return bad
		}
		fields := map[string]string{}
		for _, line := range strings.Split(strings.TrimSuffix(string(b), "\n"), "\n") {
			key, value, ok := strings.Cut(line, ": ")
			if !ok || value == "" || fields[key] != "" || strings.ContainsAny(value, "\r\x00") {
				return bad
			}
			switch key {
			case "Package", "Version", "Architecture", "Maintainer", "Description", "Section", "Priority", "Installed-Size":
			default:
				return bad
			}
			fields[key] = value
		}
		if fields["Package"] != "brrdhostutils" || fields["Version"] != "0.0.1" || fields["Architecture"] != "arm64" || fields["Maintainer"] == "" || fields["Description"] == "" {
			return bad
		}
	}
	if files != 1 || len(bytes.Trim(raw[len(raw)-r.Len():], "\x00")) != 0 {
		return bad
	}
	return nil
}
