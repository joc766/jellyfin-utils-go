package main

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"os"
	"path"
	"path/filepath"
	"slices"
	"strings"
	"time"

	"golang.org/x/sys/unix"
)

func folderCleanupFingerprint(p transferPlan, found []backupInventory, discardFinderMetadata, withoutBackup bool) string {
	return backupDigest(struct {
		Host, User, Destination string
		Inventory               []backupInventory
		DiscardFinderMetadata   bool
		WithoutBackup           bool
	}{p.Host, p.User, p.Destination, found, discardFinderMetadata, withoutBackup})
}

func wholeCleanupFingerprint(p transferPlan, found []backupInventory, ignored []string) string {
	return backupDigest(struct {
		Snapshot string
		Ignored  []string
	}{folderCleanupFingerprint(p, found, true, false), ignored})
}

func remoteTitleAbsent(ctx context.Context, p transferPlan, in backupRequest) (bool, error) {
	// Check both libraries, including empty folders and alternate names with
	// the same IMDb ID. A failed or inaccessible listing is never absence.
	out, err := p.ssh(ctx, nil, remotePathCheck+`
test -d "$1" && test -r "$1" && test -x "$1" || exit 1
for tree in raw compressed; do
  parent=$1/$tree
  check_path "$parent" "$1"
  if [ -e "$parent" ]; then test -d "$parent" && test -x "$parent" || exit 1; fi
  dir=$parent/$2
  check_path "$dir" "$1"
  if [ -e "$dir" ]; then
    test -d "$dir" && test -r "$dir" && test -x "$dir" || exit 1
    find "$dir" -mindepth 1 -maxdepth 1 -printf '%f\0'
  fi
done
`, p.Destination, in.Kind)
	if err != nil {
		return false, err
	}
	for _, name := range strings.Split(out, "\x00") {
		if sameTitle(name, in.Folder) || strings.EqualFold(name, in.Folder) {
			return false, nil
		}
	}
	return true, nil
}

func (s server) wholeTitleSnapshot(in backupRequest) ([]backupInventory, error) {
	titles, err := s.localLibraryTitles(in.Kind, false)
	if err != nil {
		return nil, err
	}
	var found []backupInventory
	for _, tree := range []string{"raw", "compressed"} {
		if _, err := s.path(path.Join(tree, in.Kind, in.Folder)); err != nil {
			return nil, err
		}
		var folder string
		for _, title := range titles {
			if !sameTitle(title.Folder, in.Folder) {
				continue
			}
			candidate := title.RawFolder
			if tree == "compressed" {
				candidate = title.CompressedFolder
			}
			if candidate == "" {
				continue
			}
			if folder != "" {
				return nil, fmt.Errorf("multiple local %s folders match this title", tree)
			}
			folder = candidate
		}
		if folder == "" {
			continue
		}
		rel := path.Join(tree, in.Kind, folder)
		if !validLibraryPath(rel, 3) {
			return nil, fmt.Errorf("invalid local title folder")
		}
		local, err := s.path(rel)
		if err != nil {
			return nil, err
		}
		entries, err := localBackupEntries(local)
		if err != nil {
			return nil, err
		}
		if !slices.ContainsFunc(entries, func(entry backupEntry) bool { return entry.Name == "." && entry.Type == "d" }) {
			return nil, fmt.Errorf("local title is not a directory")
		}
		found = append(found, backupInventory{Pair: backupPair{Local: rel}, Local: entries})
	}
	return found, nil
}

type folderRemovalRequest struct {
	backupRequest
	Fingerprint   string
	Permanent     bool
	WithoutBackup bool
}

func (s server) removeFolder(w http.ResponseWriter, r *http.Request) {
	if checkSettingsOrigin.Check(r) != nil {
		http.Error(w, "Use the panel to delete a local folder", 403)
		return
	}
	var in folderRemovalRequest
	if err := json.NewDecoder(http.MaxBytesReader(w, r.Body, 8192)).Decode(&in); err != nil ||
		!in.valid() || !in.cleanup() || !in.Permanent || in.Fingerprint == "" ||
		(in.WithoutBackup && in.DiscardFinderMetadata) {
		http.Error(w, "Check the local folder and confirm permanent deletion", 400)
		return
	}
	ctx, cancel := context.WithTimeout(r.Context(), 15*time.Second)
	defer cancel()
	if err := s.removeCheckedFolder(ctx, in); err != nil {
		http.Error(w, err.Error(), 409)
		return
	}
	w.WriteHeader(http.StatusNoContent)
}

func (s server) removeCheckedFolder(ctx context.Context, in folderRemovalRequest) error {
	p, err := s.remoteLocation("")
	if err != nil {
		return err
	}
	if in.WithoutBackup {
		return s.removeUnbackedTitle(ctx, p, in)
	}
	if in.WholeTitle {
		return s.removeVerifiedTitle(ctx, p, in)
	}
	rel := path.Join(in.Tree, in.Kind, in.Folder)
	local, err := s.path(rel)
	if err != nil {
		return err
	}
	remote := in.RemoteRaw
	if in.Tree == "compressed" {
		remote = in.RemoteCompressed
	}
	if remote == "" {
		remote = in.Folder
	}
	release, err := s.queue.ReservePaths(local, "ssh://"+p.Host+":"+path.Join(p.Destination, in.Tree, in.Kind, remote))
	if err != nil {
		return err
	}
	defer release()

	found, err := s.backupSnapshot(ctx, p, in.backupRequest)
	if err != nil {
		return fmt.Errorf("could not recheck both copies: %w", err)
	}
	if len(found) != 1 || folderCleanupFingerprint(p, found, in.DiscardFinderMetadata, false) != in.Fingerprint {
		return fmt.Errorf("the local folder or its Jellyfin backup changed; verify it again")
	}
	contents := found
	if in.DiscardFinderMetadata {
		contents, _ = withoutIgnoredFiles(found, s.ignoredFiles())
	}
	if !backupShapeMatches(contents, true) {
		return fmt.Errorf("the local folder or its Jellyfin backup changed; verify it again")
	}
	_, status, err := s.catalog.planBackupHashes(ctx, p, contents)
	if err != nil {
		return err
	}
	if status.Status != "verified" {
		return fmt.Errorf("every file must have a verified copy on Jellyfin")
	}
	return s.removeSnapshotFolders(found)
}

func (s server) removeVerifiedTitle(ctx context.Context, p transferPlan, in folderRemovalRequest) error {
	ignored := s.ignoredFiles()
	found, err := s.backupSnapshot(ctx, p, in.backupRequest)
	if err != nil {
		return fmt.Errorf("could not recheck the title: %w", err)
	}
	if len(found) == 0 || wholeCleanupFingerprint(p, found, ignored) != in.Fingerprint {
		return fmt.Errorf("the local title or its Jellyfin backup changed; check it again")
	}
	var protected []string
	for _, tree := range []string{"raw", "compressed"} {
		protected = append(protected, filepath.Join(s.root, tree, in.Kind, in.Folder))
	}
	for _, pair := range found {
		protected = append(protected, filepath.Join(s.root, pair.Pair.Local),
			"ssh://"+p.Host+":"+path.Join(p.Destination, pair.Pair.Remote))
	}
	release, err := s.queue.ReservePaths(protected...)
	if err != nil {
		return err
	}
	defer release()
	found, err = s.backupSnapshot(ctx, p, in.backupRequest)
	if err != nil || wholeCleanupFingerprint(p, found, s.ignoredFiles()) != in.Fingerprint {
		return fmt.Errorf("the local title or its Jellyfin backup changed; check it again")
	}
	contents, _ := titleCleanupContents(found, ignored)
	if len(contents) != 0 && !backupShapeMatches(contents, true) {
		return fmt.Errorf("the local title or its Jellyfin backup changed; check it again")
	}
	_, status, err := s.catalog.planBackupHashes(ctx, p, contents)
	if err != nil {
		return err
	}
	if status.Status != "verified" {
		return fmt.Errorf("every non-ignored file must have a verified copy on Jellyfin")
	}
	return s.removeSnapshotFolders(found)
}

func (s server) removeUnbackedTitle(ctx context.Context, p transferPlan, in folderRemovalRequest) error {
	found, err := s.wholeTitleSnapshot(in.backupRequest)
	if err != nil {
		return err
	}
	if len(found) == 0 || folderCleanupFingerprint(p, found, false, true) != in.Fingerprint {
		return fmt.Errorf("the local title folders changed; check Jellyfin again")
	}
	// Protect existing versions and the expected path of a version that has
	// not been created yet. Different names from the IMDb match are included.
	var protected []string
	for _, tree := range []string{"raw", "compressed"} {
		rel := path.Join(tree, in.Kind, in.Folder)
		protected = append(protected, filepath.Join(s.root, rel), "ssh://"+p.Host+":"+path.Join(p.Destination, rel))
	}
	for _, pair := range found {
		rel := pair.Pair.Local
		protected = append(protected, filepath.Join(s.root, rel), "ssh://"+p.Host+":"+path.Join(p.Destination, rel))
	}
	release, err := s.queue.ReservePaths(protected...)
	if err != nil {
		return err
	}
	defer release()

	absent, err := remoteTitleAbsent(ctx, p, in.backupRequest)
	if err != nil {
		return fmt.Errorf("could not recheck Jellyfin: %w", err)
	}
	if !absent {
		return fmt.Errorf("a matching title now exists on Jellyfin; verify the backup before deleting")
	}
	found, err = s.wholeTitleSnapshot(in.backupRequest)
	if err != nil {
		return err
	}
	if len(found) == 0 || folderCleanupFingerprint(p, found, false, true) != in.Fingerprint {
		return fmt.Errorf("the local title folders changed; check Jellyfin again")
	}
	return s.removeSnapshotFolders(found)
}

type emptyTitleRequest struct {
	Kind, Folder string
	Trees        []string `json:",omitempty"`
}

func (s server) titleHasActiveJob(kind string, names []string) bool {
	if s.queue == nil {
		return false
	}
	for _, job := range s.queue.List() {
		if job.Finished || job.Media == nil {
			continue
		}
		for _, name := range names {
			if name == "" {
				continue
			}
			for _, tree := range []string{"raw", "compressed"} {
				prefix := tree + "/" + kind + "/" + name + "/"
				if job.Media.Folder == name || strings.HasPrefix(job.Media.Input, prefix) ||
					strings.HasPrefix(job.Media.Output, prefix) {
					return true
				}
			}
		}
	}
	return false
}

// removeEmptyTitle deletes leftover local title folders that hold only
// configured ignored files such as .DS_Store. Omitting Trees removes every
// empty folder; naming Trees removes only those folders and keeps any title
// that still has meaningful local content.
func (s server) removeEmptyTitle(w http.ResponseWriter, r *http.Request) {
	if checkSettingsOrigin.Check(r) != nil {
		http.Error(w, "Use the panel to delete a local title", 403)
		return
	}
	var in emptyTitleRequest
	if err := json.NewDecoder(http.MaxBytesReader(w, r.Body, 4096)).Decode(&in); err != nil ||
		(in.Kind != "movie" && in.Kind != "tv") || !validLibraryPath(path.Join("raw", in.Kind, in.Folder), 3) ||
		strings.Count(in.Folder, "/") != 0 {
		http.Error(w, "Choose a local title to delete", 400)
		return
	}
	trees := []string{"raw", "compressed"}
	if len(in.Trees) > 0 {
		trees = in.Trees
		seen := map[string]bool{}
		for _, tree := range trees {
			if (tree != "raw" && tree != "compressed") || seen[tree] {
				http.Error(w, "Choose raw or compressed folders to delete", 400)
				return
			}
			seen[tree] = true
		}
	}
	ctx, cancel := context.WithTimeout(r.Context(), 15*time.Second)
	defer cancel()
	if err := s.removeEmptyFolders(ctx, in.Kind, in.Folder, trees); err != nil {
		http.Error(w, err.Error(), 409)
		return
	}
	w.WriteHeader(http.StatusNoContent)
}

func (s server) removeEmptyFolders(ctx context.Context, kind, folder string, selected []string) error {
	ignored := s.ignoredFiles()
	titles, err := s.localLibraryTitles(kind, false)
	if err != nil {
		return err
	}
	mergeLibraryTitles(titles)
	title := matchingLibraryTitle(titles, folder)
	actual := map[string]string{"raw": title.RawFolder, "compressed": title.CompressedFolder}
	names := []string{folder}
	for _, tree := range []string{"raw", "compressed"} {
		if name := actual[tree]; name != "" && !slices.Contains(names, name) {
			names = append(names, name)
		}
	}
	if s.titleHasActiveJob(kind, names) {
		return fmt.Errorf("a queued or running job still uses this title")
	}
	var found []backupInventory
	var protected []string
	preserveCatalog := false
	for _, tree := range []string{"raw", "compressed"} {
		protected = append(protected, filepath.Join(s.root, tree, kind, folder))
		name := actual[tree]
		if name == "" {
			continue
		}
		rel := path.Join(tree, kind, name)
		local, err := s.path(rel)
		if err != nil {
			return err
		}
		protected = append(protected, local)
		if !slices.Contains(selected, tree) {
			cleanup := inspectFolderCleanup(local, ignored)
			if cleanup.Status != cleanupEmpty && cleanup.Status != cleanupMissing {
				preserveCatalog = true
			}
			continue
		}
		entries, err := localBackupEntries(local)
		if err != nil {
			return err
		}
		for _, entry := range entries {
			if entry.Type == "f" && !slices.Contains(ignored, path.Base(entry.Name)) {
				return fmt.Errorf("%s still contains %s", rel, entry.Name)
			}
		}
		found = append(found, backupInventory{Pair: backupPair{Local: rel}, Local: entries})
	}
	release, err := s.queue.ReservePaths(protected...)
	if err != nil {
		return err
	}
	defer release()
	if err := s.removeSnapshotFolders(found); err != nil {
		return err
	}
	if kind != "movie" || s.catalog == nil || preserveCatalog {
		return nil
	}
	// Keep catalog metadata if meaningful local content remains or appeared
	// while the confirmed folders were being removed.
	for _, tree := range []string{"raw", "compressed"} {
		cleanup := s.localFolderCleanup(kind, tree, actual[tree], ignored)
		if cleanup.Status != cleanupMissing && cleanup.Status != cleanupEmpty {
			return nil
		}
	}
	s.catalog.mu.Lock()
	defer s.catalog.mu.Unlock()
	for _, name := range names {
		if _, err := s.catalog.db.Exec("DELETE FROM movies WHERE folder=?", name); err != nil {
			return err
		}
	}
	return nil
}

func (s server) removeSnapshotFolders(found []backupInventory) error {
	var roots []*os.Root
	for _, pair := range found {
		root, err := s.openSnapshotFolder(pair)
		if err != nil {
			return fmt.Errorf("%s: %w", pair.Pair.Local, err)
		}
		defer root.Close()
		roots = append(roots, root)
	}
	for i, pair := range found {
		if err := s.removeSnapshotFolder(roots[i], pair); err != nil {
			return fmt.Errorf("%s: %w", pair.Pair.Local, err)
		}
	}
	return nil
}

func (s server) openSnapshotFolder(pair backupInventory) (*os.Root, error) {
	local, err := s.path(pair.Pair.Local)
	if err != nil {
		return nil, err
	}
	current, err := localBackupEntries(local)
	if err != nil || !slices.Equal(current, pair.Local) {
		return nil, fmt.Errorf("the local folder changed; verify it again")
	}
	parent := filepath.Dir(local)
	parentStat, err := localBackupEntry(parent, ".")
	if err != nil {
		return nil, err
	}
	device, _, _ := strings.Cut(parentStat.Revision, ":")
	for _, entry := range pair.Local {
		if !strings.HasPrefix(entry.Revision, device+":") {
			return nil, fmt.Errorf("folder crosses a filesystem boundary")
		}
	}
	return os.OpenRoot(parent)
}

func (s server) removeSnapshotFolder(root *os.Root, pair backupInventory) error {
	rel, entries := pair.Pair.Local, pair.Local
	folder := path.Base(rel)
	var removed []string
	defer func() { s.recordLibraryRemovals(removed) }()
	// Remove only entries in the checked snapshot, children before parents.
	// A new entry makes rmdir fail and is never included in the deletion.
	for i := len(entries) - 1; i >= 0; i-- {
		entry := entries[i]
		if entry.Name == "." {
			continue
		}
		if err := unlinkBackupEntry(root, path.Join(folder, entry.Name), entry); err != nil {
			return fmt.Errorf("folder deletion stopped after removing %d files: %w", len(removed), err)
		}
		if entry.Type == "f" {
			removed = append(removed, path.Join(rel, entry.Name))
		}
	}
	rootEntry := entries[slices.IndexFunc(entries, func(entry backupEntry) bool { return entry.Name == "." })]
	return unlinkBackupEntry(root, folder, rootEntry)
}

func unlinkBackupEntry(root *os.Root, name string, entry backupEntry) error {
	parent, err := root.Open(path.Dir(name))
	if err != nil {
		return err
	}
	defer parent.Close()
	base := path.Base(name)
	fd := int(parent.Fd())
	var info unix.Stat_t
	if err := unix.Fstatat(fd, base, &info, unix.AT_SYMLINK_NOFOLLOW); err != nil {
		return err
	}
	current, err := backupEntryFromStat(entry.Name, info)
	flags := 0
	if entry.Type == "d" {
		flags = unix.AT_REMOVEDIR
		// Our own removals change directory timestamps. Keep checking identity.
		current.Revision = backupIdentity(current.Revision)
		entry.Revision = backupIdentity(entry.Revision)
	}
	if err != nil || current != entry {
		return fmt.Errorf("%s changed during deletion", name)
	}
	return unix.Unlinkat(fd, base, flags)
}

func backupIdentity(revision string) string {
	device, rest, _ := strings.Cut(revision, ":")
	inode, _, _ := strings.Cut(rest, ":")
	return device + ":" + inode
}
