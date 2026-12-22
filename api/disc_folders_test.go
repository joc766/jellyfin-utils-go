package main

import (
	"context"
	"encoding/json"
	"net/url"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/joc766/jellyfin-utils-go/ffmpeg"
	"github.com/joc766/jellyfin-utils-go/jobs"
	"github.com/joc766/jellyfin-utils-go/makemkv"
)

const seriesFolder = "A Show (2017–2020) [imdbid-tt1234567]"
const showRoot = "raw/tv/" + seriesFolder

const testMakeMKV = `#!/bin/sh
set -eu
if [ "$1" = info ]; then
  echo 'DRV:0,2,999,1,"Optical drive","SAME_LABEL"'
  echo 'CINFO:1,0,"Blu-ray"'
  echo 'CINFO:2,0,"SAME_LABEL"'
  echo 'TINFO:1,9,0,"0:21:30"'
  echo 'TINFO:2,9,0,"0:22:30"'
  echo 'TINFO:3,9,0,"0:23:30"'
  exit 0
fi
echo "title $5" > "$6/new.mkv"
`

func stubMakeMKV(t *testing.T, s *server, script string) {
	t.Helper()
	s.live = true
	dir := t.TempDir()
	if err := os.WriteFile(filepath.Join(dir, "makemkvcon"), []byte(script), 0700); err != nil {
		t.Fatal(err)
	}
	t.Setenv("PATH", dir+":"+os.Getenv("PATH"))
}

func TestTVDiscFolders(t *testing.T) {
	s := testServer(t)
	stubMakeMKV(t, &s, testMakeMKV)
	h := s.routes()
	const dir = showRoot + "/Disc 01"
	const target = dir + "/Title 01.mkv"
	const body = `{"tool":"makemkv","action":"rip","source":"bd","titles":[1],"numbered":true,"output":"` + dir + `"}`
	next := func(n string) {
		t.Helper()
		data := call(t, h, "GET", "/disc/folders?folder="+url.QueryEscape(seriesFolder), "", 200)
		if !strings.Contains(data, `"Next":`+n) {
			t.Fatal(data)
		}
	}
	next("1")
	if _, err := os.Stat(filepath.Join(s.root, showRoot)); !os.IsNotExist(err) {
		t.Fatalf("suggestion created directory: %v", err)
	}
	call(t, h, "POST", "/queue", strings.Replace(body, "/Disc 01", "", 1), 400)
	retry := strings.TrimSuffix(body, "}") + `,"reuseDisc":true}`
	call(t, h, "POST", "/queue", retry, 400)
	// Both clients preview the same unused folder before either queues.
	var req request
	if err := json.Unmarshal([]byte(body), &req); err != nil {
		t.Fatal(err)
	}
	a, err := s.plan(t.Context(), req, false)
	if err != nil {
		t.Fatal(err)
	}
	req.Titles = []*int{new(2)}
	b, err := s.plan(t.Context(), req, false)
	if err != nil {
		t.Fatal(err)
	}
	gate := make(chan struct{})
	if _, err := s.queue.Add("hold", func(ctx context.Context, _ func(ffmpeg.ProgressState, *makemkv.Progress)) error {
		select {
		case <-gate:
			return nil
		case <-ctx.Done():
			return ctx.Err()
		}
	}); err != nil {
		t.Fatal(err)
	}
	ids, err := s.queue.AddBatch(a.specs)
	if err != nil {
		t.Fatal(err)
	}
	next("2")
	if _, err := s.queue.AddBatch(b.specs); err == nil {
		t.Fatal("mixed two batches in the same new TV folder")
	}
	call(t, h, "POST", "/preview", strings.Replace(body, "[1]", "[3]", 1), 400)
	close(gate)
	waitForJob(t, h, ids[0])
	next("2")
	call(t, h, "POST", "/queue", strings.Replace(body, "[1]", "[3]", 1), 400)
	call(t, h, "POST", "/queue", retry, 400)
	var p plan
	if err := json.Unmarshal([]byte(call(t, h, "POST", "/preview", retry, 200)), &p); err != nil || len(p.Existing) != 1 {
		t.Fatal(err, p.Existing)
	}
	confirmed := func(p plan) string {
		files, _ := json.Marshal(p.Existing)
		revs, _ := json.Marshal(p.Revisions)
		return strings.TrimSuffix(retry, "}") + `,"replace":` + string(files) + `,"replaceRevisions":` + string(revs) + `}`
	}
	writeTestMedia(t, s.root, target, "changed after preview")
	call(t, h, "POST", "/queue", confirmed(p), 400)
	if data, _ := os.ReadFile(filepath.Join(s.root, target)); string(data) != "changed after preview" {
		t.Fatal("overwrote a changed file")
	}
	if err := json.Unmarshal([]byte(call(t, h, "POST", "/preview", retry, 200)), &p); err != nil {
		t.Fatal(err)
	}
	queueAndWait(t, h, confirmed(p))
	// A stale new-folder plan must also fail at execution time.
	if err := b.specs[0].Run(t.Context(), func(ffmpeg.ProgressState, *makemkv.Progress) {}); err == nil {
		t.Fatal("reused an existing directory")
	}
}

func TestDiscWorkspaceAndCorrections(t *testing.T) {
	root := t.TempDir()
	db := catalogPath(t.TempDir(), root)
	const dir = showRoot + "/Disc 01"
	const source = dir + "/Title 01.mkv"
	const scan = `{"tool":"makemkv","action":"info"}`
	const rip = `{"tool":"makemkv","source":"bd","action":"rip","titles":[1,2],"scanID":1,"numbered":true,"output":"` + dir + `"}`
	t.Run("queue", func(t *testing.T) {
		s := catalogServer(t, root, db)
		stubMakeMKV(t, &s, testMakeMKV)
		h := s.routes()
		queueAndWait(t, h, scan)
		queueAndWait(t, h, rip)
	})
	s := catalogServer(t, root, db)
	stubMakeMKV(t, &s, testMakeMKV)
	h := s.routes()
	if data := call(t, h, "GET", "/disc/latest", "", 200); !strings.Contains(data, dir) || !strings.Contains(data, "SAME_LABEL") {
		t.Fatal(data)
	}
	inventory := func() []rawTitle {
		t.Helper()
		var titles []rawTitle
		err := json.Unmarshal([]byte(call(t, h, "GET", "/organize?root="+url.QueryEscape(showRoot), "", 200)), &titles)
		if err != nil || len(titles) != 2 {
			t.Fatal(err, titles)
		}
		return titles
	}
	files := inventory()
	if files[0].Duration != "0:21:30" || files[0].ScanID != 1 || !files[1].Pending {
		t.Fatal(files)
	}
	if data := call(t, h, "GET", "/movies", "", 200); !strings.Contains(data, `"`+seriesFolder+`":2`) {
		t.Fatal(data)
	}
	move := func(input, rev string, n, code int) {
		t.Helper()
		data, _ := json.Marshal(classification{Input: input, Revision: rev, Role: "episode", Season: 2, Episode: n})
		call(t, h, "POST", "/organize", string(data), code)
	}
	rev := files[0].Revision
	move(source, "stale", 3, 409)
	move(source, rev, 3, 200)
	const first = showRoot + "/Season 02/A Show S02E03.mkv"
	const second = showRoot + "/Season 02/A Show S02E04.mkv"
	move(first, "", 4, 409)
	for _, name := range []string{first, second} {
		release, err := s.queue.ReserveFile(filepath.Join(root, name))
		if err != nil {
			t.Fatal(err)
		}
		move(first, rev, 4, 409)
		release()
	}
	s.recordOutput(&jobs.Media{Input: first, Output: "compressed/tv/" + seriesFolder + "/old.mp4"})
	move(first, rev, 4, 200)
	move(files[1].Path, files[1].Revision, 4, 409)
	got := inventory()[1]
	if got.Path != second || got.Pending || got.ScanID != 1 || got.Origin != source || got.Duration != "0:21:30" || !strings.HasSuffix(got.Output, "old.mp4") {
		t.Fatal(got)
	}
	queueAndWait(t, h, scan)
	call(t, h, "POST", "/queue", strings.Replace(rip, "Disc 01", "Disc 02", 1), 400)
	if data := call(t, h, "GET", "/disc/latest", "", 200); strings.Contains(data, dir) {
		t.Fatal("repeated label restored previous disc")
	}
	if data := call(t, h, "GET", "/movies", "", 200); !strings.Contains(data, `"`+seriesFolder+`":1`) {
		t.Fatal(data)
	}
}

func TestLegacyDiscWorkspace(t *testing.T) {
	s := catalogServer(t, t.TempDir(), filepath.Join(t.TempDir(), "library.sqlite"))
	root := "raw/movie/" + exampleFolder
	source := root + "/Title 00.mkv"
	writeTestMedia(t, s.root, source, "previous rip")
	scan := jobs.State{ID: 1, Label: "MakeMKV · info · disc:0", Status: "completed", MakeMKV: &makemkv.Progress{Disc: "FIRST"}}
	rip := jobs.State{ID: 2, Label: "MakeMKV · rip · disc:0 · title 0 · " + root, Status: "completed", Media: &jobs.Media{Output: source}}
	if err := s.catalog.saveJobs([]jobs.State{scan, rip}); err != nil {
		t.Fatal(err)
	}
	h := s.routes()
	if data := call(t, h, "GET", "/disc/latest", "", 200); !strings.Contains(data, source) || !strings.Contains(data, `"ScanID":0`) {
		t.Fatal(data)
	}
	scan.ID = 3
	if err := s.catalog.saveJobs([]jobs.State{scan}); err != nil {
		t.Fatal(err)
	}
	if data := call(t, h, "GET", "/disc/latest", "", 200); strings.Contains(data, source) {
		t.Fatal("repeated label picked up old files")
	}
}
