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

func emptyTitleBody(t *testing.T, kind, folder string) string {
	t.Helper()
	data, err := json.Marshal(emptyTitleRequest{Kind: kind, Folder: folder})
	if err != nil {
		t.Fatal(err)
	}
	return string(data)
}

func TestRemoveEmptyTitle(t *testing.T) {
	s := catalogServer(t, t.TempDir(), filepath.Join(t.TempDir(), "library.sqlite"))
	h := s.routes()
	raw := "raw/movie/" + exampleFolder
	compressed := "compressed/movie/" + exampleFolder

	// A catalog record whose files are already gone stays visible until removed.
	if err := s.catalog.edit(exampleFolder, func(m *movie) {
		m.file(raw + "/" + exampleFolder + ".mkv")
	}); err != nil {
		t.Fatal(err)
	}
	if got := call(t, h, "GET", "/movies", "", 200); !strings.Contains(got, exampleFolder) {
		t.Fatal(got)
	}
	call(t, h, "POST", "/library/remove-empty", `{"kind":"movie","folder":"../escape"}`, 400)
	call(t, h, "POST", "/library/remove-empty", emptyTitleBody(t, "movie", exampleFolder), 204)
	if got := call(t, h, "GET", "/movies", "", 200); strings.Contains(got, exampleFolder) {
		t.Fatal("stale catalog record survived:", got)
	}

	// Folders holding only ignored files are empty and safe to delete.
	writeTestMedia(t, s.root, raw+"/.DS_Store", "Finder metadata")
	writeTestMedia(t, s.root, compressed+"/.DS_Store", "Finder metadata")
	if err := s.catalog.edit(exampleFolder, func(m *movie) {
		m.file(raw + "/" + exampleFolder + ".mkv")
	}); err != nil {
		t.Fatal(err)
	}
	titles := call(t, h, "GET", "/library/titles?side=local&kind=movie", "", 200)
	if !strings.Contains(titles, `"Empty":true`) {
		t.Fatal(titles)
	}
	release, err := s.queue.ReserveFile(filepath.Join(s.root, raw))
	if err != nil {
		t.Fatal(err)
	}
	call(t, h, "POST", "/library/remove-empty", emptyTitleBody(t, "movie", exampleFolder), 409)
	release()
	call(t, h, "POST", "/library/remove-empty", emptyTitleBody(t, "movie", exampleFolder), 204)
	for _, dir := range []string{raw, compressed} {
		if _, err := os.Stat(filepath.Join(s.root, dir)); !os.IsNotExist(err) {
			t.Fatalf("empty folder survived: %v", err)
		}
	}
	if got := call(t, h, "GET", "/movies", "", 200); strings.Contains(got, exampleFolder) {
		t.Fatal("catalog record survived:", got)
	}

	// Any real file blocks the deletion and is left untouched.
	writeTestMedia(t, s.root, raw+"/"+exampleFolder+".mkv", "feature")
	call(t, h, "POST", "/library/remove-empty", emptyTitleBody(t, "movie", exampleFolder), 409)
	if _, err := os.Stat(filepath.Join(s.root, raw, exampleFolder+".mkv")); err != nil {
		t.Fatal(err)
	}
	if titles := call(t, h, "GET", "/library/titles?side=local&kind=movie", "", 200); strings.Contains(titles, `"Empty":true`) {
		t.Fatal("folder with media marked empty:", titles)
	}
	if err := os.Remove(filepath.Join(s.root, raw, exampleFolder+".mkv")); err != nil {
		t.Fatal(err)
	}

	// Symlinks are never disposable clutter.
	if err := os.Symlink("target", filepath.Join(s.root, raw, "link")); err != nil {
		t.Fatal(err)
	}
	call(t, h, "POST", "/library/remove-empty", emptyTitleBody(t, "movie", exampleFolder), 409)
	if err := os.Remove(filepath.Join(s.root, raw, "link")); err != nil {
		t.Fatal(err)
	}

	// A queued job for the title blocks removal of its record.
	block, err := s.queue.Add("hold", func(ctx context.Context, _ func(ffmpeg.ProgressState, *makemkv.Progress)) error {
		<-ctx.Done()
		return ctx.Err()
	})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := s.queue.AddBatch([]jobs.Spec{{
		Label: "encode", Media: &jobs.Media{Folder: exampleFolder, Kind: "encode"},
		Run: func(ctx context.Context, _ func(ffmpeg.ProgressState, *makemkv.Progress)) error {
			<-ctx.Done()
			return ctx.Err()
		},
	}}); err != nil {
		t.Fatal(err)
	}
	call(t, h, "POST", "/library/remove-empty", emptyTitleBody(t, "movie", exampleFolder), 409)
	s.queue.Cancel(block)
	s.queue.Cancel(block + 1)

	// TV folders use the same rule without a catalog record.
	writeTestMedia(t, s.root, "raw/tv/Example Show/.DS_Store", "clutter")
	call(t, h, "POST", "/library/remove-empty", emptyTitleBody(t, "tv", "Example Show"), 204)
	if _, err := os.Stat(filepath.Join(s.root, "raw/tv/Example Show")); !os.IsNotExist(err) {
		t.Fatal("empty TV folder survived:", err)
	}
}

func TestEmptyFolderCleanupTargets(t *testing.T) {
	s := catalogServer(t, t.TempDir(), filepath.Join(t.TempDir(), "library.sqlite"))
	h := s.routes()
	raw := "raw/movie/" + exampleFolder
	compressed := "compressed/movie/" + exampleFolder
	writeTestMedia(t, s.root, raw+"/.DS_Store", "Finder metadata")
	writeTestMedia(t, s.root, raw+"/nested/.DS_Store", "Nested metadata")
	writeTestMedia(t, s.root, compressed+"/Example Movie.mp4", "movie")
	if err := s.catalog.edit(exampleFolder, func(m *movie) {
		m.file(raw + "/Example Movie.mkv")
	}); err != nil {
		t.Fatal(err)
	}

	detail := call(t, h, "GET", "/api/v1/library/title?kind=movie&folder="+url.QueryEscape(exampleFolder), "", 200)
	if !strings.Contains(detail, `"cleanup":{"status":"empty","ignoredFiles":[".DS_Store","nested/.DS_Store"]}`) {
		t.Fatal(detail)
	}
	if !strings.Contains(detail, `"cleanup":{"status":"occupied"}`) {
		t.Fatal(detail)
	}
	titles := call(t, h, "GET", "/library/titles?side=local&kind=movie", "", 200)
	if !strings.Contains(titles, `"RawCleanup":{"status":"empty"`) ||
		!strings.Contains(titles, `"CompressedCleanup":{"status":"occupied"}`) {
		t.Fatal(titles)
	}

	bodyFor := func(trees []string) string {
		data, err := json.Marshal(emptyTitleRequest{Kind: "movie", Folder: exampleFolder, Trees: trees})
		if err != nil {
			t.Fatal(err)
		}
		return string(data)
	}
	call(t, h, "POST", "/library/remove-empty", bodyFor([]string{"other"}), 400)
	call(t, h, "POST", "/library/remove-empty", bodyFor([]string{"raw", "raw"}), 400)
	// A populated unselected tree blocks cleanup of it, but an empty selected
	// tree can be removed on its own without losing the title's catalog record.
	call(t, h, "POST", "/library/remove-empty", bodyFor([]string{"compressed"}), 409)
	if _, err := os.Stat(filepath.Join(s.root, compressed, "Example Movie.mp4")); err != nil {
		t.Fatal(err)
	}
	call(t, h, "POST", "/library/remove-empty", bodyFor([]string{"raw"}), 204)
	if _, err := os.Stat(filepath.Join(s.root, raw)); !os.IsNotExist(err) {
		t.Fatalf("empty selected folder survived: %v", err)
	}
	if _, err := os.Stat(filepath.Join(s.root, compressed, "Example Movie.mp4")); err != nil {
		t.Fatal("unselected folder changed:", err)
	}
	if got := call(t, h, "GET", "/movies", "", 200); !strings.Contains(got, exampleFolder) {
		t.Fatal("catalog record removed while meaningful local content remained:", got)
	}

	// Active work blocks partial cleanup too and is visible before removal.
	held := "Held Movie (1995)"
	heldRaw := "raw/movie/" + held
	writeTestMedia(t, s.root, heldRaw+"/.DS_Store", "clutter")
	block, err := s.queue.Add("hold", func(ctx context.Context, _ func(ffmpeg.ProgressState, *makemkv.Progress)) error {
		<-ctx.Done()
		return ctx.Err()
	})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := s.queue.AddBatch([]jobs.Spec{{
		Label: "encode", Media: &jobs.Media{Folder: held, Kind: "encode"},
		Run: func(ctx context.Context, _ func(ffmpeg.ProgressState, *makemkv.Progress)) error {
			<-ctx.Done()
			return ctx.Err()
		},
	}}); err != nil {
		t.Fatal(err)
	}
	heldDetail := call(t, h, "GET", "/api/v1/library/title?kind=movie&folder="+url.QueryEscape(held), "", 200)
	if !strings.Contains(heldDetail, `"cleanup":{"status":"busy"`) {
		t.Fatal(heldDetail)
	}
	heldBody, err := json.Marshal(emptyTitleRequest{Kind: "movie", Folder: held, Trees: []string{"raw"}})
	if err != nil {
		t.Fatal(err)
	}
	call(t, h, "POST", "/library/remove-empty", string(heldBody), 409)
	if _, err := os.Stat(filepath.Join(s.root, heldRaw)); err != nil {
		t.Fatal("folder used by active work was removed:", err)
	}
	s.queue.Cancel(block)
	s.queue.Cancel(block + 1)
	call(t, h, "POST", "/library/remove-empty", string(heldBody), 204)
}

func TestIgnoredFilesSetting(t *testing.T) {
	s := catalogServer(t, t.TempDir(), filepath.Join(t.TempDir(), "library.sqlite"))
	h := s.routes()
	raw := "raw/movie/" + exampleFolder
	if got := call(t, h, "GET", "/settings", "", 200); !strings.Contains(got, `"ignoredFiles":".DS_Store"`) {
		t.Fatal(got)
	}
	call(t, h, "PUT", "/settings", `{"ignoredFiles":"../escape"}`, 400)
	call(t, h, "PUT", "/settings", `{"ignoredFiles":"Thumbs.db, .DS_Store, Thumbs.db"}`, 200)
	if got := call(t, h, "GET", "/settings", "", 200); !strings.Contains(got, `"ignoredFiles":"Thumbs.db, .DS_Store"`) {
		t.Fatal(got)
	}
	writeTestMedia(t, s.root, raw+"/Thumbs.db", "clutter")
	titles := call(t, h, "GET", "/library/titles?side=local&kind=movie", "", 200)
	if !strings.Contains(titles, `"Empty":true`) {
		t.Fatal(titles)
	}
	call(t, h, "POST", "/library/remove-empty", emptyTitleBody(t, "movie", exampleFolder), 204)

	// An empty list ignores nothing.
	call(t, h, "PUT", "/settings", `{"ignoredFiles":""}`, 200)
	writeTestMedia(t, s.root, raw+"/.DS_Store", "clutter")
	if titles := call(t, h, "GET", "/library/titles?side=local&kind=movie", "", 200); strings.Contains(titles, `"Empty":true`) {
		t.Fatal("cleared ignore list still ignores files:", titles)
	}
	call(t, h, "POST", "/library/remove-empty", emptyTitleBody(t, "movie", exampleFolder), 409)
}
