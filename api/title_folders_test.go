package main

import (
	"encoding/json"
	"errors"
	"net/url"
	"os"
	"path/filepath"
	"testing"
	"time"
)

func TestTitleComparisonReusesFoldersButReadsLiveFiles(t *testing.T) {
	t.Setenv("JELLYFIN_HOST", "")
	s := catalogServer(t, t.TempDir(), filepath.Join(t.TempDir(), "catalog.sqlite"))
	const raw = "The Film (2001) [imdbid-tt1234567]"
	const compressed = "The Film: Compressed (2001) [imdbid-tt1234567]"
	const renamed = "The Film: New cut (2001) [imdbid-tt1234567]"
	writeTestMedia(t, s.root, "raw/movie/"+raw+"/Feature.mkv", "raw")
	writeTestMedia(t, s.root, "compressed/movie/"+compressed+"/Feature.mp4", "encoded")

	h := s.routes()
	call(t, h, "GET", "/api/v1/library/titles?kind=movie&side=local", "", 200)
	listing := func() titleDetails {
		t.Helper()
		var detail titleDetails
		query := url.Values{"kind": {"movie"}, "folder": {raw}}
		if err := json.Unmarshal([]byte(call(t, h, "GET", "/api/v1/library/title?"+query.Encode(), "", 200)), &detail); err != nil {
			t.Fatal(err)
		}
		return detail
	}
	_, cached, err := s.localTitleFolders(t.Context(), "movie", false, false)
	if err != nil || !cached {
		t.Fatalf("project lookup did not reuse the shelf: cached=%v err=%v", cached, err)
	}
	if detail := listing(); len(detail.Files) != 2 || detail.Inventories[1].RemoteError == "" {
		t.Fatalf("expected both local files and a remote error: %+v", detail)
	}
	writeTestMedia(t, s.root, "compressed/movie/"+compressed+"/New.mp4", "new")
	if detail := listing(); len(detail.Files) != 3 {
		t.Fatalf("cached folders hid a newly added file: %+v", detail.Files)
	}
	if err := os.Rename(filepath.Join(s.root, "compressed/movie", compressed), filepath.Join(s.root, "compressed/movie", renamed)); err != nil {
		t.Fatal(err)
	}
	if detail := listing(); len(detail.Files) != 3 || detail.Inventories[1].LocalFolder != renamed {
		t.Fatalf("cached folder was not refreshed after external rename: %+v", detail)
	}
}

func TestTitleFolderCacheDiscardsInvalidatedLookup(t *testing.T) {
	var cache titleFolderCache
	key := titleFolderKey{kind: "movie", root: "library"}
	started, release := make(chan struct{}), make(chan struct{})
	type result struct {
		titles map[string]libraryTitle
		err    error
	}
	done := make(chan result, 1)
	go func() {
		calls := 0
		titles, _, err := cache.load(t.Context(), key, false, func() (map[string]libraryTitle, error) {
			calls++
			if calls == 1 {
				close(started)
				<-release
				return map[string]libraryTitle{"old": {Folder: "old"}}, nil
			}
			return map[string]libraryTitle{"new": {Folder: "new"}}, nil
		})
		done <- result{titles, err}
	}()
	<-started
	cache.invalidate()
	close(release)
	select {
	case got := <-done:
		if got.err != nil || got.titles["new"].Folder != "new" {
			t.Fatalf("got invalidated listing: %+v", got)
		}
	case <-time.After(time.Second):
		t.Fatal("lookup did not finish after invalidation")
	}

	failed := errors.New("storage unavailable")
	_, _, err := cache.load(t.Context(), key, true, func() (map[string]libraryTitle, error) { return nil, failed })
	if !errors.Is(err, failed) {
		t.Fatalf("fresh lookup returned %v, want %v", err, failed)
	}
	_, cached, err := cache.load(t.Context(), key, false, func() (map[string]libraryTitle, error) {
		return map[string]libraryTitle{}, nil
	})
	if err != nil || cached {
		t.Fatalf("lookup cached a failed refresh: cached=%v err=%v", cached, err)
	}
}
