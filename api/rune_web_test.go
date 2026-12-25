//go:build runeweb

package main

import (
	"net/http"
	"net/http/httptest"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
)

func TestRuneWebAssets(t *testing.T) {
	mux := http.NewServeMux()
	registerRuneWeb(mux)
	for _, test := range []struct {
		path, contentType string
		status            int
	}{
		{"/app", "", 307},
		{"/app/", "text/html", 200},
		{"/app/app_bg.wasm", "application/wasm", 200},
		{"/app/manifest.webmanifest", "application/manifest+json", 200},
		{"/app/missing.js", "", 404},
	} {
		rec := httptest.NewRecorder()
		mux.ServeHTTP(rec, httptest.NewRequest("GET", test.path, nil))
		if rec.Code != test.status || !strings.HasPrefix(rec.Header().Get("Content-Type"), test.contentType) {
			t.Errorf("%s: got %d (%s), want %d (%s)", test.path, rec.Code, rec.Header().Get("Content-Type"), test.status, test.contentType)
		}
	}
	for _, test := range []struct{ accept, encoding string }{
		{"br, gzip;q=0.8", "gzip"},
		{"gzip;q=0", ""},
	} {
		rec := httptest.NewRecorder()
		req := httptest.NewRequest("HEAD", "/app/app_bg.wasm", nil)
		req.Header.Set("Accept-Encoding", test.accept)
		mux.ServeHTTP(rec, req)
		if rec.Code != 200 || rec.Header().Get("Content-Encoding") != test.encoding || rec.Header().Get("Vary") != "Accept-Encoding" {
			t.Errorf("%q: got %d %+v; want encoding %q", test.accept, rec.Code, rec.Header(), test.encoding)
		}
	}
}

func TestRuneWebBrowser(t *testing.T) {
	if os.Getenv("PANEL_BROWSER_TEST") != "1" {
		t.Skip("set PANEL_BROWSER_TEST=1 to run Chrome with the web dependencies installed")
	}
	t.Setenv("JELLYFIN_HOST", "")
	s := catalogServer(t, t.TempDir(), filepath.Join(t.TempDir(), "rune.sqlite"))
	writeTestMedia(t, s.root, "compressed/movie/Browser Test Movie (2026)/Feature.mp4", "fixture")
	ts := httptest.NewServer(s.routes())
	defer ts.Close()
	cmd := exec.CommandContext(t.Context(), "node", "../web/rune-browser-test.mjs", ts.URL)
	out, err := cmd.CombinedOutput()
	if err != nil {
		t.Fatalf("%s: %v", out, err)
	}
	t.Log(strings.TrimSpace(string(out)))
}
