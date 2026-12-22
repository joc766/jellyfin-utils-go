package main

import (
	"context"
	"encoding/json"
	"net/url"
	"os"
	"path"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/joc766/jellyfin-utils-go/jobs"
)

func testBackupBadgeSSH(t *testing.T, s server, remote transferPlan, base string) {
	ctx, cancel := context.WithTimeout(t.Context(), 20*time.Second)
	defer cancel()
	const folder = "Backup (2020) [imdbid-tt1234568]"
	const alternate = "Backup! (2020) [imdbid-tt1234568]"
	const content = "matching"
	const changed = "modified"
	compressed := path.Join("compressed/tv", folder)
	remoteDir := path.Join(base, "compressed/tv", alternate)
	const filename = "Season 01/An Episode's File.mp4"
	const dotfile = ".sidecar"
	writeTestMedia(t, s.root, path.Join(compressed, filename), content)
	writeTestMedia(t, s.root, path.Join(compressed, dotfile), "")
	if err := os.Mkdir(filepath.Join(s.root, compressed, "Empty"), 0755); err != nil {
		t.Fatal(err)
	}
	ssh := func(input, script string, args ...string) {
		t.Helper()
		if _, err := remote.ssh(ctx, strings.NewReader(input), "set -eu\n"+script, args...); err != nil {
			t.Fatal(err)
		}
	}
	ssh(content, `mkdir -p -- "$1/Season 01" "$1/Empty"; cat > "$1/$2"; : > "$1/$3"`,
		remoteDir, filename, dotfile)

	h := s.routes()
	in, err := json.Marshal(backupRequest{Kind: "tv", Folder: folder, RemoteCompressed: alternate})
	if err != nil {
		t.Fatal(err)
	}
	status := func() string {
		t.Helper()
		var result backupStatus
		if err := json.Unmarshal([]byte(call(t, h, "POST", "/library/backup", string(in), 200)), &result); err != nil {
			t.Fatal(err)
		}
		return result.Status
	}
	wait := func(want string) {
		t.Helper()
		for {
			got := status()
			if got == want {
				return
			}
			if got != "checking" {
				t.Fatalf("backup status %q, want %q", got, want)
			}
			select {
			case <-ctx.Done():
				t.Fatalf("backup did not reach %q: %v", want, ctx.Err())
			case <-time.After(100 * time.Millisecond):
			}
		}
	}
	wait("verified")
	remoteFile := path.Join(remoteDir, filename)
	// Rewrite the remote file with different bytes, preserving size and mtime.
	ssh(changed, `timestamp=$(stat -c %y -- "$1"); cat > "$1"; touch -d "$timestamp" -- "$1"`, remoteFile)
	wait("different")
	ssh(content, `cat > "$1"`, remoteFile)
	wait("verified")

	raw := path.Join("raw/tv", alternate, filename)
	writeTestMedia(t, s.root, raw, content)
	wait("different") // A new raw folder under the same IMDb ID also needs a backup.
	ssh(content, `mkdir -p -- "${1%/*}"; cat > "$1"`, path.Join(base, raw))
	wait("verified")
	if err := os.Remove(filepath.Join(s.root, compressed, dotfile)); err != nil {
		t.Fatal(err)
	}
	wait("different")
	writeTestMedia(t, s.root, path.Join(compressed, dotfile), "")
	wait("verified")
	ssh("", `rmdir -- "$1/Empty"`, remoteDir)
	wait("different")

	// A folder cleanup is scoped to one version. Extra server files are fine,
	// but local dotfiles and subdirectories are still part of the backup.
	ssh("", `mkdir -- "$1/Empty"; : > "$1/server-only.jpg"`, remoteDir)
	cleanup := struct {
		backupRequest
		Fingerprint string
		Permanent   bool
	}{backupRequest: backupRequest{Kind: "tv", Tree: "compressed", Folder: folder, RemoteCompressed: alternate}, Permanent: true}
	body := func() string {
		data, err := json.Marshal(cleanup)
		if err != nil {
			t.Fatal(err)
		}
		return string(data)
	}
	verify := func() {
		t.Helper()
		for {
			var result backupStatus
			if err := json.Unmarshal([]byte(call(t, h, "POST", "/library/backup", body(), 200)), &result); err != nil {
				t.Fatal(err)
			}
			if result.Status == "verified" && result.Fingerprint != "" && result.Files == 2 {
				cleanup.Fingerprint = result.Fingerprint
				return
			}
			if result.Status != "checking" || ctx.Err() != nil {
				t.Fatalf("folder was not verified: %+v", result)
			}
			time.Sleep(100 * time.Millisecond)
		}
	}
	verify()
	cleanup.Permanent = false
	call(t, h, "POST", "/library/remove-folder", body(), 400)
	cleanup.Permanent = true
	release, err := s.queue.ReserveFile(filepath.Join(s.root, compressed, filename))
	if err != nil {
		t.Fatal(err)
	}
	call(t, h, "POST", "/library/remove-folder", body(), 409)
	release()
	ssh(changed, `cat > "$1"`, remoteFile)
	call(t, h, "POST", "/library/remove-folder", body(), 409)
	ssh(content, `cat > "$1"`, remoteFile)
	verify()
	writeTestMedia(t, s.root, path.Join(compressed, ".new"), "not backed up")
	call(t, h, "POST", "/library/remove-folder", body(), 409)
	if err := os.Remove(filepath.Join(s.root, compressed, ".new")); err != nil {
		t.Fatal(err)
	}
	if content, err := os.ReadFile(filepath.Join(s.root, compressed, filename)); err != nil || string(content) != "matching" {
		t.Fatalf("rejected cleanup touched local media: %q, %v", content, err)
	}
	writeTestMedia(t, s.root, path.Join(compressed, ".DS_Store"), "Finder metadata")
	report := call(t, h, "POST", "/library/backup", body(), 200)
	if !strings.Contains(report, `".DS_Store is missing from Jellyfin."`) || !strings.Contains(report, `"IgnoredFiles":1`) {
		t.Fatalf("missing Finder metadata was not explained: %s", report)
	}
	cleanup.DiscardFinderMetadata = true
	verify()
	cleanup.DiscardFinderMetadata = false
	call(t, h, "POST", "/library/remove-folder", body(), 409)
	cleanup.DiscardFinderMetadata = true
	writeTestMedia(t, s.root, path.Join(compressed, ".new"), "still requires a backup")
	report = call(t, h, "POST", "/library/backup", body(), 200)
	if !strings.Contains(report, `".new is missing from Jellyfin."`) || strings.Contains(report, `"Fingerprint"`) {
		t.Fatalf("other hidden files must still have backups: %s", report)
	}
	if err := os.Remove(filepath.Join(s.root, compressed, ".new")); err != nil {
		t.Fatal(err)
	}
	verify()
	call(t, h, "POST", "/library/remove-folder", body(), 204)
	if _, err := os.Stat(filepath.Join(s.root, compressed)); !os.IsNotExist(err) {
		t.Fatalf("verified local folder still exists: %v", err)
	}
	if _, err := os.Stat(filepath.Join(s.root, raw)); err != nil {
		t.Fatalf("raw version was not preserved: %v", err)
	}
	ssh("", `test "$(cat -- "$1/$2")" = matching; test -f "$1/$3"; test -f "$1/server-only.jpg"`, remoteDir, filename, dotfile)
	writeTestMedia(t, s.root, path.Join(compressed, filename), content)
	writeTestMedia(t, s.root, path.Join(compressed, ".DS_Store"), "Finder metadata")
	writeTestMedia(t, s.root, path.Join(path.Dir(raw), ".DS_Store"), "nested Finder metadata")
	cleanup.Tree, cleanup.DiscardFinderMetadata, cleanup.WholeTitle = "", false, true
	hidden := filepath.Join(path.Dir(raw), ".unbacked")
	writeTestMedia(t, s.root, hidden, "real hidden file")
	report = call(t, h, "POST", "/library/backup", body(), 200)
	if !strings.Contains(report, ".unbacked is missing from Jellyfin") || strings.Contains(report, `"Fingerprint"`) {
		t.Fatalf("whole-title cleanup ignored a real file: %s", report)
	}
	if err := os.Remove(filepath.Join(s.root, hidden)); err != nil {
		t.Fatal(err)
	}
	verify()
	report = call(t, h, "POST", "/library/backup", body(), 200)
	if !strings.Contains(report, `"IgnoredFiles":2`) || !strings.Contains(report, path.Dir(path.Dir(raw))) || !strings.Contains(report, compressed) {
		t.Fatalf("whole-title review did not include both folders and ignored files: %s", report)
	}
	call(t, h, "POST", "/library/remove-folder", body(), 204)
	for _, folder := range []string{compressed, path.Dir(path.Dir(raw))} {
		if _, err := os.Stat(filepath.Join(s.root, folder)); !os.IsNotExist(err) {
			t.Fatalf("whole-title cleanup left %s: %v", folder, err)
		}
	}
	ssh("", `test -f "$1"; test -f "$2"`, remoteFile, path.Join(base, raw))
}

func testRenamedBackupSSH(t *testing.T, s server, remote transferPlan, base string) {
	ctx, cancel := context.WithTimeout(t.Context(), 20*time.Second)
	defer cancel()
	const folder = "Renamed Upload"
	const source = "Feature.mp4"
	const alias = "Feature - 1080p.mp4"
	dir := path.Join("compressed/movie", folder)
	writeTestMedia(t, s.root, path.Join(dir, source), "matching")
	p, err := s.planTransfer(folder, "compressed", "movie")
	if err != nil {
		t.Fatal(err)
	}
	ids, err := s.queue.AddBatch([]jobs.Spec{s.transferSpec(transferJob{
		Folder: folder, Plan: p, File: p.Files[0], Choice: transferSelection{Name: source, DestinationName: alias},
	})})
	if err != nil {
		t.Fatal(err)
	}
	h := s.routes()
	waitForJob(t, h, ids[0])
	preview := func() uploadMatch {
		t.Helper()
		var result struct{ Renamed []uploadMatch }
		if err := json.Unmarshal([]byte(call(t, h, "POST", "/movies/transfer/preview",
			`{"folder":"Renamed Upload","tree":"compressed","library":"movie"}`, 200)), &result); err != nil {
			t.Fatal(err)
		}
		if len(result.Renamed) != 1 || result.Renamed[0].LocalName != source || result.Renamed[0].RemoteName != alias {
			t.Fatalf("renamed file comparison: %+v", result)
		}
		return result.Renamed[0]
	}
	if match := preview(); !match.Verified || match.Checking {
		t.Fatalf("new upload did not save its verification: %+v", match)
	}
	var title titleDetails
	query := url.Values{"kind": {"movie"}, "folder": {folder}}
	if err := json.Unmarshal([]byte(call(t, h, "GET", "/api/v1/library/title?"+query.Encode(), "", 200)), &title); err != nil {
		t.Fatal(err)
	}
	if len(title.Files) != 1 || title.Files[0].Local == nil || title.Files[0].Remote == nil ||
		title.Files[0].Local.Path != path.Join(dir, source) || title.Files[0].Remote.Path != path.Join(dir, alias) ||
		title.Files[0].Check == nil || !title.Files[0].Check.Verified || title.Inventories[1].Fingerprint != p.fingerprint() {
		t.Fatalf("title detail did not pair the verified rename or preserve the upload fingerprint: %+v", title)
	}
	badge := func() string {
		t.Helper()
		var result backupStatus
		if err := json.Unmarshal([]byte(call(t, h, "POST", "/library/backup", `{"kind":"movie","folder":"Renamed Upload"}`, 200)), &result); err != nil {
			t.Fatal(err)
		}
		return result.Status
	}
	if status := badge(); status != "verified" {
		t.Fatalf("renamed folder did not reuse its upload verification: %s", status)
	}
	if _, err := s.catalog.db.Exec("DELETE FROM file_copy_checks WHERE local_dir=?", dir); err != nil {
		t.Fatal(err)
	}
	waitForCopy := func(verified bool) {
		t.Helper()
		first := preview()
		if !first.Checking || first.Verified {
			t.Fatalf("claimed verification before hashing: %+v", first)
		}
		for match := preview(); ; match = preview() {
			if !match.Checking || ctx.Err() != nil {
				if match.Verified != verified || match.Checking {
					t.Fatalf("want verified=%v, got %+v (%v)", verified, match, ctx.Err())
				}
				return
			}
			time.Sleep(100 * time.Millisecond)
		}
	}
	waitForCopy(true)
	if _, err := remote.ssh(ctx, strings.NewReader("modified"), `set -eu; stamp=$(stat -c %y -- "$1"); cat > "$1"; touch -d "$stamp" -- "$1"`,
		path.Join(base, dir, alias)); err != nil {
		t.Fatal(err)
	}
	waitForCopy(false)
	if status := badge(); status == "verified" {
		t.Fatalf("stale renamed backup badge: %s", status)
	}
}

func testExactCopyComparisonSSH(t *testing.T, s server, remote transferPlan, base string) {
	ctx, cancel := context.WithTimeout(t.Context(), 15*time.Second)
	defer cancel()
	const folder = "Exact Copy"
	rel := path.Join("compressed/movie", folder, "Feature.mp4")
	writeTestMedia(t, s.root, rel, "same")
	writeRemote := func(contents string) {
		t.Helper()
		if _, err := remote.ssh(ctx, strings.NewReader(contents), `set -eu; mkdir -p -- "${1%/*}"; cat > "$1"`, path.Join(base, rel)); err != nil {
			t.Fatal(err)
		}
	}
	h := s.routes()
	wait := func(want bool) {
		t.Helper()
		for {
			var result struct{ Renamed []uploadMatch }
			if err := json.Unmarshal([]byte(call(t, h, "POST", "/movies/transfer/preview",
				`{"folder":"Exact Copy","tree":"compressed","library":"movie","compareCopies":true}`, 200)), &result); err != nil {
				t.Fatal(err)
			}
			if len(result.Renamed) != 1 || result.Renamed[0].LocalName != "Feature.mp4" || result.Renamed[0].RemoteName != "Feature.mp4" {
				t.Fatalf("missing exact-name comparison: %+v", result)
			}
			match := result.Renamed[0]
			if !match.Checking || ctx.Err() != nil {
				if match.Checking || match.Verified != want {
					t.Fatalf("want verified=%v, got %+v (%v)", want, match, ctx.Err())
				}
				return
			}
			time.Sleep(100 * time.Millisecond)
		}
	}
	writeRemote("same")
	wait(true)
	writeRemote("diff")
	wait(false)
}

func testUnbackedCleanupSSH(t *testing.T, s server, remote transferPlan, base string) {
	const folder = "Local Only [imdbid-tt1234569]"
	const alias = "Alternate Name [imdbid-tt1234569]"
	rel := path.Join("raw/movie", folder)
	writeTestMedia(t, s.root, path.Join(rel, "Feature.mkv"), "local only")
	other := path.Join("compressed/movie", alias)
	writeTestMedia(t, s.root, path.Join(other, "Feature.mp4"), "same title under a different name")
	unrelated := path.Join("compressed/movie", "Unrelated", "Feature.mp4")
	writeTestMedia(t, s.root, unrelated, "keep this title")

	h := s.routes()
	in := folderRemovalRequest{backupRequest: backupRequest{Kind: "movie", Tree: "raw", Folder: folder}, Permanent: true}
	body := func() string {
		data, err := json.Marshal(in)
		if err != nil {
			t.Fatal(err)
		}
		return string(data)
	}
	check := func(want string) backupStatus {
		t.Helper()
		var status backupStatus
		if err := json.Unmarshal([]byte(call(t, h, "POST", "/library/backup", body(), 200)), &status); err != nil {
			t.Fatal(err)
		}
		if status.Status != want {
			t.Fatalf("expected %s, got %+v", want, status)
		}
		return status
	}
	status := check("local-only")
	if len(status.Folders) != 2 || status.Folders[0] != rel || status.Folders[1] != other {
		t.Fatalf("expected both local versions in cleanup: %+v", status)
	}
	in.Fingerprint = status.Fingerprint
	call(t, h, "POST", "/library/remove-folder", body(), 409) // Backup and unbacked confirmations are distinct.
	in.WithoutBackup = true
	release, err := s.queue.ReserveFile(filepath.Join(s.root, other, "Feature.mp4"))
	if err != nil {
		t.Fatal(err)
	}
	call(t, h, "POST", "/library/remove-folder", body(), 409)
	release()

	remoteAlias := path.Join(base, "compressed/movie", alias)
	ssh := func(script string) {
		t.Helper()
		if _, err := remote.ssh(t.Context(), nil, script, remoteAlias); err != nil {
			t.Fatal(err)
		}
	}
	ssh(`mkdir -p -- "$1"`)
	call(t, h, "POST", "/library/remove-folder", body(), 409)
	if status := check("different"); status.Fingerprint != "" {
		t.Fatalf("alternate remote title offered unbacked deletion: %+v", status)
	}
	ssh(`rmdir -- "$1"`)
	writeTestMedia(t, s.root, path.Join(other, ".sidecar"), "added since confirmation")
	call(t, h, "POST", "/library/remove-folder", body(), 409)
	if _, err := os.Stat(filepath.Join(s.root, rel, "Feature.mkv")); err != nil {
		t.Fatalf("rejected cleanup touched the local copy: %v", err)
	}
	in.Fingerprint = check("local-only").Fingerprint
	call(t, h, "POST", "/library/remove-folder", body(), 204)
	if _, err := os.Stat(filepath.Join(s.root, rel)); !os.IsNotExist(err) {
		t.Fatalf("unbacked local folder still exists: %v", err)
	}
	if _, err := os.Stat(filepath.Join(s.root, other)); !os.IsNotExist(err) {
		t.Fatalf("other local version still exists: %v", err)
	}
	if _, err := os.Stat(filepath.Join(s.root, unrelated)); err != nil {
		t.Fatalf("unrelated title was not preserved: %v", err)
	}
}
