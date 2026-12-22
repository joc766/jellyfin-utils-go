package main

import (
	"bytes"
	"net/http"
	"net/http/httptest"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"sync"
	"testing"
)

// TestPanelBrowser uses the exact assets embedded in this build. The server
// has its own temporary media root, no live drive access and a private queue.
func TestPanelBrowser(t *testing.T) {
	if os.Getenv("PANEL_BROWSER_TEST") != "1" {
		t.Skip("set PANEL_BROWSER_TEST=1 to run Chrome with the web dependencies installed")
	}
	t.Setenv("PANEL_DEV", "")
	t.Setenv("OMDB_API_KEY", "")
	s := catalogServer(t, t.TempDir(), filepath.Join(t.TempDir(), "library.sqlite"))
	dir := filepath.Join(s.root, "raw/movie/Example (2001) [imdbid-tt1234567]")
	if err := os.MkdirAll(dir, 0755); err != nil {
		t.Fatal(err)
	}
	clip := exec.CommandContext(t.Context(), "ffmpeg", "-nostdin", "-v", "error",
		"-f", "lavfi", "-i", "color=c=blue:s=320x180:d=3",
		"-f", "lavfi", "-i", "sine=frequency=440:duration=3",
		"-f", "lavfi", "-i", "sine=frequency=880:duration=3",
		"-f", "lavfi", "-i", "sine=frequency=550:duration=3",
		"-map", "0:v", "-map", "1:a", "-map", "2:a", "-map", "3:a",
		"-metadata:s:a:0", "language=eng", "-metadata:s:a:1", "language=fra",
		"-c:v", "libx264", "-c:a", "ac3", "-ac:a:2", "6", filepath.Join(dir, "Title 01.mkv"))
	if out, err := clip.CombinedOutput(); err != nil {
		t.Fatalf("create test video: %s: %v", out, err)
	}
	ts := httptest.NewServer(s.routes())
	defer ts.Close()
	cmd := exec.CommandContext(t.Context(), "node", "../web/browser-test.mjs", ts.URL)
	if out, err := cmd.CombinedOutput(); err != nil {
		t.Fatalf("%s: %v", out, err)
	}
	// The second output stream must contain the original AC-3 packets.
	packets := func(path, track string) []byte {
		t.Helper()
		data, err := exec.CommandContext(t.Context(), "ffmpeg", "-nostdin", "-v", "error", "-i", path,
			"-map", track, "-c:a", "copy", "-f", "ac3", "pipe:1").Output()
		if err != nil || len(data) == 0 {
			t.Fatalf("read %s from %s: %v", track, path, err)
		}
		return data
	}
	const folder = "Example (2001) [imdbid-tt1234567]"
	if !bytes.Equal(packets(filepath.Join(dir, folder+".mkv"), "0:a:2"),
		packets(filepath.Join(s.root, "compressed/movie", folder, folder+".mp4"), "0:a:1")) {
		t.Fatal("original audio packets changed")
	}
}

func TestOrganizerBrowser(t *testing.T) {
	if os.Getenv("PANEL_BROWSER_TEST") != "1" {
		t.Skip("set PANEL_BROWSER_TEST=1 to test the disc organizer in Chrome")
	}
	t.Setenv("JELLYFIN_HOST", "")
	s := catalogServer(t, t.TempDir(), filepath.Join(t.TempDir(), "library.sqlite"))
	// Hold the third title until the browser has started editing a finished
	// one. Exercise real publishing, queue events, persistence and renames.
	stubMakeMKV(t, &s, strings.Replace(testMakeMKV, `echo "title $5"`, `
if [ "$5" = 3 ]; then
  curl -fsS --max-time 45 "$TEST_SERVER/hold"
fi
echo "title $5"`, 1))
	writeTestMedia(t, s.root, showRoot+"/Disc 01/Title 01.mkv", "previous disc")
	gate := make(chan struct{})
	release := sync.OnceFunc(func() { close(gate) })
	mux := http.NewServeMux()
	mux.HandleFunc("/hold", func(w http.ResponseWriter, r *http.Request) {
		select {
		case <-gate:
		case <-r.Context().Done():
		}
	})
	mux.HandleFunc("/release", func(w http.ResponseWriter, r *http.Request) { release() })
	mux.Handle("/", s.routes())
	ts := httptest.NewServer(mux)
	defer ts.Close()
	defer release()
	t.Setenv("TEST_SERVER", ts.URL)
	cmd := exec.CommandContext(t.Context(), "node", "../web/organizer-test.mjs", ts.URL, seriesFolder)
	if out, err := cmd.CombinedOutput(); err != nil {
		t.Fatalf("%s: %v", out, err)
	}
}
