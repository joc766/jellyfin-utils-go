package main

import (
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestLocalLibraryRemoval(t *testing.T) {
	root := t.TempDir()
	s := catalogServer(t, root, filepath.Join(t.TempDir(), "catalog.sqlite"))
	folder := "raw/movie/" + exampleFolder
	filename := folder + "/notes.nfo"
	writeTestMedia(t, root, filename, "notes")
	writeTestMedia(t, root, "compressed/movie/"+exampleFolder+"/Movie.mp4", "movie")
	h := s.routes()
	titles := call(t, h, "GET", "/library/titles?side=local&kind=movie", "", 200)
	if !strings.Contains(titles, `"Raw":true,"Compressed":true`) {
		t.Fatal(titles)
	}
	version, _, err := s.fileVersion(filename)
	if err != nil {
		t.Fatal(err)
	}
	legacy, err := json.Marshal(removeMediaRequest{Side: "local", Path: filename, Revision: version})
	if err != nil {
		t.Fatal(err)
	}
	call(t, h, "DELETE", "/library/file", string(legacy), 400)
	body, err := json.Marshal(removeMediaRequest{Side: "local", Path: filename, Revision: version, Permanent: true})
	if err != nil {
		t.Fatal(err)
	}
	release, err := s.queue.ReserveFile(filepath.Join(root, filename))
	if err != nil {
		t.Fatal(err)
	}
	call(t, h, "DELETE", "/library/file", string(body), 409)
	release()
	call(t, h, "DELETE", "/library/file", string(body), 204)
	if _, err := os.Stat(filepath.Join(root, filename)); !os.IsNotExist(err) {
		t.Fatal("file still in the library")
	}
	if copies, err := filepath.Glob(filepath.Join(root, "raw", ".media-manager-removed.*")); err != nil || len(copies) != 0 {
		t.Fatalf("permanent deletion left recovery copies: %v %v", copies, err)
	}
}

func TestMergeLibraryTitles(t *testing.T) {
	raw := "Austin Powers- International Man of Mystery (1997) [imdbid-tt0118655]"
	compressed := "Austin Powers International Man of Mystery (1997) [imdbid-tt0118655]"
	titles := map[string]libraryTitle{
		raw:        {Folder: raw, Raw: true, RawFolder: raw},
		compressed: {Folder: compressed, Compressed: true, CompressedFolder: compressed},
	}
	mergeLibraryTitles(titles)
	got := titles[compressed]
	if len(titles) != 1 || !got.Raw || !got.Compressed || got.RawFolder != raw || got.CompressedFolder != compressed {
		t.Fatal(titles)
	}
	titles[raw] = libraryTitle{Folder: raw, Raw: true, RawFolder: raw}
	mergeLibraryTitles(titles)
	if len(titles) != 2 {
		t.Fatal("same-tree variant hidden")
	}
}
