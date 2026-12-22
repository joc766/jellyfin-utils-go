package main

import (
	"context"
	"fmt"
	"log"
	"path"
	"strings"
	"time"
)

type fileCopyCheck struct {
	LocalName, RemoteName, LocalStamp, RemoteStamp string
	Checksum                                       string
	Verified                                       bool
	CheckedAt                                      int64
}

type uploadMatch struct {
	LocalName, RemoteName string
	Verified, Checking    bool
}

func (c *catalog) saveCopyCheck(ctx context.Context, p transferPlan, destination, localDir string, check fileCopyCheck) error {
	_, err := c.db.ExecContext(ctx, `INSERT INTO file_copy_checks
		(destination,local_dir,local_name,remote_name,local_revision,remote_revision,verified,checksum,checked)
		VALUES(?,?,?,?,?,?,?,?,?)
		ON CONFLICT(destination,local_dir,local_name,remote_name) DO UPDATE SET
		local_revision=excluded.local_revision,remote_revision=excluded.remote_revision,verified=excluded.verified,
		checksum=excluded.checksum,checked=excluded.checked`,
		remoteKey(p, destination), localDir, check.LocalName, check.RemoteName, check.LocalStamp, check.RemoteStamp,
		check.Verified, check.Checksum, time.Now().UnixMilli())
	return err
}

func (c *catalog) copyChecks(ctx context.Context, p transferPlan, destination, localDir string) ([]fileCopyCheck, error) {
	rows, err := c.db.QueryContext(ctx, `SELECT local_name,remote_name,local_revision,remote_revision,verified,checksum,checked
		FROM file_copy_checks WHERE destination=? AND local_dir=? ORDER BY local_name,remote_name`,
		remoteKey(p, destination), localDir)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var checks []fileCopyCheck
	for rows.Next() {
		var check fileCopyCheck
		if err := rows.Scan(&check.LocalName, &check.RemoteName, &check.LocalStamp, &check.RemoteStamp,
			&check.Verified, &check.Checksum, &check.CheckedAt); err != nil {
			return nil, err
		}
		checks = append(checks, check)
	}
	return checks, rows.Err()
}

func (c *catalog) uploadNames(ctx context.Context, p transferPlan, destination, localDir string, includeExact bool) ([]fileCopyCheck, error) {
	checks, err := c.copyChecks(ctx, p, destination, localDir)
	if err != nil {
		return nil, err
	}
	var names []fileCopyCheck
	seen := make(map[[2]string]bool)
	for _, check := range checks {
		if includeExact || check.LocalName != check.RemoteName {
			names = append(names, check)
			seen[[2]string{check.LocalName, check.RemoteName}] = true
		}
	}
	// Older jobs record the two names but not revisions. Treat them as
	// candidates until their current contents have been compared.
	prefix := p.Host + ":" + destination + "/"
	history, err := c.db.QueryContext(ctx, `SELECT json_extract(state,'$.Media.Input'),json_extract(state,'$.Media.Output')
		FROM jobs WHERE ended>0 AND json_extract(state,'$.Status')='completed' AND json_extract(state,'$.Media.Kind')='transfer'
		AND substr(json_extract(state,'$.Media.Output'),1,length(?))=? ORDER BY id DESC`, prefix, prefix)
	if err != nil {
		return nil, err
	}
	defer history.Close()
	for history.Next() {
		var name fileCopyCheck
		var output string
		if err := history.Scan(&name.LocalName, &output); err != nil {
			return nil, err
		}
		name.RemoteName = strings.TrimPrefix(output, prefix)
		key := [2]string{name.LocalName, name.RemoteName}
		if !seen[key] && name.LocalName != name.RemoteName &&
			validLibraryPath(localDir+"/"+name.LocalName, 4) && validLibraryPath(localDir+"/"+name.RemoteName, 4) &&
			path.Dir(name.LocalName) == path.Dir(name.RemoteName) {
			names = append(names, name)
			seen[key] = true
		}
	}
	return names, history.Err()
}

func (s server) localCopyEntry(rel string) (backupEntry, error) {
	name, err := s.path(rel)
	if err != nil {
		return backupEntry{}, err
	}
	return localBackupEntry(name, rel)
}

func (s server) renamedUploads(ctx context.Context, p transferPlan, localDir string, existing []transferFile, includeExact bool) ([]uploadMatch, error) {
	names, err := s.catalog.uploadNames(ctx, p, p.Destination, localDir, includeExact)
	if err != nil || (!includeExact && len(names) == 0) {
		return nil, err
	}
	remote := make(map[string]transferFile, len(existing))
	for _, file := range existing {
		remote[file.Name] = file
	}
	local := make(map[string]bool, len(p.Files))
	for _, file := range p.Files {
		local[file.Name] = !file.cachedArtwork()
	}
	if includeExact {
		known := make(map[string]bool)
		for _, name := range names {
			if name.LocalName == name.RemoteName {
				known[name.LocalName] = true
			}
		}
		for _, file := range p.Files {
			if _, exists := remote[file.Name]; exists && local[file.Name] && !known[file.Name] {
				names = append(names, fileCopyCheck{LocalName: file.Name, RemoteName: file.Name})
			}
		}
	}
	var matches []uploadMatch
	var pending []fileCopyCheck
	for _, name := range names {
		file, ok := remote[name.RemoteName]
		if !ok || !local[name.LocalName] {
			continue
		}
		entry, err := s.localCopyEntry(path.Join(localDir, name.LocalName))
		if err != nil || entry.Type != "f" {
			continue
		}
		current := name.LocalStamp == entry.Revision && name.RemoteStamp == file.backupStamp
		match := uploadMatch{LocalName: name.LocalName, RemoteName: name.RemoteName, Verified: current && name.Verified}
		if !current && entry.Bytes == file.Bytes {
			match.Checking = true
			name.LocalStamp, name.RemoteStamp = entry.Revision, file.backupStamp
			pending = append(pending, name)
		}
		matches = append(matches, match)
	}
	if len(pending) > 0 {
		work := func(ctx context.Context) {
			check, cancel := context.WithTimeout(ctx, 4*time.Hour)
			defer cancel()
			for _, name := range pending {
				if err := s.verifyUploadName(check, p, localDir, name); err != nil && check.Err() == nil {
					log.Printf("could not verify renamed copy %q: %v", name.RemoteName, err)
				}
			}
		}
		select {
		case s.catalog.backupWork <- work:
		default: // The next preview refresh can retry after the current scan.
		}
	}
	return matches, nil
}

func (s server) verifyUploadName(ctx context.Context, p transferPlan, localDir string, name fileCopyCheck) error {
	rel := path.Join(localDir, name.LocalName)
	local, err := s.path(rel)
	if err != nil {
		return err
	}
	entry, err := localBackupEntry(local, rel)
	if err != nil || entry.Type != "f" || entry.Revision != name.LocalStamp {
		return fmt.Errorf("local copy changed before verification")
	}
	digest, size, err := localChecksum(ctx, local, entry.Bytes)
	if err != nil {
		return err
	}
	target := path.Join(p.Destination, name.RemoteName)
	out, err := p.ssh(ctx, nil, remotePathCheck+`
check_path "$1" "$2"
revision() { find "$1" -maxdepth 0 -type f -printf '`+remoteBackupStamp+`'; }
test "$(revision "$1")" = "$3"
digest=$(sha256sum < "$1")
test "$(revision "$1")" = "$3"
printf '%s' "${digest%% *}"
`, target, path.Dir(p.Destination), name.RemoteStamp)
	if err != nil {
		return err
	}
	after, err := s.localCopyEntry(rel)
	if err != nil || after != entry || size != entry.Bytes {
		return fmt.Errorf("local copy changed during verification")
	}
	name.Verified = digest == out
	name.Checksum = ""
	if name.Verified {
		name.Checksum = digest
	}
	return s.catalog.saveCopyCheck(ctx, p, p.Destination, localDir, name)
}
