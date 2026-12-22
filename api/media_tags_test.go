package main

import (
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestMediaTags(t *testing.T) {
	for _, tc := range []struct {
		name, label string
		height      int
	}{
		{exampleFolder + ".mkv", "Main feature", 0},
		{exampleFolder + " - 1080p.mp4", "Main feature", 1080},
		{exampleFolder + "-trailer.mp4", "Trailer", 0},
		{"extras/Intro - 480p.mp4", "Special feature · Intro", 480},
		{"extras/Trailer.mkv", "Special feature · Trailer", 0},
		{"thumb.jpg", "Thumbnail", 0}, {"poster.jpg", "Poster", 0},
		{"Disc 04/Title 01.mkv", "Disc 04 · Title 01", 0},
		{"C7_t05.mkv", "Title 05", 0},
	} {
		tag := inferTag("movie", exampleFolder, tc.name)
		if tag == nil || tag.Label != tc.label || tag.Height != tc.height {
			t.Errorf("%s: %+v", tc.name, tag)
		}
	}
	s := catalogServer(t, t.TempDir(), filepath.Join(t.TempDir(), "catalog.sqlite"))
	root := "local:raw/tv"
	name := "Season 00/A Show - S00E03 - Previously.mkv"
	location := root + "/A Show/" + name
	if err := s.catalog.saveFileDetails(location, "v1", json.RawMessage(`{"streams":[{"codec_type":"video","height":720}]}`), nil); err != nil {
		t.Fatal(err)
	}
	s.catalog.tagLibrary(root, "tv", []transferFile{{Name: "A Show/" + name, Revision: "v1"}})
	var label string
	if err := s.catalog.db.QueryRow(`SELECT label FROM media_tags WHERE location=? AND season=0 AND episode=3 AND height=720`, location).Scan(&label); err != nil || label != "S00E03" {
		t.Fatalf("%s %v", label, err)
	}
	for _, rev := range []string{"v1", "v2"} {
		files := []transferFile{{Name: name, Revision: rev}}
		s.catalog.tagFiles(root+"/A Show", "tv", "A Show", files)
		tag := files[0].Tag
		if tag == nil || tag.Label != label || (tag.Height == 720) != (rev == "v1") {
			t.Fatalf("%s: %+v", rev, tag)
		}
	}
}

func TestRenameVersionTag(t *testing.T) {
	s := catalogServer(t, t.TempDir(), filepath.Join(t.TempDir(), "catalog.sqlite"))
	base := exampleFolder + "/" + exampleFolder
	raw := "raw/movie/" + base + ".mkv"
	output := "compressed/movie/" + base + " - two pass.mp4"
	target := "compressed/movie/" + base + " - 1080p Grain.mp4"
	writeTestMedia(t, s.root, raw, "reference")
	writeTestMedia(t, s.root, output, "encoded")
	rawEntry, err := s.localCopyEntry(raw)
	if err != nil {
		t.Fatal(err)
	}
	outputEntry, err := s.localCopyEntry(output)
	if err != nil {
		t.Fatal(err)
	}
	rev, _, err := s.fileVersion(output)
	if err != nil {
		t.Fatal(err)
	}
	if err := s.catalog.edit(exampleFolder, func(m *movie) { m.file(raw).Output = output }); err != nil {
		t.Fatal(err)
	}
	data, err := json.Marshal(vmafResult{Raw: raw, Output: output, Score: 91})
	if err != nil {
		t.Fatal(err)
	}
	_, err = s.catalog.db.Exec(`INSERT INTO vmaf_scores(output,full,raw,raw_stamp,output_stamp,result)
		VALUES(?,0,?,?,?,?)`, output, raw, rawEntry.Revision, outputEntry.Revision, string(data))
	if err != nil {
		t.Fatal(err)
	}
	h := s.routes()
	rawRev, _, err := s.fileVersion(raw)
	if err != nil {
		t.Fatal(err)
	}
	sourceRequest, err := json.Marshal(rawSourceRequest{
		Output: output, OutputRevision: rev, Raw: &raw, RawRevision: rawRev,
	})
	if err != nil {
		t.Fatal(err)
	}
	call(t, h, "PUT", "/library/raw-source", string(sourceRequest), 204)
	submit := func(filename, revision, tag string, status int) string {
		t.Helper()
		body, err := json.Marshal(versionTagRequest{filename, revision, tag})
		if err != nil {
			t.Fatal(err)
		}
		return call(t, h, "POST", "/library/version-tag", string(body), status)
	}
	release, err := s.queue.ReserveFile(filepath.Join(s.root, output))
	if err != nil {
		t.Fatal(err)
	}
	submit(output, rev, "1080p Grain", 409)
	release()
	submit(output, "stale", "1080p Grain", 409)
	submit(output, rev, "../other", 400)
	writeTestMedia(t, s.root, target, "keep")
	submit(output, rev, "1080p Grain", 409)
	if got, err := os.ReadFile(filepath.Join(s.root, target)); err != nil || string(got) != "keep" {
		t.Fatalf("existing version changed: %q, %v", got, err)
	}
	if err := os.Remove(filepath.Join(s.root, target)); err != nil {
		t.Fatal(err)
	}
	if got := submit(output, rev, "1080p Grain", 200); !strings.Contains(got, target) {
		t.Fatal(got)
	}
	if got, err := os.ReadFile(filepath.Join(s.root, target)); err != nil || string(got) != "encoded" {
		t.Fatalf("renamed content: %q, %v", got, err)
	}
	scores, err := s.vmafScores(filepath.Dir(target))
	if err != nil || len(scores[target]) != 1 || scores[target][0].Output != target {
		t.Fatalf("score was not moved: %v, %v", scores, err)
	}
	m, err := s.catalog.load(exampleFolder)
	if err != nil || m.Files[raw].Output != target {
		t.Fatalf("encode relationship was not moved: %+v, %v", m, err)
	}
	files := []transferFile{{Name: filepath.Base(target), Revision: rev}}
	choices, err := s.catalog.rawSourceChoices(filepath.Dir(target), files)
	if err != nil || choices[target] != raw {
		t.Fatalf("source choice was not moved: %v, %v", choices, err)
	}
	choices, err = s.catalog.rawSourceChoices(filepath.Dir(target), []transferFile{{Name: files[0].Name, Revision: "replacement"}})
	if err != nil || len(choices) != 0 {
		t.Fatalf("old source choice carried over to a replacement: %v, %v", choices, err)
	}
	s.catalog.tagFiles("local:"+filepath.Dir(target), "movie", exampleFolder, files)
	if tag := files[0].Tag; tag == nil || tag.Label != "Main feature" || tag.Version != "1080p Grain" {
		t.Fatalf("version tag was not stored: %+v", tag)
	}
	submit(target, rev, "", 200)
	if _, err := os.Stat(filepath.Join(s.root, "compressed/movie/"+base+".mp4")); err != nil {
		t.Fatal(err)
	}
}
