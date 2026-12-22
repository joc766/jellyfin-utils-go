package main

import (
	"encoding/json"
	"io"
	"net/http"
	"net/http/httptest"
	"net/url"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/joc766/jellyfin-utils-go/jobs"
)

func catalogServer(t *testing.T, root, path string) server {
	t.Helper()
	t.Setenv("OMDB_API_KEY", "")
	p, err := openSettings(filepath.Dir(path))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { p.db.Close() })
	c, err := openCatalog(path, p)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(c.close)
	s := server{root: root, catalog: c}
	q, err := s.restoreQueue()
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(q.Shutdown)
	s.queue = q
	return s
}

const exampleFolder = "A Film (2017) [imdbid-tt1234567]"

func TestSettingsRestart(t *testing.T) {
	root, nextRoot := t.TempDir(), t.TempDir()
	dir := t.TempDir()
	path := catalogPath(dir, root)
	t.Run("save", func(t *testing.T) {
		s := catalogServer(t, root, path)
		t.Setenv("OMDB_API_KEY", "env-key")
		h := s.routes()
		request := httptest.NewRequest("PUT", "http://localhost/settings", strings.NewReader(`{"omdbKey":""}`))
		request.Header.Set("Origin", "https://elsewhere.example")
		w := httptest.NewRecorder()
		h.ServeHTTP(w, request)
		if w.Code != 403 || s.preferences().omdbKey() != "env-key" {
			t.Fatal("cross-origin settings write was accepted")
		}
		body, err := json.Marshal(map[string]string{
			"omdbKey": "saved-key", "localBase": nextRoot, "jellyfinHost": "media.example",
			"jellyfinUser": "media", "jellyfinBase": "/srv/jellyfin",
		})
		if err != nil {
			t.Fatal(err)
		}
		call(t, h, "PUT", "/settings", `{"localBase":"relative","omdbKey":"ignored"}`, 400)
		data := call(t, h, "PUT", "/settings", string(body), 200)
		if strings.Contains(data, "saved-key") || !strings.Contains(data, `"omdbConfigured":true`) ||
			s.preferences().omdbKey() != "saved-key" || s.root != root {
			t.Fatal("save unexpectedly exposed the key or changed the active root")
		}
	})
	s := catalogServer(t, nextRoot, catalogPath(dir, nextRoot))
	t.Setenv("OMDB_API_KEY", "env-key")
	old := http.DefaultTransport
	t.Cleanup(func() { http.DefaultTransport = old })
	http.DefaultTransport = metadataTransport(func(r *http.Request) (*http.Response, error) {
		if r.URL.Query().Get("apikey") != "saved-key" {
			t.Error("OMDb request did not use the saved key")
		}
		return &http.Response{StatusCode: 200, Body: io.NopCloser(strings.NewReader(
			`{"Title":"A Film","Year":"2017","Type":"movie","imdbID":"tt1234567"}`,
		))}, nil
	})
	data := call(t, s.routes(), "GET", "/settings", "", 200)
	for _, want := range []string{nextRoot, "media.example", "/srv/jellyfin", `"jellyfinUser":"media"`} {
		if !strings.Contains(data, want) {
			t.Fatalf("missing saved value %q", want)
		}
	}
	call(t, s.routes(), "POST", "/omdb/search", `{"query":"tt1234567","type":"movie"}`, 200)
	call(t, s.routes(), "PUT", "/settings", `{"omdbKey":""}`, 200)
	if s.preferences().omdbKey() != "" {
		t.Fatal("removing the key did not suppress the environment fallback")
	}
}

type metadataTransport func(*http.Request) (*http.Response, error)

func (f metadataTransport) RoundTrip(r *http.Request) (*http.Response, error) { return f(r) }

func TestLibraryPoster(t *testing.T) {
	root, database := t.TempDir(), filepath.Join(t.TempDir(), "library.sqlite")
	const poster = "\xff\xd8\xffimage"
	const request = `{"imdb":"tt1234567","kind":"series"}`
	t.Run("fetch once", func(t *testing.T) {
		s := catalogServer(t, root, database)
		t.Setenv("OMDB_API_KEY", "test-key")
		old := http.DefaultTransport
		t.Cleanup(func() { http.DefaultTransport = old })
		var calls int
		http.DefaultTransport = metadataTransport(func(r *http.Request) (*http.Response, error) {
			calls++
			body := poster
			switch r.URL.Host {
			case "www.omdbapi.com":
				if r.URL.Query().Get("i") != "tt1234567" || r.URL.Query().Get("apikey") != "test-key" {
					t.Error("incorrect OMDb request")
				}
				body = `{"Title":"Example Series","Year":"2020–2022","Type":"series","imdbID":"tt1234567","Poster":"https://m.media-amazon.com/art.jpg"}`
			case "m.media-amazon.com":
			default:
				t.Errorf("unexpected host %s", r.URL.Host)
			}
			return &http.Response{StatusCode: 200, Body: io.NopCloser(strings.NewReader(body))}, nil
		})
		h := s.routes()
		call(t, h, "POST", "/library/poster", request, 204)
		call(t, h, "POST", "/library/poster", request, 204)
		if calls != 2 {
			t.Fatalf("cache should avoid repeated OMDb and artwork calls; got %d requests", calls)
		}
	})
	s := catalogServer(t, root, database)
	h := s.routes()
	if got := call(t, h, "GET", "/library/poster?imdb=tt1234567", "", 200); got != poster {
		t.Fatal(got)
	}
	call(t, h, "HEAD", "/api/v1/library/poster?imdb=tt1234567", request, 200)
	writeTestMedia(t, root, "raw/tv/Example Series (2020) [imdbid-tt1234567]/Season 01/Episode.mkv", "episode")
	if got := call(t, h, "GET", "/library/titles?side=local&kind=tv", "", 200); !strings.Contains(got, `"HasPoster":true`) {
		t.Fatal(got)
	}
	if got := call(t, h, "GET", "/movies", "", 200); !strings.Contains(got, `"Movies":[]`) {
		t.Fatal("poster created a movie workspace:", got)
	}
}

func TestMovieMetadata(t *testing.T) {
	root, path := t.TempDir(), filepath.Join(t.TempDir(), "library.sqlite")
	const poster = "\xff\xd8\xffsample"
	t.Run("cache", func(t *testing.T) {
		s := catalogServer(t, root, path)
		old := http.DefaultTransport
		t.Cleanup(func() { http.DefaultTransport = old })
		http.DefaultTransport = metadataTransport(func(r *http.Request) (*http.Response, error) {
			body := poster
			switch r.URL.Host {
			case "www.omdbapi.com":
				body = `{"Title":"A Film","Year":"2017","Type":"movie","imdbID":"tt1234567","Runtime":"120 min","Poster":"https://m.media-amazon.com/test.jpg"}`
			case "m.media-amazon.com":
				if r.URL.RawQuery != "" {
					t.Error("unexpected artwork query")
				}
			default:
				t.Fatalf("unexpected host %s", r.URL.Host)
			}
			return &http.Response{StatusCode: 200, Body: io.NopCloser(strings.NewReader(body))}, nil
		})
		h := s.routes()
		call(t, h, "POST", "/movies/match", `{"Folder":"`+exampleFolder+`","Scan":{"Label":"First","Titles":{"1":{}}}}`, 204)
		call(t, h, "POST", "/movies/match", `{"Folder":"`+exampleFolder+`","Draft":true,"Scan":{"Label":"Second","Titles":{"2":{}}}}`, 204)
		call(t, h, "POST", "/movies/metadata", `{"Folder":"`+exampleFolder+`","Key":"temporary"}`, 204)
	})
	s := catalogServer(t, root, path)
	m := testLibrary(t, s, true)
	if !m.HasPoster || m.Runtime != "120 min" || m.PendingScan == nil || m.PendingScan.Label != "Second" || m.Discs["raw/movie/"+exampleFolder].Label != "First" {
		t.Fatal(m)
	}
	if got := call(t, s.routes(), "GET", "/movies/poster?folder="+url.QueryEscape(exampleFolder), "", 200); got != poster {
		t.Fatal(got)
	}
}

func writeTestMedia(t *testing.T, root, name, body string) {
	t.Helper()
	path := filepath.Join(root, name)
	if err := os.MkdirAll(filepath.Dir(path), 0755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte(body), 0700); err != nil {
		t.Fatal(err)
	}
}

func testLibrary(t *testing.T, s server, online bool) *movie {
	t.Helper()
	var data library
	if err := json.Unmarshal([]byte(call(t, s.routes(), "GET", "/movies", "", 200)), &data); err != nil {
		t.Fatal(err)
	}
	if data.Online != online || len(data.Movies) != 1 {
		t.Fatalf("unexpected catalog: %+v", data)
	}
	return data.Movies[0]
}

func TestMovieDiscovery(t *testing.T) {
	root := filepath.Join(t.TempDir(), "Media")
	s := catalogServer(t, root, filepath.Join(t.TempDir(), "library.sqlite"))
	raw := "raw/movie/" + exampleFolder + "/"
	output := "compressed/movie/" + exampleFolder + "/"
	feature := raw + exampleFolder + ".mkv"
	writeTestMedia(t, root, feature, "raw video")
	writeTestMedia(t, root, output+exampleFolder+".mp4", "compressed")
	writeTestMedia(t, root, raw+"extras/bonus.mkv", "extra")
	writeTestMedia(t, root, raw+".Title 01/partial.mkv", "partial")
	writeTestMedia(t, root, raw+"trailer.mkv", "trailer")
	writeTestMedia(t, root, output+"extras/another.mp4", "compressed only")
	writeTestMedia(t, root, "raw/movie/Unmatched/Title 00.mkv", "skip")
	if err := os.Symlink(filepath.Join(root, feature), filepath.Join(root, raw, "link.mkv")); err != nil {
		t.Fatal(err)
	}
	m := testLibrary(t, s, true)
	f := m.Files[feature]
	if len(m.Files) != 4 || f == nil || f.Role != "Main feature" || f.Options != nil || f.OutputBytes != 10 || m.Files[raw+"trailer.mkv"].Role != "Trailer" || m.Files[raw+"extras/bonus.mkv"].Role != "Extra" {
		t.Fatalf("unexpected inventory %+v", m.Files)
	}
	if err := os.Rename(root, root+".offline"); err != nil {
		t.Fatal(err)
	}
	if testLibrary(t, s, false).Files[feature].RawBytes != 9 {
		t.Fatal("lost offline inventory")
	}
	if _, err := s.path(feature); err == nil {
		t.Fatal("accepted offline volume")
	}
	if err := os.Rename(root+".offline", root); err != nil {
		t.Fatal(err)
	}
	writeTestMedia(t, root, feature, "new raw video")
	if f := testLibrary(t, s, true).Files[feature]; f.EncodedFrom == f.RawRevision {
		t.Fatal("missed modification")
	}
	if err := os.Remove(filepath.Join(root, feature)); err != nil {
		t.Fatal(err)
	}
	if f := testLibrary(t, s, true).Files[feature]; f.RawRevision != "" || f.OutputBytes == 0 {
		t.Fatal("missed external deletion")
	}
}

func TestWorkspaceRestart(t *testing.T) {
	root := t.TempDir()
	path := filepath.Join(t.TempDir(), "library.sqlite")
	dir := "raw/movie/" + exampleFolder + "/Disc 02"
	raw := dir + "/Title 01.mkv"
	feature := "raw/movie/" + exampleFolder + "/" + exampleFolder + ".mkv"
	t.Run("match rip classify", func(t *testing.T) {
		s := catalogServer(t, root, path)
		s.live = true
		h := s.routes()
		call(t, h, "POST", "/movies/match", `{"Folder":"`+exampleFolder+`","Disc":"Disc 02","Scan":{"Label":"TEST","Source":"bd","Titles":{"1":{"Duration":"2:00:00"}}}}`, 204)
		call(t, h, "POST", "/movies/match", `{"Folder":"../invalid"}`, 400)
		if m := testLibrary(t, s, true); m.Discs[dir].Titles[1].Duration != "2:00:00" {
			t.Fatal(m)
		}
		t.Setenv("PATH", root)
		writeTestMedia(t, root, "makemkvcon", "#!/bin/sh\necho test > \"$6/a.mkv\"\n")
		queueAndWait(t, h, `{"tool":"makemkv","action":"rip","source":"bd","titles":[1,2],"numbered":true,"output":"`+dir+`"}`)
		call(t, h, "POST", "/organize", `{"Input":"`+raw+`","Role":"feature"}`, 200)
		other := dir + "/Title 02.mkv"
		info, err := os.Stat(filepath.Join(root, other))
		if err != nil {
			t.Fatal(err)
		}
		call(t, h, "DELETE", "/title", `{"Input":"`+other+`","Revision":"`+revision(info)+`"}`, 204)
		if err := s.catalog.saveJobs([]jobs.State{{ID: 3, Label: "lost", Status: "queued"}}); err != nil {
			t.Fatal(err)
		}
	})
	s := catalogServer(t, root, path)
	m := testLibrary(t, s, true)
	if len(m.Files) != 1 || m.Files[feature] == nil || m.Files[feature].Source != "bd" || m.Files[feature].Origin != raw || !m.Discarded[dir+"/Title 02.mkv"] {
		t.Fatalf("lost classification: %+v", m)
	}
	states := s.queue.List()
	if len(states) != 3 || states[0].Status != "interrupted" || !states[0].Finished {
		t.Fatal(states)
	}
	data := call(t, s.routes(), "GET", "/movies/history?folder="+url.QueryEscape(exampleFolder), "", 200)
	if strings.Count(data, `"Status":"completed"`) != 2 {
		t.Fatal(data)
	}
	if got := queueAndWait(t, s.routes(), `{"tool":"makemkv","action":"drives","replay":true}`); !strings.Contains(got, `"ID":4`) {
		t.Fatal(got)
	}
}
