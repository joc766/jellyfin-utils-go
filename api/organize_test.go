package main

import (
	"bytes"
	"context"
	"encoding/json"
	"net/http/httptest"
	"net/url"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
	"time"
)

func TestNumberedRipAndOrganize(t *testing.T) {
	s := testServer(t)
	s.live = true
	t.Setenv("PATH", s.root)
	const stub = `#!/bin/sh
set -eu
echo "$5" > "$6/same name.mkv"
`
	if err := os.WriteFile(filepath.Join(s.root, "makemkvcon"), []byte(stub), 0700); err != nil {
		t.Fatal(err)
	}
	h := s.routes()
	const dir = "raw/movie/Inception (2010) [imdbid-tt1375666]"
	body := `{"tool":"makemkv","action":"rip","source":"bd","titles":[0,3,4,7],"numbered":true,"output":"` + dir + `"}`
	if !strings.Contains(call(t, h, "POST", "/preview", body, 200), "Title 00.mkv") {
		t.Fatal("missing targets")
	}
	queueAndWait(t, h, body)
	// Another selection from this disc can reuse its folder, never its files.
	call(t, h, "POST", "/queue", body, 400)
	queueAndWait(t, h, strings.Replace(body, "[0,3,4,7]", "[2]", 1))
	if data, err := os.ReadFile(filepath.Join(s.root, dir, "Title 02.mkv")); err != nil || string(data) != "2\n" {
		t.Fatal(err, string(data))
	}
	for _, test := range []struct {
		n, role, out string
		code         int
	}{
		{"00", "feature", "Inception (2010) [imdbid-tt1375666].mkv", 200},
		{"03", "trailer", "trailer.mkv", 200},
		{"04", "extra", "extras/Making of.mkv", 200},
		{"07", "feature", "Title 07.mkv", 409},
	} {
		c := classification{Input: dir + "/Title " + test.n + ".mkv", Role: test.role, Name: "Making of"}
		payload, _ := json.Marshal(c)
		call(t, h, "POST", "/organize", string(payload), test.code)
		got, err := os.ReadFile(filepath.Join(s.root, dir, test.out))
		if err != nil || strings.TrimSpace(string(got)) != test.n[1:] {
			t.Fatal(test, err, string(got))
		}
	}
	if got, _ := os.ReadFile(filepath.Join(s.root, dir, filepath.Base(dir)+".mkv")); string(got) != "0\n" {
		t.Fatal("overwrote feature")
	}
}

func TestRipRetryAndReplacement(t *testing.T) {
	s := testServer(t)
	s.live = true
	h := s.routes()
	t.Setenv("PATH", s.root)
	dir := filepath.Join(s.root, "raw", "Disc")
	partial := filepath.Join(dir, ".Title 01", "old.mkv")
	target := filepath.Join(dir, "Title 01.mkv")
	if err := os.MkdirAll(filepath.Dir(partial), 0755); err != nil {
		t.Fatal(err)
	}
	write := func(path, content string) {
		t.Helper()
		if err := os.WriteFile(path, []byte(content), 0700); err != nil {
			t.Fatal(err)
		}
	}
	check := func(path, want string) {
		t.Helper()
		if got, err := os.ReadFile(path); err != nil || string(got) != want {
			t.Fatal(path, string(got), err)
		}
	}
	legacy := filepath.Join(dir, ".Title 01-ABCDEFGHIJKLMNOPQRSTUVWXYZ")
	if err := os.Mkdir(legacy, 0755); err != nil {
		t.Fatal(err)
	}
	other := filepath.Join(legacy, "notes.txt")
	write(other, "keep")
	write(filepath.Join(s.root, "makemkvcon"), `#!/bin/sh
set -eu
test "$6" = "$STAGE"
test ! -e "$6/old.mkv"
test ! -e "$LEGACY/old.mkv"
echo new > "$6/output.mkv"
exit "$RESULT"
`)
	t.Setenv("STAGE", filepath.Dir(partial))
	t.Setenv("LEGACY", legacy)
	t.Setenv("RESULT", "0")
	const body = `{"tool":"makemkv","action":"rip","source":"bd","titles":[1],"numbered":true,"output":"raw/Disc"}`
	queueAndWait(t, h, body)
	check(target, "new\n")
	if err := os.Mkdir(filepath.Dir(partial), 0755); err != nil {
		t.Fatal(err)
	}
	write(partial, "partial")
	write(filepath.Join(legacy, "old.mkv"), "older partial")
	write(target, "original")
	var preview plan
	if err := json.Unmarshal([]byte(call(t, h, "POST", "/preview", body, 200)), &preview); err != nil || len(preview.Existing) != 1 || preview.Existing[0] != target {
		t.Fatal(err, preview.Existing)
	}
	call(t, h, "POST", "/queue", body, 400)
	if len(preview.Incomplete) != 2 || preview.Incomplete[0] != partial {
		t.Fatal(preview.Incomplete)
	}
	paths, _ := json.Marshal(append(preview.Existing, preview.Incomplete...))
	confirmed := strings.TrimSuffix(body, "}") + `,"replace":` + string(paths) + `}`
	t.Setenv("RESULT", "1")
	call(t, h, "POST", "/queue", confirmed, 200)
	if got := call(t, h, "GET", "/progress?taskID=2", "", 200); !strings.Contains(got, `"Status":"failed"`) {
		t.Fatal(got)
	}
	check(target, "original")
	for _, path := range preview.Incomplete {
		if _, err := os.Lstat(path); !os.IsNotExist(err) {
			t.Fatal("old partial retained during failed retry", path, err)
		}
	}
	if err := json.Unmarshal([]byte(call(t, h, "POST", "/preview", body, 200)), &preview); err != nil || len(preview.Incomplete) != 1 || preview.Incomplete[0] != filepath.Join(dir, ".Title 01", "output.mkv") {
		t.Fatal(err, preview.Incomplete)
	}
	paths, _ = json.Marshal(append(preview.Existing, preview.Incomplete...))
	confirmed = strings.TrimSuffix(body, "}") + `,"replace":` + string(paths) + `}`
	t.Setenv("RESULT", "0")
	queueAndWait(t, h, confirmed)
	check(target, "new\n")
	for _, path := range preview.Incomplete {
		if _, err := os.Lstat(path); !os.IsNotExist(err) {
			t.Fatal("incomplete file left behind", path, err)
		}
	}
	check(other, "keep")
	original, err := existingTitle(target)
	if err != nil {
		t.Fatal(err)
	}
	write(target, "changed while ripping")
	if err := checkTitleTarget(target, original); err == nil {
		t.Fatal("accepted changed file")
	}
	if err := os.Remove(target); err != nil {
		t.Fatal(err)
	}
	// Completed jobs must not block a retry when the final file is gone.
	queueAndWait(t, h, body)
	check(target, "new\n")
}

func TestCancelledRipRemovesPartial(t *testing.T) {
	s := testServer(t)
	s.live = true
	h := s.routes()
	t.Setenv("PATH", s.root)
	const stub = `#!/bin/sh
set -eu
echo partial > "$6/output.mkv"
echo 'PRGV:1,2,3'
exec /bin/sleep 10
`
	if err := os.WriteFile(filepath.Join(s.root, "makemkvcon"), []byte(stub), 0700); err != nil {
		t.Fatal(err)
	}
	dir := filepath.Join(s.root, "Disc")
	if err := os.Mkdir(dir, 0755); err != nil {
		t.Fatal(err)
	}
	dest := filepath.Join(dir, "Title 01.mkv")
	if err := os.WriteFile(dest, []byte("finished"), 0600); err != nil {
		t.Fatal(err)
	}
	paths, _ := json.Marshal([]string{dest})
	body := `{"tool":"makemkv","action":"rip","source":"bd","titles":[1],"numbered":true,"output":"Disc","replace":` + string(paths) + `}`
	call(t, h, "POST", "/queue", body, 200)
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()
	states := s.queue.Subscribe(ctx, 1)
	for {
		select {
		case state, ok := <-states:
			if !ok || state.Finished {
				t.Fatal("rip ended before cancellation", state)
			}
			if state.Percent == 0 {
				continue
			}
			call(t, h, "DELETE", "/tasks/1", "", 204)
			if got := call(t, h, "GET", "/progress?taskID=1", "", 200); !strings.Contains(got, `"Status":"cancelled"`) {
				t.Fatal(got)
			}
			if entries, err := os.ReadDir(dir); err != nil || len(entries) != 1 {
				t.Fatal(entries, err)
			}
			if data, err := os.ReadFile(dest); err != nil || string(data) != "finished" {
				t.Fatal(string(data), err)
			}
			return
		case <-ctx.Done():
			t.Fatal("no rip progress")
		}
	}
}

func TestClassification(t *testing.T) {
	const dir = "raw/tv/My Show (2017–) [imdbid-tt1234567]"
	c := classification{Input: dir + "/Disc 02/Title 01.mkv", Role: "episode", Season: 2, Episode: 4}
	if out, err := c.destination(); err != nil || out != dir+"/Season 02/My Show S02E04.mkv" {
		t.Fatal(out, err)
	}
	c.Role = "extra"
	c.Name = "../outside"
	if _, err := c.destination(); err == nil {
		t.Fatal("unsafe name")
	}
	c.Input = "raw/movie/old/Title 01.mkv"
	c.Name = "safe"
	if _, err := c.destination(); err == nil {
		t.Fatal("unmatched folder")
	}
}

func TestReviewMedia(t *testing.T) {
	for _, bin := range []string{"ffmpeg", "ffprobe"} {
		if _, err := exec.LookPath(bin); err != nil {
			t.Skip(err)
		}
	}
	s := testServer(t)
	const name = "raw/movie/Clip (2000) [imdbid-tt1234567]/Title 00.mkv"
	path := filepath.Join(s.root, name)
	if err := os.MkdirAll(filepath.Dir(path), 0755); err != nil {
		t.Fatal(err)
	}
	if data, err := exec.CommandContext(t.Context(), "ffmpeg", "-v", "error", "-f", "lavfi", "-i", "testsrc2=size=160x96:rate=12", "-f", "lavfi", "-i", "sine=frequency=440", "-t", "30", "-c:v", "mpeg2video", "-c:a", "ac3", path).CombinedOutput(); err != nil {
		t.Fatal(err, string(data))
	}
	r := httptest.NewRequest("GET", "http://localhost/frame?percent=50&input="+url.QueryEscape(name), nil)
	w := httptest.NewRecorder()
	s.routes().ServeHTTP(w, r)
	if w.Code != 200 || !bytes.HasPrefix(w.Body.Bytes(), []byte{0xff, 0xd8}) {
		t.Fatal(w.Code, w.Body.String())
	}
	h := s.routes()
	for _, tt := range []struct {
		query   string
		seconds float64
	}{
		{"mode=clip&percent=50", 12}, {"mode=clip&percent=90", 3}, {"mode=full", 30},
	} {
		data := call(t, h, "GET", "/play?input="+url.QueryEscape(name)+"&"+tt.query, "", 200)
		if strings.Contains(tt.query, "mode=clip") {
			moov, mdat := strings.Index(data, "moov"), strings.Index(data, "mdat")
			if moov < 0 || mdat < moov || strings.Contains(data, "moof") {
				t.Fatal("expected a non-fragmented, fast-start MP4")
			}
			r := httptest.NewRequest("GET", "/play?input="+url.QueryEscape(name)+"&"+tt.query, nil)
			r.Header.Set("Range", "bytes=0-1")
			w := httptest.NewRecorder()
			h.ServeHTTP(w, r)
			if w.Code != 206 || w.Body.String() != data[:2] || w.Header().Get("Content-Range") != "bytes 0-1/"+strconv.Itoa(len(data)) {
				t.Fatal(w.Code, w.Header())
			}
		}
		out := filepath.Join(s.root, "preview.mp4")
		if err := os.WriteFile(out, []byte(data), 0600); err != nil {
			t.Fatal(err)
		}
		raw, err := exec.CommandContext(t.Context(), "ffprobe", "-v", "error", "-show_entries", "format=duration:stream=codec_name", "-of", "json", out).Output()
		if err != nil {
			t.Fatal(err)
		}
		var info struct {
			Format  struct{ Duration string }
			Streams []struct {
				Codec string `json:"codec_name"`
			}
		}
		if err = json.Unmarshal(raw, &info); err != nil {
			t.Fatal(err)
		}
		duration, err := strconv.ParseFloat(info.Format.Duration, 64)
		if err != nil || duration < tt.seconds-0.3 || duration > tt.seconds+0.3 || len(info.Streams) != 2 || info.Streams[0].Codec != "h264" || info.Streams[1].Codec != "aac" {
			t.Fatalf("%s: %s", tt.query, raw)
		}
	}
	call(t, h, "GET", "/play?mode=clip&percent=100&input="+url.QueryEscape(name), "", 400)
	call(t, h, "GET", "/play?mode=full&input=outside.mkv", "", 400)
	audio := "/audio/preview?percent=25&input=" + url.QueryEscape(name)
	req := httptest.NewRequest("GET", audio+"&track=0", nil)
	req.Header.Set("Range", "bytes=0-1")
	sample := httptest.NewRecorder()
	h.ServeHTTP(sample, req)
	if sample.Code != 206 || sample.Header().Get("Content-Type") != "audio/mp4" || sample.Body.Len() != 2 {
		t.Fatal(sample.Code, sample.Header())
	}
	call(t, h, "GET", audio+"&track=-1", "", 400)
	call(t, h, "GET", audio+"&track=1", "", 422)
	call(t, h, "GET", audio+"&track=0&revision=stale", "", 409)
}

func TestDeleteNumberedTitle(t *testing.T) {
	s := testServer(t)
	h := s.routes()
	const dir = "raw/movie/Clip (2000) [imdbid-tt1234567]"
	const name = dir + "/Title 00.mkv"
	path := filepath.Join(s.root, name)
	if err := os.MkdirAll(filepath.Dir(path), 0755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte("example"), 0600); err != nil {
		t.Fatal(err)
	}
	var result struct{ Revisions map[string]string }
	list := call(t, h, "GET", "/files?dir="+url.QueryEscape(dir), "", 200)
	if err := json.Unmarshal([]byte(list), &result); err != nil {
		t.Fatal(err)
	}
	body := `{"input":"` + name + `","revision":"` + result.Revisions["Title 00.mkv"] + `"}`
	call(t, h, "DELETE", "/title", strings.Replace(body, "Title 00", "trailer", 1), 400)
	call(t, h, "DELETE", "/title", strings.Replace(body, `"revision":"`, `"revision":"stale`, 1), 409)
	call(t, h, "DELETE", "/title", body, 204)
	if _, err := os.Stat(path); !os.IsNotExist(err) {
		t.Fatal("title was not deleted")
	}
}
