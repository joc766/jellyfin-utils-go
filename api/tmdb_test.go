package main

import (
	"bytes"
	"image"
	"image/jpeg"
	"image/png"
	"io"
	"net/http"
	"path/filepath"
	"strings"
	"testing"
)

func TestTMDbArtwork(t *testing.T) {
	s := catalogServer(t, t.TempDir(), filepath.Join(t.TempDir(), "catalog.sqlite"))
	t.Setenv("TMDB_API_KEY", "")
	h := s.routes()
	if got := call(t, h, "GET", "/settings", "", 200); strings.Contains(got, "posterProvider") {
		t.Fatal(got)
	}
	const gallery = "/tmdb/gallery?imdb=tt1234567&kind=movie&art="
	call(t, h, "GET", gallery+"thumb", "", 400)
	call(t, h, "GET", gallery+"poster", "", 400)
	const token = "secret-token"
	if got := call(t, h, "PUT", "/settings", `{"tmdbKey":"`+token+`","jellyfinHost":"jellyfin.example","jellyfinBase":"/srv/jellyfin"}`, 200); strings.Contains(got, token) {
		t.Fatal("credential returned in settings")
	}
	old := http.DefaultTransport
	t.Cleanup(func() { http.DefaultTransport = old })
	const thumb = "\xff\xd8\xffwide"
	const poster = "\xff\xd8\xffportrait"
	http.DefaultTransport = metadataTransport(func(r *http.Request) (*http.Response, error) {
		var body string
		switch r.URL.Host {
		case "api.themoviedb.org":
			if r.Header.Get("Authorization") != "Bearer "+token {
				t.Error("wrong TMDb authorization")
			}
			switch r.URL.Path {
			case "/3/find/tt1234567":
				if r.URL.Query().Get("external_source") != "imdb_id" {
					t.Error("missing IMDb match type")
				}
				body = `{"movie_results":[{"id":42}]}`
			case "/3/movie/42/images":
				body = `{"backdrops":[{"file_path":"/Wide.jpg","width":1920,"height":1080}],"posters":[{"file_path":"/Portrait.jpg","width":1000,"height":1500}]}`
			default:
				t.Errorf("unexpected TMDb API path %s", r.URL.Path)
			}
		case "image.tmdb.org":
			if r.Header.Get("Authorization") != "" {
				t.Error("TMDb authorization leaked to artwork request")
			}
			switch r.URL.Path {
			case "/t/p/w780/Wide.jpg":
				body = thumb
			case "/t/p/w780/Portrait.jpg":
				body = poster
			default:
				t.Errorf("unexpected TMDb image path %s", r.URL.Path)
			}
		default:
			t.Errorf("unexpected host %s", r.URL.Host)
		}
		return &http.Response{StatusCode: 200, Body: io.NopCloser(strings.NewReader(body))}, nil
	})
	if got := call(t, h, "GET", gallery+"thumb", "", 200); strings.Contains(got, "Portrait.jpg") || !strings.Contains(got, "Wide.jpg") {
		t.Fatal(got)
	}
	call(t, h, "POST", gallery+"poster", `{"path":"/Wide.jpg"}`, 400)
	call(t, h, "POST", gallery+"thumb", `{"path":"/Wide.jpg"}`, 204)
	call(t, h, "POST", gallery+"poster", `{"path":"/Portrait.jpg"}`, 204)
	if got := call(t, h, "GET", "/library/poster?imdb=tt1234567", "", 200); got != poster {
		t.Fatal(got)
	}
	if got := call(t, h, "GET", "/library/poster?imdb=tt1234567&art=thumb", "", 200); got != thumb {
		t.Fatal(got)
	}
	if got := call(t, h, "GET", "/tmdb/selection?imdb=tt1234567", "", 200); !strings.Contains(got, "Portrait.jpg") || !strings.Contains(got, "Wide.jpg") {
		t.Fatal(got)
	}
	plan, err := s.planTransfer(exampleFolder, "compressed", "movie")
	if err != nil || len(plan.Files) != 0 {
		t.Fatalf("cached artwork should only upload by explicit request: %+v %v", plan.Files, err)
	}

	var imageData bytes.Buffer
	if err := png.Encode(&imageData, image.NewRGBA(image.Rect(0, 0, 100, 150))); err != nil {
		t.Fatal(err)
	}
	if _, err := s.catalog.db.Exec("INSERT INTO library_posters VALUES(?,?)", "tt1234567", imageData.Bytes()); err != nil {
		t.Fatal(err)
	}
	call(t, h, "POST", "/library/poster", `{"imdb":"tt1234567","kind":"movie","art":"poster"}`, 204)
	if got := call(t, h, "GET", "/library/poster?imdb=tt1234567", "", 200); got != imageData.String() {
		t.Fatal("selecting OMDb did not replace the TMDb poster")
	}
	call(t, h, "POST", "/library/poster", `{"imdb":"tt1234567","kind":"movie","art":"thumb"}`, 204)
	data := call(t, h, "GET", "/library/poster?imdb=tt1234567&art=thumb", "", 200)
	config, err := jpeg.DecodeConfig(strings.NewReader(data))
	if err != nil || config.Width != 640 || config.Height != 360 {
		t.Fatalf("OMDb thumb was not cropped to 640×360: %+v %v", config, err)
	}
	call(t, h, "POST", gallery+"thumb", `{"path":"/Wide.jpg"}`, 204)
	if got := call(t, h, "GET", "/library/poster?imdb=tt1234567&art=thumb", "", 200); got != thumb {
		t.Fatal("switching back to TMDb did not restore the selected thumb")
	}
}
