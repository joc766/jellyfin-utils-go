package main

import (
	"context"
	"encoding/json"
	"net/url"
	"os"
	"os/exec"
	"path"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/joc766/jellyfin-utils-go/ffmpeg"
	"github.com/joc766/jellyfin-utils-go/jobs"
	"github.com/joc766/jellyfin-utils-go/makemkv"
)

func TestTransferPlan(t *testing.T) {
	s := catalogServer(t, t.TempDir(), filepath.Join(t.TempDir(), "catalog.sqlite"))
	host, base := "jellyfin.example", "/srv/jellyfin"
	if err := s.preferences().save(settingsUpdate{JellyfinHost: &host, JellyfinBase: &base}); err != nil {
		t.Fatal(err)
	}
	dir := "compressed/movie/" + exampleFolder
	feature := dir + "/" + exampleFolder + ".mp4"
	writeTestMedia(t, s.root, feature, "video")
	writeTestMedia(t, s.root, dir+"/extras/Interview.mp4", "extra")
	writeTestMedia(t, s.root, dir+"/.encoding-partial/temp.mp4", "partial")
	writeTestMedia(t, s.root, "raw/movie/"+exampleFolder+"/Title 01.mkv", "raw")
	if err := s.catalog.edit(exampleFolder, func(m *movie) { m.HasPoster = true }); err != nil {
		t.Fatal(err)
	}
	if _, err := s.catalog.db.Exec("UPDATE movies SET poster=? WHERE folder=?", []byte("\xff\xd8\xffposter"), exampleFolder); err != nil {
		t.Fatal(err)
	}
	p, err := s.planTransfer(exampleFolder, "compressed", "movie")
	if err != nil || p.Destination != base+"/"+dir || len(p.Files) != 2 {
		t.Fatalf("unexpected package: %+v, %v", p, err)
	}
	writeTestMedia(t, s.root, feature, "changed video")
	in, err := json.Marshal(map[string]string{"folder": exampleFolder, "fingerprint": p.fingerprint(), "tree": "compressed", "library": "movie"})
	if err != nil {
		t.Fatal(err)
	}
	call(t, s.routes(), "POST", "/movies/transfer", string(in), 409)
	writeTestMedia(t, s.root, dir+"/poster.png", "local poster")
	p, err = s.planTransfer(exampleFolder, "compressed", "movie")
	if err != nil || len(p.Files) != 3 || p.Files[2].Name != "poster.png" || p.Files[2].CachedPoster {
		t.Fatalf("local artwork should be transferable: %+v, %v", p, err)
	}
	p, err = s.planTransfer(exampleFolder, "raw", "movie")
	if err != nil || len(p.Files) != 1 || p.Files[0].Name != "Title 01.mkv" || p.Destination != base+"/raw/movie/"+exampleFolder {
		t.Fatalf("unexpected raw inventory: %+v, %v", p, err)
	}
}

// Uses a private mktemp directory on the opt-in SSH host. No Jellyfin
// directories or local media are read or written.
func TestTransferSSH(t *testing.T) {
	host := os.Getenv("PANEL_TEST_SSH_HOST")
	if host == "" {
		t.Skip("set PANEL_TEST_SSH_HOST to test an isolated transfer over SSH")
	}
	remote := transferPlan{Host: host}
	ctx, cancel := context.WithTimeout(t.Context(), time.Minute)
	defer cancel()
	base, err := remote.ssh(ctx, nil, `mktemp -d /tmp/media-manager-test.XXXXXXXXXX`)
	if err != nil {
		t.Fatal(err)
	}
	if !strings.HasPrefix(base, "/tmp/media-manager-test.") || path.Dir(base) != "/tmp" || len(base) != len("/tmp/media-manager-test.")+10 {
		t.Fatalf("unexpected remote test directory %q", base)
	}
	t.Cleanup(func() {
		ctx, cancel := context.WithTimeout(context.Background(), 12*time.Second)
		defer cancel()
		if _, err := remote.ssh(ctx, nil, `rm -rf -- "$1"`, base); err != nil {
			t.Error(err)
		}
	})
	if _, err := remote.ssh(ctx, nil, `mkdir -p -- "$1"; chmod g+s -- "${1%/*}"`, path.Join(base, "compressed/movie")); err != nil {
		t.Fatal(err)
	}
	localRoot, database := t.TempDir(), filepath.Join(t.TempDir(), "catalog.sqlite")
	s := catalogServer(t, localRoot, database)
	if err := s.preferences().save(settingsUpdate{JellyfinHost: &host, JellyfinBase: &base}); err != nil {
		t.Fatal(err)
	}
	dir := "compressed/movie/" + exampleFolder
	name := "A Film's Feature.mp4"
	writeTestMedia(t, s.root, dir+"/"+name, "video bytes")
	p, err := s.planTransfer(exampleFolder, "compressed", "movie")
	if err != nil {
		t.Fatal(err)
	}
	choice := transferSelection{Name: name, DestinationName: exampleFolder + " - 1080p.mp4"}
	upload := transferJob{Folder: exampleFolder, Plan: p, File: p.Files[0], Choice: choice}
	// Seed an interrupted rsync payload, then ensure cancelling a retry
	// preserves the same staged bytes and reports the existing offset.
	stage := s.transferStage(exampleFolder, p, p.Files[0], path.Join(p.Destination, choice.DestinationName))
	if _, err := remote.ssh(ctx, strings.NewReader("video"), `set -eu; mkdir -m 700 -- "$1"; test "$(stat -c %a -- "$1")" = 2700; cat > "$1/file"`, stage); err != nil {
		t.Fatal(err)
	}
	interrupted, stop := context.WithCancel(ctx)
	defer stop()
	var initial int64
	err = s.sendFile(interrupted, upload, func(state ffmpeg.ProgressState, _ *makemkv.Progress) {
		if state.TransferPhase == "resuming" {
			initial = state.TotalSize
			stop()
		}
	})
	if err == nil {
		t.Fatal("interrupted transfer reported success")
	}
	partial, err := remote.ssh(ctx, nil, `test ! -e "$1" && cat -- "$2/file"`, p.Destination, stage)
	if err != nil || partial != "video" || initial != 5 {
		t.Fatalf("cancellation lost the partial: %q offset %d: %v", partial, initial, err)
	}
	checkUnverified := func() {
		t.Helper()
		checks, err := s.catalog.copyChecks(ctx, p, p.Destination, dir)
		if err != nil || len(checks) != 0 {
			t.Fatalf("an interrupted or invalid upload left a verification record: %+v, %v", checks, err)
		}
	}
	checkUnverified()
	if _, err := remote.ssh(ctx, strings.NewReader("wrong bytes"), `cat > "$1/file"`, stage); err != nil {
		t.Fatal(err)
	}
	err = s.sendFile(ctx, upload, func(ffmpeg.ProgressState, *makemkv.Progress) {})
	if err == nil || !strings.Contains(err.Error(), "checksum did not match") {
		t.Fatalf("full-size invalid partial: %v", err)
	}
	checkUnverified()
	if _, err := remote.ssh(ctx, strings.NewReader("video"), `set -eu; test ! -e "$1/file"; cat > "$1/file"`, stage); err != nil {
		t.Fatal(err)
	}
	h := s.routes()
	body := func(choice transferSelection) string {
		t.Helper()
		in, err := json.Marshal(map[string]any{
			"folder": exampleFolder, "fingerprint": p.fingerprint(), "tree": "compressed", "library": "movie",
			"files": []transferSelection{choice},
		})
		if err != nil {
			t.Fatal(err)
		}
		return string(in)
	}
	queue := func(choice transferSelection) string {
		t.Helper()
		var result struct{ TaskID int }
		if err := json.Unmarshal([]byte(call(t, h, "POST", "/movies/transfer", body(choice), 200)), &result); err != nil {
			t.Fatal(err)
		}
		if result.TaskID == 0 {
			t.Fatal("transfer job not queued")
		}
		return call(t, h, "GET", "/progress?taskID="+strconv.Itoa(result.TaskID), "", 200)
	}
	if _, err := remote.ssh(ctx, strings.NewReader("original DVD"), `mkdir -p -- "$1"; cat > "$2"`, p.Destination, path.Join(p.Destination, name)); err != nil {
		t.Fatal(err)
	}
	checkVideoRange(t, h, "remote", path.Join(dir, name), "original DVD")
	readRemote := func(name, expected string) {
		t.Helper()
		out, err := remote.ssh(ctx, nil, `cat -- "$1"`, path.Join(p.Destination, name))
		if err != nil || out != expected {
			t.Fatalf("unexpected remote file: %q %v", out, err)
		}
	}
	if data := call(t, h, "POST", "/movies/transfer/preview", body(choice), 200); !strings.Contains(data, strconv.Quote(name)) {
		t.Fatal(data)
	}
	if done := queue(choice); !strings.Contains(done, `"Status":"completed"`) {
		t.Fatal(done)
	}
	readRemote(choice.DestinationName, "video bytes")
	localInfo, err := os.Stat(filepath.Join(s.root, dir, name))
	if err != nil {
		t.Fatal(err)
	}
	metadata, err := remote.ssh(ctx, nil, `stat -c '%a:%Y' -- "$1"`, path.Join(p.Destination, choice.DestinationName))
	if want := "664:" + strconv.FormatInt(localInfo.ModTime().Unix(), 10); err != nil || metadata != want {
		t.Fatalf("upload metadata = %q, want %q: %v", metadata, want, err)
	}
	if _, err := remote.ssh(ctx, nil, `test ! -e "$1"`, stage); err != nil {
		t.Fatal("published upload left its staging directory", err)
	}
	readRemote(name, "original DVD")
	replacement := transferSelection{Name: name, DestinationName: name}
	if done := queue(replacement); !strings.Contains(done, `"Status":"failed"`) {
		t.Fatal(done)
	}
	existing, err := p.remoteFiles(ctx)
	if err != nil {
		t.Fatal(err)
	}
	for _, file := range existing {
		if file.Name == name {
			replacement.ReplaceRevision = file.Revision
		}
	}
	stale := replacement
	stale.ReplaceRevision += "-stale"
	if done := queue(stale); !strings.Contains(done, `"Status":"failed"`) {
		t.Fatal(done)
	}
	if done := queue(replacement); !strings.Contains(done, `"Status":"completed"`) {
		t.Fatal(done)
	}
	readRemote(name, "video bytes")
	out, err := remote.ssh(ctx, nil, `find "$1" -path '*/.media-manager-replaced.*/*' -type f -exec cat -- {} +`, base)
	if err != nil || out != "original DVD" {
		t.Fatalf("replacement was not backed up: %q %v", out, err)
	}

	show := "Example Show"
	episode := "Season 01/Example Show S01E02.mkv"
	writeTestMedia(t, s.root, path.Join("raw/tv", show, episode), "episode bytes")
	if _, err := remote.ssh(ctx, nil, `mkdir -p -- "$1"`, path.Join(base, "raw/tv")); err != nil {
		t.Fatal(err)
	}
	raw, err := s.planTransfer(show, "raw", "tv")
	if err != nil || len(raw.Files) != 1 {
		t.Fatalf("unexpected TV inventory: %+v %v", raw, err)
	}
	if err := s.sendFile(ctx, transferJob{
		Folder: show, Plan: raw, File: raw.Files[0],
		Choice: transferSelection{Name: episode, DestinationName: path.Base(episode)},
	}, func(ffmpeg.ProgressState, *makemkv.Progress) {}); err != nil {
		t.Fatal(err)
	}
	out, err = remote.ssh(ctx, nil, `cat -- "$1"`, path.Join(raw.Destination, episode))
	if err != nil || out != "episode bytes" {
		t.Fatalf("unexpected raw TV episode: %q %v", out, err)
	}
	checks, err := s.catalog.copyChecks(ctx, raw, raw.Destination, path.Join("raw/tv", show))
	if err != nil || len(checks) != 1 || !checks[0].Verified || len(checks[0].Checksum) != 64 {
		t.Fatalf("same-name upload verification: %+v %v", checks, err)
	}
	if status := call(t, h, "POST", "/library/backup", `{"kind":"tv","folder":"Example Show"}`, 200); !strings.Contains(status, `"Status":"verified"`) {
		t.Fatalf("same-name folder did not reuse upload verification: %s", status)
	}

	blockQueue := func(q *jobs.Queue) int {
		t.Helper()
		id, err := q.Add("hold worker", func(ctx context.Context, _ func(ffmpeg.ProgressState, *makemkv.Progress)) error {
			<-ctx.Done()
			return ctx.Err()
		})
		if err != nil {
			t.Fatal(err)
		}
		return id
	}
	stageJob := func(server server, destinationName string) (int, string) {
		t.Helper()
		item := transferJob{Folder: show, Plan: raw, File: raw.Files[0], Choice: transferSelection{Name: episode, DestinationName: destinationName}}
		dest := path.Join(raw.Destination, path.Dir(episode), destinationName)
		stage := server.transferStage(show, raw, item.File, dest)
		if _, err := remote.ssh(ctx, strings.NewReader("episode"), `set -eu; mkdir -m 700 -- "$1"; cat > "$1/file"`, stage); err != nil {
			t.Fatal(err)
		}
		ids, err := server.queue.AddBatch([]jobs.Spec{server.transferSpec(item)})
		if err != nil {
			t.Fatal(err)
		}
		call(t, server.routes(), "POST", "/tasks/"+strconv.Itoa(ids[0])+"/pause", "", 204)
		return ids[0], stage
	}
	blockQueue(s.queue)
	savedID, savedStage := stageJob(s, "Resume after restart.mkv")
	s.queue.Shutdown()
	restarted := catalogServer(t, localRoot, database)
	reopened := restarted.routes()
	if state := <-restarted.queue.Subscribe(ctx, savedID); state.Status != "paused" || !state.CanPause {
		t.Fatal(state)
	}
	call(t, reopened, "POST", "/tasks/"+strconv.Itoa(savedID)+"/resume", "", 204)
	waitForJob(t, reopened, savedID)
	if _, err := remote.ssh(ctx, nil, `test ! -e "$1" && test "$(cat -- "$2")" = 'episode bytes'`,
		savedStage, path.Join(raw.Destination, path.Dir(episode), "Resume after restart.mkv")); err != nil {
		t.Fatal(err)
	}
	blocker := blockQueue(restarted.queue)
	cancelID, cancelledStage := stageJob(restarted, "Discard this upload.mkv")
	call(t, reopened, "DELETE", "/tasks/"+strconv.Itoa(cancelID), "", 204)
	progress := call(t, reopened, "GET", "/progress?taskID="+strconv.Itoa(cancelID), "", 200)
	if !strings.Contains(progress, `"Status":"cancelled"`) {
		t.Fatal(progress)
	}
	if _, err := remote.ssh(ctx, nil, `test ! -e "$1" && test ! -e "$2"`,
		cancelledStage, path.Join(raw.Destination, path.Dir(episode), "Discard this upload.mkv")); err != nil {
		t.Fatal(err)
	}
	restarted.queue.Cancel(blocker)

	const remoteShow = "Remote Series (2020) [imdbid-tt7654321]"
	const localShow = "Remote Series- (2020) [imdbid-tt7654321]"
	const showPoster = "\xff\xd8\xffportrait"
	tvFolder := path.Join(base, "compressed/tv", remoteShow)
	if _, err := remote.ssh(ctx, strings.NewReader("existing episode"), `mkdir -p -- "$1"; cat > "$1/Episode.mp4"`, tvFolder); err != nil {
		t.Fatal(err)
	}
	if _, err := restarted.catalog.db.Exec("INSERT INTO library_posters(imdb,poster) VALUES(?,?)", "tt7654321", []byte(showPoster)); err != nil {
		t.Fatal(err)
	}
	if got := call(t, reopened, "GET", "/library/poster?imdb=tt7654321", "", 200); got != showPoster {
		t.Fatalf("cached TV poster: %q", got)
	}
	offline := restarted
	offline.root = filepath.Join(localRoot, "unmounted")
	posterAPI := offline.routes()
	if _, err := remote.ssh(ctx, nil, `test ! -e "$1/poster.jpg"`, tvFolder); err != nil {
		t.Fatal("caching uploaded the poster:", err)
	}
	posterStatus := func(art string) posterUploadStatus {
		t.Helper()
		var status posterUploadStatus
		data := call(t, posterAPI, "GET", "/library/poster-status?kind=tv&folder="+url.QueryEscape(localShow)+"&art="+art, "", 200)
		if err := json.Unmarshal([]byte(data), &status); err != nil {
			t.Fatal(err)
		}
		return status
	}
	status := posterStatus("poster")
	if status.Uploaded || status.Replace || status.Fingerprint == "" || status.Destination != path.Join("compressed/tv", remoteShow, "poster.jpg") {
		t.Fatalf("unexpected poster status: %+v", status)
	}
	var comparison struct {
		Fingerprint     string
		Files, Existing []transferFile
	}
	requestBody := `{"folder":"` + localShow + `","remoteFolder":"` + remoteShow + `","tree":"compressed","library":"tv"}`
	if err := json.Unmarshal([]byte(call(t, reopened, "POST", "/movies/transfer/preview", requestBody, 200)), &comparison); err != nil {
		t.Fatal(err)
	}
	if len(comparison.Files) != 0 || len(comparison.Existing) != 1 || comparison.Existing[0].Name != "Episode.mp4" {
		t.Fatalf("unexpected comparison: %+v", comparison)
	}
	queuePoster := func(art string, status posterUploadStatus, replace bool, want int) int {
		t.Helper()
		body, err := json.Marshal(map[string]any{
			"folder": localShow, "kind": "tv", "art": art, "fingerprint": status.Fingerprint, "replace": replace,
		})
		if err != nil {
			t.Fatal(err)
		}
		data := call(t, posterAPI, "POST", "/library/poster-upload", string(body), want)
		if want != 200 {
			return 0
		}
		var result struct{ TaskID int }
		if err := json.Unmarshal([]byte(data), &result); err != nil || result.TaskID == 0 {
			t.Fatalf("queue poster: %s, %v", data, err)
		}
		return result.TaskID
	}
	blocker = blockQueue(restarted.queue)
	posterID := queuePoster("poster", status, false, 200)
	if _, err := restarted.catalog.db.Exec("UPDATE library_posters SET poster=? WHERE imdb=?", []byte("\xff\xd8\xffanother"), "tt7654321"); err != nil {
		t.Fatal(err)
	}
	restarted.queue.Cancel(blocker)
	waitForJob(t, reopened, posterID)
	if out, err := remote.ssh(ctx, nil, `cat -- "$1/poster.jpg"`, tvFolder); err != nil || out != showPoster {
		t.Fatalf("remote TV poster: %q %v", out, err)
	}
	for _, folder := range []string{localShow, remoteShow} {
		if _, err := os.Stat(filepath.Join(localRoot, "compressed/tv", folder)); !os.IsNotExist(err) {
			t.Fatalf("upload created a media folder for a cache-only poster: %v", err)
		}
	}
	status = posterStatus("poster")
	if status.Uploaded || !status.Replace {
		t.Fatalf("different Jellyfin poster did not require confirmation: %+v", status)
	}
	queuePoster("poster", status, false, 409)
	replacementPosterID := queuePoster("poster", status, true, 200)
	waitForJob(t, reopened, replacementPosterID)
	if status := posterStatus("poster"); !status.Uploaded {
		t.Fatalf("uploaded poster status: %+v", status)
	}
	const wide = "\xff\xd8\xfflandscape"
	if err := restarted.catalog.saveArtwork(ctx, "tt7654321", "thumb", "/Wide.jpg", []byte(wide)); err != nil {
		t.Fatal(err)
	}
	status = posterStatus("thumb")
	if status.Replace || status.Uploaded || status.Destination != path.Join("compressed/tv", remoteShow, "thumb.jpg") {
		t.Fatalf("preview for an independent Thumb: %+v", status)
	}
	waitForJob(t, reopened, queuePoster("thumb", status, false, 200))
	if status := posterStatus("thumb"); !status.Uploaded {
		t.Fatalf("uploaded thumb status: %+v", status)
	}
	if out, err := remote.ssh(ctx, nil, `cat -- "$1/thumb.jpg"; test ! -e "$1/backdrop.jpg"; test -f "$1/poster.jpg"`, tvFolder); err != nil || out != wide {
		t.Fatalf("remote TV thumb: %q %v", out, err)
	}

	source := path.Join(dir, "Source.mp4")
	local := filepath.Join(localRoot, source)
	if out, err := exec.CommandContext(ctx, "ffmpeg", "-nostdin", "-v", "error", "-f", "lavfi", "-i",
		"color=c=blue:s=160x90:d=1", "-c:v", "libx264", local).CombinedOutput(); err != nil {
		t.Fatalf("generate clip: %s: %v", out, err)
	}
	details, err := restarted.inspectDetails(ctx, source, false, false)
	if err != nil || !strings.Contains(string(details.Probe), `"h264"`) {
		t.Fatalf("local probe: %+v %v", details, err)
	}
	if err := restarted.catalog.saveFileDetails("local:"+source, details.Revision, details.Probe, &ffmpeg.Options{Preset: "slow"}); err != nil {
		t.Fatal(err)
	}
	plan, err := restarted.planTransfer(exampleFolder, "compressed", "movie")
	if err != nil {
		t.Fatal(err)
	}
	var clip transferFile
	for _, file := range plan.Files {
		if file.Name == "Source.mp4" {
			clip = file
		}
	}
	choice = transferSelection{Name: "Source.mp4", DestinationName: "Verified copy.mp4"}
	ids, err := restarted.queue.AddBatch([]jobs.Spec{restarted.transferSpec(transferJob{Folder: exampleFolder, Plan: plan, File: clip, Choice: choice})})
	if err != nil {
		t.Fatal(err)
	}
	waitForJob(t, reopened, ids[0])
	copyPath := path.Join(dir, choice.DestinationName)
	remoteDetails, err := restarted.inspectDetails(ctx, copyPath, true, false)
	if err != nil || len(remoteDetails.Probe) == 0 || remoteDetails.Encoding == nil || remoteDetails.Encoding.Preset != "slow" {
		t.Fatalf("verified upload details: %+v %v", remoteDetails, err)
	}
	listing := call(t, reopened, "GET", "/remote/files?dir="+url.QueryEscape(dir), "", 200)
	if !strings.Contains(listing, "Verified copy.mp4") {
		t.Fatal(listing)
	}
	payload, err := json.Marshal(map[string]string{"path": copyPath, "revision": remoteDetails.Revision})
	if err != nil {
		t.Fatal(err)
	}
	var download struct{ TaskID int }
	if err := json.Unmarshal([]byte(call(t, reopened, "POST", "/remote/download", string(payload), 200)), &download); err != nil {
		t.Fatal(err)
	}
	waitForJob(t, reopened, download.TaskID)
	downloaded, err := restarted.inspectDetails(ctx, copyPath, false, false)
	if err != nil || downloaded.Encoding == nil || downloaded.Bytes != details.Bytes {
		t.Fatalf("download details: %+v %v", downloaded, err)
	}
	call(t, reopened, "POST", "/remote/download", string(payload), 409)
	if _, err := remote.ssh(ctx, nil, `touch -d 2000-01-01 -- "$1"`, path.Join(base, copyPath)); err != nil {
		t.Fatal(err)
	}
	changed, err := restarted.inspectDetails(ctx, copyPath, true, false)
	if err != nil || len(changed.Probe) != 0 || changed.Encoding != nil {
		t.Fatalf("stale remote metadata: %+v %v", changed, err)
	}
	probed, err := restarted.inspectDetails(ctx, copyPath, true, true)
	if err != nil || len(probed.Probe) == 0 || probed.Encoding != nil {
		t.Fatalf("remote probe: %+v %v", probed, err)
	}
	removal := func(revision string, status int) string {
		t.Helper()
		data, err := json.Marshal(removeMediaRequest{Side: "remote", Path: copyPath, Revision: revision, Permanent: true})
		if err != nil {
			t.Fatal(err)
		}
		return call(t, reopened, "DELETE", "/library/file", string(data), status)
	}
	removal(remoteDetails.Revision, 409)
	removal(probed.Revision, 204)
	if _, err := remote.ssh(ctx, nil, `test ! -e "$1" && test -z "$(find "$2" -name '.media-manager-removed.*' -print)"`,
		path.Join(base, copyPath), path.Join(base, "compressed")); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(filepath.Join(localRoot, copyPath)); err != nil {
		t.Fatal("local copy was affected by remote removal:", err)
	}
	browse := call(t, reopened, "GET", "/library/titles?side=remote&kind=movie", "", 200)
	if !strings.Contains(browse, exampleFolder) {
		t.Fatal(browse)
	}
	t.Run("backup badge", func(t *testing.T) {
		testBackupBadgeSSH(t, restarted, remote, base)
	})
	t.Run("renamed backup", func(t *testing.T) {
		testRenamedBackupSSH(t, restarted, remote, base)
	})
	t.Run("exact copy comparison", func(t *testing.T) {
		testExactCopyComparisonSSH(t, restarted, remote, base)
	})
	t.Run("local-only versions", func(t *testing.T) {
		const title = "A Film, Again (2024) [imdbid-tt9234567]"
		raw := path.Join("raw/movie", title)
		compressed := path.Join("compressed/movie", title)
		writeTestMedia(t, localRoot, raw+"/Feature.mkv", "local raw")
		writeTestMedia(t, localRoot, compressed+"/Feature.mp4", "local compressed")
		writeTestMedia(t, localRoot, compressed+"/thumb.jpg", "artwork")
		writeTestMedia(t, localRoot, compressed+"/.encoding-stage/Incomplete.mp4", "partial")
		if _, err := remote.ssh(ctx, nil, `mkdir -p -- "$1" "$2"; echo remote > "$1/Feature.mkv"; touch "$2/poster.jpg"`,
			path.Join(base, raw), path.Join(base, compressed)); err != nil {
			t.Fatal(err)
		}
		check := func(want missingVideos) {
			t.Helper()
			var result map[string]missingVideos
			data := call(t, reopened, "GET", "/library/local-only?kind=movie", "", 200)
			if err := json.Unmarshal([]byte(data), &result); err != nil || result[title] != want {
				t.Fatalf("want %+v, got %s: %v", want, data, err)
			}
		}
		check(missingVideos{Compressed: 1})
		if _, err := remote.ssh(ctx, nil, `echo remote > "$1/Feature.mp4"`, path.Join(base, compressed)); err != nil {
			t.Fatal(err)
		}
		check(missingVideos{})
	})
	t.Run("unbacked folder cleanup", func(t *testing.T) {
		testUnbackedCleanupSSH(t, restarted, remote, base)
	})
	t.Run("media tag backfill", func(t *testing.T) {
		const title = "A Film's Cut (2024) [imdbid-tt9234569]"
		rel := path.Join("compressed/movie", title, title+".mp4")
		file := filepath.Join(localRoot, rel)
		if err := os.MkdirAll(filepath.Dir(file), 0755); err != nil {
			t.Fatal(err)
		}
		if err := exec.CommandContext(t.Context(), "ffmpeg", "-v", "error", "-f", "lavfi", "-i", "color=s=320x180:d=1", file).Run(); err != nil {
			t.Fatal(err)
		}
		in, err := os.Open(file)
		if err != nil {
			t.Fatal(err)
		}
		defer in.Close()
		dest := path.Join(base, rel)
		if _, err := remote.ssh(t.Context(), in, `mkdir -p "$1" && cat > "$2"`, path.Dir(dest), dest); err != nil {
			t.Fatal(err)
		}
		restarted.backfillTags(t.Context())
		for _, key := range []string{"local:" + rel, remoteKey(remote, dest)} {
			var height int
			if err := restarted.catalog.db.QueryRow("SELECT height FROM media_tags WHERE location=? AND role='feature'", key).Scan(&height); err != nil || height != 180 {
				t.Errorf("%s: height=%d err=%v", key, height, err)
			}
		}
	})
}

func TestScanRsyncProgress(t *testing.T) {
	var updates []ffmpeg.ProgressState
	output := "sending incremental file list\n\r   524,288  12%  0.00kB/s    0:00:00\r   1,048,576  25%  2.00MB/s    0:00:01\r   2,097,152  50%  512.00kB/s    0:00:02\n"
	err := scanRsyncProgress(strings.NewReader(output), 4<<20, 512<<10, func(p ffmpeg.ProgressState, _ *makemkv.Progress) {
		updates = append(updates, p)
	})
	if err != nil || len(updates) != 2 || updates[0].TotalSize != 1<<20 || updates[0].TransferBytesPerSecond != 2<<20 ||
		updates[1].Percent != 50 || updates[1].TransferBytesPerSecond != 512<<10 {
		t.Fatalf("unexpected rsync progress: %+v, %v", updates, err)
	}
}
