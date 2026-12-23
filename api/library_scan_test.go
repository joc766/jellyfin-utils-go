package main

import (
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/joc766/jellyfin-utils-go/client"
)

func TestLibraryScan(t *testing.T) {
	for _, side := range []string{"local", "remote"} {
		t.Run(side, func(t *testing.T) {
			s := catalogServer(t, t.TempDir(), filepath.Join(t.TempDir(), "library.sqlite"))
			h := s.routes()
			bin := t.TempDir()
			t.Setenv("PATH", bin+":"+os.Getenv("PATH"))
			t.Setenv("JELLYFIN_HOST", "test")
			t.Setenv("JELLYFIN_BASE", s.root)
			t.Setenv("CALLS", filepath.Join(bin, "calls"))
			write := func(name, data string) {
				t.Helper()
				if err := os.MkdirAll(filepath.Dir(name), 0755); err != nil {
					t.Fatal(err)
				}
				if err := os.WriteFile(name, []byte(data), 0755); err != nil {
					t.Fatal(err)
				}
			}
			// Run the actual SSH script locally, emulating GNU find's -printf on macOS.
			write(filepath.Join(bin, "ssh"), `#!/bin/sh
for arg do :; done
exec sh -c "$arg"
`)
			write(filepath.Join(bin, "find"), `#!/bin/sh
case "$3" in
  0) printf '%s:1:2' "$(cat "$1")" ;;
  *) for f in "$1"/*/*.mkv; do
       [ -f "$f" ] || continue
       printf 'raw/%s\0%s\0001:2\0stamp\0' "${f#"$1"/}" "$(cat "$f")"
     done ;;
esac
`)
			write(filepath.Join(bin, "ffprobe"), `#!/bin/sh
echo probe >> "$CALLS"
for arg do :; done
case "$(cat "$arg")" in
  3) exit 1 ;;
  4) echo 55555 > "$arg" ;;
esac
echo '{"streams":[{"codec_type":"audio"},{"codec_type":"video","height":1080}],"format":{"bit_rate":"8000000"}}'
`)
			const rel = "raw/movie/A Film's Cut [imdbid-tt1234567]/Title 1.mkv"
			name := filepath.Join(s.root, rel)
			write(name, "1")
			scan := "/api/v1/library/scan?kind=all&side=" + side
			query := "/api/v1/library/videos?kind=movie&side=" + side
			run := func(cached, probed, failed int) {
				t.Helper()
				var got client.ScanResult
				raw := call(t, h, "POST", scan, "", 200)
				if err := json.Unmarshal([]byte(raw), &got); err != nil || got.Found != 1 || got.Cached != cached || got.Probed != probed || len(got.Failures) != failed {
					t.Fatalf("scan: %s, %v", raw, err)
				}
			}
			empty := func(route string) {
				t.Helper()
				if got := call(t, h, "GET", route, "", 200); strings.TrimSpace(got) != "[]" {
					t.Fatalf("unexpected videos: %s", got)
				}
			}
			empty(query + "&minHeight=1")
			run(0, 1, 0)
			run(1, 0, 0)
			var rows []libraryVideo
			data := call(t, h, "GET", query+"&minHeight=1080&minBitrate=8000000", "", 200)
			if err := json.Unmarshal([]byte(data), &rows); err != nil || len(rows) != 1 || rows[0].Path != rel || rows[0].IMDb != "tt1234567" || rows[0].Revision == "" {
				t.Fatal(data, err)
			}
			empty(query + "&minBitrate=8000001")
			empty(query + "&minHeight=1081")
			write(name, "22")
			empty(query + "&minHeight=1")
			run(0, 1, 0)
			write(name, "3")
			run(0, 0, 1)
			run(0, 0, 1)
			write(name, "4")
			run(0, 0, 1)
			if calls, err := os.ReadFile(os.Getenv("CALLS")); err != nil || strings.Count(string(calls), "probe") != 5 {
				t.Fatalf("probe calls: %s %v", calls, err)
			}
			if err := os.Remove(name); err != nil {
				t.Fatal(err)
			}
			empty(query)
			call(t, h, "GET", query+"&minHeight=-1", "", 400)
			call(t, h, "POST", scan+"&minHeight=720", "", 400)
			s.catalog.scanMu.Lock()
			defer s.catalog.scanMu.Unlock()
			call(t, h, "POST", scan, "", 409)
		})
	}
}
