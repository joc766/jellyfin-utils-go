package main

import (
	"encoding/json"
	"path/filepath"
	"testing"
)

func TestArtworkOnlyLocalTitles(t *testing.T) {
	s := catalogServer(t, t.TempDir(), filepath.Join(t.TempDir(), "catalog.sqlite"))
	const remoteOnly = "Remote Series (2020) [imdbid-tt1234567]"
	const local = "Local Series (2020) [imdbid-tt7654321]"
	const localAlternate = "Local Series! (2020) [imdbid-tt7654321]"
	writeTestMedia(t, s.root, "compressed/tv/"+remoteOnly+"/poster.jpg", "old poster")
	writeTestMedia(t, s.root, "compressed/tv/"+remoteOnly+"/.DS_Store", "")
	writeTestMedia(t, s.root, "raw/tv/"+local+"/Season 01/Episode.mkv", "media")
	writeTestMedia(t, s.root, "compressed/tv/"+localAlternate+"/poster.jpg", "poster for local media")

	var entries []libraryTitle
	data := call(t, s.routes(), "GET", "/library/titles?side=local&kind=tv", "", 200)
	if err := json.Unmarshal([]byte(data), &entries); err != nil {
		t.Fatal(err)
	}
	if len(entries) != 2 || entries[0].Folder != localAlternate || entries[0].ArtworkOnly ||
		entries[1].Folder != remoteOnly || !entries[1].ArtworkOnly {
		t.Fatalf("unexpected local artwork entries: %+v", entries)
	}
}
