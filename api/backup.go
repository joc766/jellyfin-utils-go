package main

import (
	"context"
	"crypto/sha256"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"net/http"
	"path"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"time"
	"unicode/utf8"

	"golang.org/x/sys/unix"
)

type backupRequest struct {
	Kind, Folder, RemoteRaw, RemoteCompressed, Tree string
	DiscardFinderMetadata                           bool
	WholeTitle                                      bool
}

type backupPair struct {
	Local, Remote string
}

type backupEntry struct {
	Name, Type, Revision string
	Bytes                int64
}

type backupInventory struct {
	Pair          backupPair
	Local, Remote []backupEntry
	Renamed       map[string]string `json:",omitempty"`
}

type backupStatus struct {
	Status       string
	CheckedAt    int64    `json:",omitempty"`
	Fingerprint  string   `json:",omitempty"`
	Files        int      `json:",omitempty"`
	IgnoredFiles int      `json:",omitempty"`
	Problem      string   `json:",omitempty"`
	Folders      []string `json:",omitempty"`
}

func (in backupRequest) valid() bool {
	if in.Folder == "" || (in.Tree != "" && in.Tree != "raw" && in.Tree != "compressed") ||
		(in.Tree == "" && in.DiscardFinderMetadata) || (in.WholeTitle && in.Tree != "") {
		return false
	}
	for _, folder := range []string{in.Folder, in.RemoteRaw, in.RemoteCompressed} {
		if folder == "" {
			continue
		}
		rel := "raw/" + in.Kind + "/" + folder
		if !validLibraryPath(rel, 3) || strings.Count(rel, "/") != 2 || !sameTitle(in.Folder, folder) {
			return false
		}
	}
	return true
}

// Include identity and change time as well as mtime, so an in-place rewrite
// that preserves size and mtime still invalidates a verification.
func localBackupEntries(dir string) ([]backupEntry, error) {
	var entries []backupEntry
	err := filepath.WalkDir(dir, func(filename string, _ fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		name, err := filepath.Rel(dir, filename)
		if err != nil {
			return err
		}
		if !utf8.ValidString(name) {
			return fmt.Errorf("backup contains a filename that cannot be verified")
		}
		entry, err := localBackupEntry(filename, name)
		if err != nil {
			return err
		}
		entries = append(entries, entry)
		return nil
	})
	sortBackupEntries(entries)
	return entries, err
}

func localBackupEntry(filename, name string) (backupEntry, error) {
	var info unix.Stat_t
	if err := unix.Lstat(filename, &info); err != nil {
		return backupEntry{}, err
	}
	return backupEntryFromStat(name, info)
}

func backupEntryFromStat(name string, info unix.Stat_t) (backupEntry, error) {
	kind, size := "d", int64(0)
	switch info.Mode & unix.S_IFMT {
	case unix.S_IFDIR:
	case unix.S_IFREG:
		kind, size = "f", info.Size
	default:
		return backupEntry{}, fmt.Errorf("backup contains a symlink or special file")
	}
	return backupEntry{name, kind, fmt.Sprintf("%d:%d:%d:%d:%d:%d",
		info.Dev, info.Ino, info.Mtim.Sec, info.Mtim.Nsec, info.Ctim.Sec, info.Ctim.Nsec), size}, nil
}

const remoteBackupStamp = `%T@:%C@:%D:%i`

func sortBackupEntries(entries []backupEntry) {
	slices.SortFunc(entries, func(a, b backupEntry) int { return strings.Compare(a.Name, b.Name) })
}

func remoteBackupEntries(ctx context.Context, p transferPlan, pairs []backupInventory) error {
	args := []string{p.Destination}
	for _, pair := range pairs {
		args = append(args, path.Join(p.Destination, pair.Pair.Remote))
	}
	out, err := p.ssh(ctx, nil, remotePathCheck+`
base=$1; shift
for dir do
  check_path "$dir" "$base"
  if ! [ -d "$dir" ]; then printf '\0'; continue; fi
  find "$dir" -printf '%y\0%P\0%s\0`+remoteBackupStamp+`\0'
  printf '\0'
done
`, args...)
	if err != nil {
		return err
	}
	fields := strings.Split(out, "\x00")
	i := 0
	for j := range pairs {
		for i < len(fields) && fields[i] != "" {
			if i+3 >= len(fields) {
				return fmt.Errorf("invalid remote backup inventory")
			}
			kind, name, rawSize, revision := fields[i], fields[i+1], fields[i+2], fields[i+3]
			if !utf8.ValidString(name) || (kind != "d" && kind != "f") {
				return fmt.Errorf("remote backup contains a symlink or special file")
			}
			size, err := strconv.ParseInt(rawSize, 10, 64)
			if err != nil {
				return err
			}
			if kind == "d" {
				size = 0
			}
			if name == "" {
				name = "."
			}
			pairs[j].Remote = append(pairs[j].Remote, backupEntry{name, kind, revision, size})
			i += 4
		}
		if i >= len(fields) || fields[i] != "" {
			return fmt.Errorf("incomplete remote backup inventory")
		}
		i++
		sortBackupEntries(pairs[j].Remote)
	}
	if i != len(fields)-1 {
		return fmt.Errorf("unexpected extra remote inventory")
	}
	return nil
}

func (s server) backupSnapshot(ctx context.Context, p transferPlan, in backupRequest) ([]backupInventory, error) {
	var out []backupInventory
	title := libraryTitle{RawFolder: in.Folder, CompressedFolder: in.Folder}
	if in.WholeTitle {
		var err error
		out, err = s.wholeTitleSnapshot(in)
		if err != nil {
			return nil, err
		}
		for i := range out {
			pair := &out[i].Pair
			tree, _, _ := strings.Cut(pair.Local, "/")
			remote := in.RemoteRaw
			if tree == "compressed" {
				remote = in.RemoteCompressed
			}
			pair.Remote = pair.Local
			if remote != "" {
				pair.Remote = path.Join(tree, in.Kind, remote)
			}
		}
		title = libraryTitle{}
	} else if in.Tree == "" {
		titles, err := s.localLibraryTitles(in.Kind, false)
		if err != nil {
			return nil, err
		}
		mergeLibraryTitles(titles)
		title = titles[in.Folder]
	}
	for _, version := range []struct{ tree, local, remote string }{
		{"raw", title.RawFolder, in.RemoteRaw},
		{"compressed", title.CompressedFolder, in.RemoteCompressed},
	} {
		if version.local == "" || (in.Tree != "" && version.tree != in.Tree) {
			continue
		}
		if version.remote == "" {
			version.remote = version.local
		}
		pair := backupPair{
			Local:  path.Join(version.tree, in.Kind, version.local),
			Remote: path.Join(version.tree, in.Kind, version.remote),
		}
		dir, err := s.path(pair.Local)
		if err != nil {
			return nil, err
		}
		files, err := localBackupEntries(dir)
		if err != nil {
			if in.Tree != "" && len(files) == 0 && errors.Is(err, fs.ErrNotExist) {
				return nil, nil
			}
			return nil, err
		}
		if !slices.ContainsFunc(files, func(entry backupEntry) bool { return entry.Name == "." && entry.Type == "d" }) {
			return nil, fmt.Errorf("local title is not a directory")
		}
		out = append(out, backupInventory{Pair: pair, Local: files})
	}
	if len(out) == 0 {
		return out, nil
	}
	if err := remoteBackupEntries(ctx, p, out); err != nil {
		return nil, err
	}
	for i := range out {
		pair := &out[i]
		if (!in.cleanup() && len(pair.Local) != len(pair.Remote)) || backupShapeMatches([]backupInventory{*pair}, in.cleanup()) {
			continue
		}
		destination := path.Join(p.Destination, pair.Pair.Remote)
		names, err := s.catalog.uploadNames(ctx, p, destination, pair.Pair.Local, false)
		if err != nil {
			return nil, err
		}
		pair.Renamed = alignBackupNames(*pair, names)
	}
	return out, nil
}

func alignBackupNames(pair backupInventory, names []fileCopyCheck) map[string]string {
	remote := make(map[string]backupEntry, len(pair.Remote))
	for _, file := range pair.Remote {
		remote[file.Name] = file
	}
	used := make(map[string]bool, len(pair.Local))
	renamed := make(map[string]string)
	for _, file := range pair.Local {
		if other, ok := remote[file.Name]; ok && file.Type == other.Type && file.Bytes == other.Bytes {
			used[file.Name] = true
		}
	}
	for _, file := range pair.Local {
		exact, exists := remote[file.Name]
		if file.Type != "f" || (exists && exact.Type == "f" && exact.Bytes == file.Bytes) {
			continue
		}
		for _, name := range names {
			other, ok := remote[name.RemoteName]
			if name.LocalName == file.Name && ok && !used[other.Name] && other.Type == "f" && file.Bytes == other.Bytes {
				renamed[file.Name] = other.Name
				used[other.Name] = true
				break
			}
		}
	}
	return renamed
}

func (pair backupInventory) remoteName(name string) string {
	if remote := pair.Renamed[name]; remote != "" {
		return remote
	}
	return name
}

func backupShapeMatches(found []backupInventory, allowRemoteExtras bool) bool {
	return backupShapeProblem(found, allowRemoteExtras) == ""
}

func backupShapeProblem(found []backupInventory, allowRemoteExtras bool) string {
	hasFiles := false
	for _, pair := range found {
		if !allowRemoteExtras && len(pair.Local) != len(pair.Remote) {
			return "The folder inventories differ."
		}
		remoteFiles := make(map[string]backupEntry, len(pair.Remote))
		for _, file := range pair.Remote {
			remoteFiles[file.Name] = file
		}
		for _, local := range pair.Local {
			name := pair.remoteName(local.Name)
			remote, exists := remoteFiles[name]
			switch {
			case local.Name == "." && !exists:
				return "This version of the title folder is missing from Jellyfin."
			case !exists:
				return fmt.Sprintf("%s is missing from Jellyfin.", local.Name)
			case local.Type != remote.Type:
				return fmt.Sprintf("%s is a different file type on Jellyfin.", local.Name)
			case local.Bytes != remote.Bytes:
				return fmt.Sprintf("%s is a different size on Jellyfin.", local.Name)
			}
			delete(remoteFiles, name)
			hasFiles = hasFiles || local.Type == "f"
		}
	}
	if !hasFiles {
		return "There are no local files to verify."
	}
	return ""
}

func withoutIgnoredFiles(found []backupInventory, ignored []string) ([]backupInventory, int) {
	copies := slices.Clone(found)
	count := 0
	for i := range copies {
		copies[i].Local = slices.DeleteFunc(slices.Clone(copies[i].Local), func(entry backupEntry) bool {
			if entry.Type == "f" && slices.Contains(ignored, path.Base(entry.Name)) {
				count++
				return true
			}
			return false
		})
	}
	return copies, count
}

func (in backupRequest) cleanup() bool { return in.Tree != "" || in.WholeTitle }

func titleCleanupContents(found []backupInventory, ignored []string) ([]backupInventory, int) {
	contents, count := withoutIgnoredFiles(found, ignored)
	// A directory tree containing only ignored files or empty directories
	// doesn't require a Jellyfin counterpart.
	return slices.DeleteFunc(contents, func(pair backupInventory) bool {
		return !slices.ContainsFunc(pair.Local, func(entry backupEntry) bool { return entry.Type == "f" })
	}), count
}

func cleanupFolders(found []backupInventory) []string {
	folders := make([]string, 0, len(found))
	for _, pair := range found {
		folders = append(folders, pair.Pair.Local)
	}
	return folders
}

func backupDigest(value any) string {
	data, _ := json.Marshal(value)
	return fmt.Sprintf("%x", sha256.Sum256(data))
}

type backupFilePair struct {
	local, remote backupEntry
}

type backupHashPlan struct {
	pair  backupPair
	files []backupFilePair
}

// Use completed verification records only when both copies still have the
// recorded revisions. The folder inventory has already checked their sizes.
func (c *catalog) planBackupHashes(ctx context.Context, p transferPlan, found []backupInventory) ([]backupHashPlan, backupStatus, error) {
	var pending []backupHashPlan
	oldest := time.Now().UnixMilli()
	for _, pair := range found {
		checks, err := c.copyChecks(ctx, p, path.Join(p.Destination, pair.Pair.Remote), pair.Pair.Local)
		if err != nil {
			return nil, backupStatus{}, err
		}
		byName := make(map[[2]string]fileCopyCheck, len(checks))
		for _, check := range checks {
			byName[[2]string{check.LocalName, check.RemoteName}] = check
		}
		remote := make(map[string]backupEntry, len(pair.Remote))
		for _, entry := range pair.Remote {
			remote[entry.Name] = entry
		}
		plan := backupHashPlan{pair: pair.Pair}
		for _, local := range pair.Local {
			if local.Type != "f" {
				continue
			}
			other := remote[pair.remoteName(local.Name)]
			check, ok := byName[[2]string{local.Name, other.Name}]
			if !ok || check.LocalStamp != local.Revision || check.RemoteStamp != other.Revision {
				plan.files = append(plan.files, backupFilePair{local, other})
				continue
			}
			if !check.Verified {
				return nil, backupStatus{Status: "different", Problem: fmt.Sprintf("%s has different contents on Jellyfin.", local.Name)}, nil
			}
			oldest = min(oldest, check.CheckedAt)
		}
		if len(plan.files) > 0 {
			pending = append(pending, plan)
		}
	}
	if len(pending) == 0 {
		return nil, backupStatus{Status: "verified", CheckedAt: oldest}, nil
	}
	return pending, backupStatus{Status: "checking"}, nil
}

func remoteBackupHashes(ctx context.Context, p transferPlan, plan backupHashPlan) (map[string]string, error) {
	var input strings.Builder
	for _, file := range plan.files {
		input.WriteString("./")
		input.WriteString(file.remote.Name)
		input.WriteByte(0)
	}
	out, err := p.ssh(ctx, strings.NewReader(input.String()), remotePathCheck+`
check_path "$1" "$2"
cd -- "$1"
xargs -0 -r sh -c '
  set -eu
  for name do
    [ ! -L "$name" ] && [ -f "$name" ] || exit 1
    digest=$(sha256sum < "$name")
    printf "%s\0%s\0" "${name#./}" "${digest%% *}"
  done
' sh
`, path.Join(p.Destination, plan.pair.Remote), p.Destination)
	if err != nil {
		return nil, err
	}
	files := map[string]string{}
	if out == "" {
		return files, nil
	}
	fields := strings.Split(strings.TrimSuffix(out, "\x00"), "\x00")
	if len(fields)%2 != 0 {
		return nil, fmt.Errorf("invalid remote checksums")
	}
	for i := 0; i < len(fields); i += 2 {
		files[fields[i]] = fields[i+1]
	}
	return files, nil
}

func (s server) verifyBackup(ctx context.Context, p transferPlan, in backupRequest, pending []backupHashPlan, key, snapshot string) error {
	verified := true
	results := make([][]fileCopyCheck, len(pending))
	for i, plan := range pending {
		hashes, err := remoteBackupHashes(ctx, p, plan)
		if err != nil {
			return err
		}
		for _, file := range plan.files {
			expected, ok := hashes[file.remote.Name]
			if !ok {
				return fmt.Errorf("remote checksum missing for %s", file.remote.Name)
			}
			name, err := s.path(path.Join(plan.pair.Local, file.local.Name))
			if err != nil {
				return err
			}
			hash, n, err := localChecksum(ctx, name, file.local.Bytes)
			if err != nil {
				return err
			}
			check := fileCopyCheck{
				LocalName: file.local.Name, RemoteName: file.remote.Name,
				LocalStamp: file.local.Revision, RemoteStamp: file.remote.Revision,
				Verified: n == file.local.Bytes && hash == expected,
			}
			if check.Verified {
				check.Checksum = hash
			}
			verified = verified && check.Verified
			results[i] = append(results[i], check)
		}
	}
	after, err := s.backupSnapshot(ctx, p, in)
	if err != nil {
		return err
	}
	if backupDigest(after) != snapshot {
		return fmt.Errorf("files changed while checking the backup")
	}
	for i, checks := range results {
		pair := pending[i].pair
		destination := path.Join(p.Destination, pair.Remote)
		for _, check := range checks {
			if err := s.catalog.saveCopyCheck(ctx, p, destination, pair.Local, check); err != nil {
				return err
			}
		}
	}
	_, err = s.catalog.db.ExecContext(ctx, `INSERT INTO backup_checks(title,snapshot,verified,checked) VALUES(?,?,?,?)
		ON CONFLICT(title) DO UPDATE SET snapshot=excluded.snapshot,verified=excluded.verified,checked=excluded.checked`,
		key, snapshot, verified, time.Now().UnixMilli())
	return err
}

func (c *catalog) backupWorker(ctx context.Context) {
	defer close(c.backupDone)
	for {
		select {
		case <-ctx.Done():
			return
		case work := <-c.backupWork:
			work(ctx)
		}
	}
}

func (c *catalog) cachedBackup(ctx context.Context, key, snapshot string) (backupStatus, error) {
	var verified sql.NullBool
	var checked int64
	err := c.db.QueryRowContext(ctx, "SELECT verified,checked FROM backup_checks WHERE title=? AND snapshot=?", key, snapshot).Scan(&verified, &checked)
	if err != nil {
		return backupStatus{}, err
	}
	if !verified.Valid {
		if time.Since(time.UnixMilli(checked)) >= time.Minute {
			return backupStatus{}, sql.ErrNoRows
		}
		return backupStatus{Status: "unavailable"}, nil
	}
	if verified.Bool {
		return backupStatus{Status: "verified", CheckedAt: checked}, nil
	}
	return backupStatus{Status: "different"}, nil
}

func (s server) checkBackup(w http.ResponseWriter, r *http.Request) {
	if checkSettingsOrigin.Check(r) != nil {
		http.Error(w, "Use the panel to verify a backup", 403)
		return
	}
	var in backupRequest
	if err := json.NewDecoder(http.MaxBytesReader(w, r.Body, 8192)).Decode(&in); err != nil || !in.valid() {
		http.Error(w, "choose a title to check", 400)
		return
	}
	p, err := s.remoteLocation("")
	if err != nil {
		respond(w, backupStatus{Status: "unavailable", Problem: err.Error()})
		return
	}
	ctx, cancel := context.WithTimeout(r.Context(), 12*time.Second)
	defer cancel()
	found, err := s.backupSnapshot(ctx, p, in)
	if err != nil {
		respond(w, backupStatus{Status: "unavailable"})
		return
	}
	ignored := s.ignoredFiles()
	contents, ignoredFiles := found, 0
	if in.WholeTitle {
		contents, ignoredFiles = titleCleanupContents(found, ignored)
	} else if in.DiscardFinderMetadata {
		contents, ignoredFiles = withoutIgnoredFiles(found, ignored)
	}
	wholeUnbacked := in.WholeTitle && len(contents) != 0 && !slices.ContainsFunc(found, func(pair backupInventory) bool {
		return len(pair.Remote) != 0
	})
	if wholeUnbacked || (in.Tree != "" && !in.DiscardFinderMetadata && len(found) == 1 && len(found[0].Remote) == 0) {
		absent, err := remoteTitleAbsent(ctx, p, in)
		if err != nil {
			respond(w, backupStatus{Status: "unavailable"})
			return
		}
		if absent {
			title, err := s.wholeTitleSnapshot(in)
			if err != nil {
				respond(w, backupStatus{Status: "unavailable", Problem: err.Error()})
				return
			}
			if len(title) > 0 {
				status := backupStatus{Status: "local-only", Fingerprint: folderCleanupFingerprint(p, title, false, true)}
				status.Folders = cleanupFolders(title)
				respond(w, status)
				return
			}
		}
	}
	problem := backupShapeProblem(contents, in.cleanup())
	if in.WholeTitle && len(found) != 0 && len(contents) == 0 {
		problem = ""
	}
	if problem != "" {
		status := backupStatus{Status: "different"}
		if in.cleanup() {
			status.Problem = problem
			if in.WholeTitle {
				status.IgnoredFiles = ignoredFiles
			} else if !in.DiscardFinderMetadata {
				if media, count := withoutIgnoredFiles(found, ignored); count > 0 && backupShapeMatches(media, true) {
					status.IgnoredFiles = count
				}
			}
		}
		respond(w, status)
		return
	}
	key := backupDigest(struct {
		Host, User, Root, Kind, Folder, Tree string
		DiscardFinderMetadata                bool
	}{p.Host, p.User, p.Destination, in.Kind, in.Folder, in.Tree, in.DiscardFinderMetadata})
	if in.WholeTitle {
		key = backupDigest(struct {
			Title   string
			Ignored []string
		}{key, ignored})
	}
	snapshot := backupDigest(found)
	reply := func(status backupStatus) {
		if in.cleanup() && status.Status == "verified" {
			status.Fingerprint = folderCleanupFingerprint(p, found, in.DiscardFinderMetadata, false)
			if in.WholeTitle {
				status.Fingerprint = wholeCleanupFingerprint(p, found, ignored)
			}
			status.Folders = cleanupFolders(found)
			status.IgnoredFiles = ignoredFiles
			for _, pair := range contents {
				for _, entry := range pair.Local {
					if entry.Type == "f" {
						status.Files++
					}
				}
			}
		}
		respond(w, status)
	}
	status, err := s.catalog.cachedBackup(ctx, key, snapshot)
	if err == nil && (!in.cleanup() || status.Status != "different") {
		reply(status)
		return
	}
	if err != nil && err != sql.ErrNoRows {
		http.Error(w, "Could not read backup status", 500)
		return
	}
	pending, status, err := s.catalog.planBackupHashes(ctx, p, contents)
	if err != nil {
		http.Error(w, "Could not read file verification records", 500)
		return
	}
	if len(pending) == 0 {
		reply(status)
		return
	}
	work := func(ctx context.Context) {
		cached, err := s.catalog.cachedBackup(ctx, key, snapshot)
		if err != sql.ErrNoRows && !(err == nil && in.cleanup() && cached.Status == "different") {
			return
		}
		check, cancel := context.WithTimeout(ctx, 4*time.Hour)
		defer cancel()
		if err := s.verifyBackup(check, p, in, pending, key, snapshot); err != nil {
			// Avoid restarting a failed read on every status refresh.
			s.catalog.db.ExecContext(ctx, `INSERT INTO backup_checks(title,snapshot,verified,checked) VALUES(?,?,NULL,?)
				ON CONFLICT(title) DO UPDATE SET snapshot=excluded.snapshot,verified=NULL,checked=excluded.checked`,
				key, snapshot, time.Now().UnixMilli())
		}
	}
	select {
	case s.catalog.backupWork <- work:
	default: // One automatic checksum scan at a time.
	}
	respond(w, backupStatus{Status: "checking"})
}
