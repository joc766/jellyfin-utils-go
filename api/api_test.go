package main

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"net/http/httptest"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/joc766/jellyfin-utils-go/client"
	"github.com/joc766/jellyfin-utils-go/ffmpeg"
	"github.com/joc766/jellyfin-utils-go/jobs"
	"github.com/joc766/jellyfin-utils-go/makemkv"
)

func TestPanelAccess(t *testing.T) {
	t.Setenv("PANEL_DEV", "")
	h := testServer(t).routes()
	for _, host := range []string{"localhost", "192.168.1.1", "media.local", "my-mac", "my-mac.example.ts.net"} {
		origin := "http://" + host + ":8080"
		for _, r := range []*http.Request{
			httptest.NewRequest("GET", origin+"/", nil),
			httptest.NewRequest("POST", origin+"/preview", strings.NewReader(`{"tool":"makemkv","action":"drives"}`)),
		} {
			r.Header.Set("Origin", origin)
			w := httptest.NewRecorder()
			h.ServeHTTP(w, r)
			if w.Code != 200 {
				t.Errorf("%s %s: got %d", r.Method, host, w.Code)
			}
		}
	}
}

func TestPanelStorage(t *testing.T) {
	s := testServer(t)
	var disk struct{ Total, Available uint64 }
	if err := json.Unmarshal([]byte(call(t, s.routes(), "GET", "/storage", "", 200)), &disk); err != nil || disk.Total == 0 || disk.Available > disk.Total {
		t.Fatal(disk, err)
	}
	s.root = filepath.Join(s.root, "missing")
	call(t, s.routes(), "GET", "/storage", "", 503)
}

func TestEjectDiscUnavailableDuringLiveJob(t *testing.T) {
	s := testServer(t)
	call(t, s.routes(), "POST", "/disc/eject", "", http.StatusNotImplemented)
	call(t, s.routes(), "POST", "/disc/open-tray", "", http.StatusNotImplemented)
	s.live = true
	if !s.canEjectDisc() {
		return
	}
	p, err := s.disc(request{MakeOptions: makemkv.Options{Action: "drives"}}, false)
	if err != nil {
		t.Fatal(err)
	}
	// Exercise the actual live job reservation without starting an optical command.
	p.specs[0].Run = func(ctx context.Context, _ func(ffmpeg.ProgressState, *makemkv.Progress)) error {
		<-ctx.Done()
		return ctx.Err()
	}
	if _, err := s.queue.AddBatch(p.specs); err != nil {
		t.Fatal(err)
	}
	call(t, s.routes(), "POST", "/disc/eject", "", http.StatusConflict)
	call(t, s.routes(), "POST", "/disc/open-tray", "", http.StatusConflict)
}

func TestParseTrayStatus(t *testing.T) {
	status := `<statusdoc><statusfordevice><deviceStatus><mediaInfo/><mediaIsPresent/><trayState value="closed"/></deviceStatus></statusfordevice><statusfordevice><deviceStatus><trayState value="open"/></deviceStatus></statusfordevice></statusdoc>`
	trays, err := parseTrayStatus([]byte(status))
	if err != nil || len(trays) != 2 || trays[0].Media == nil || trays[0].Info == nil ||
		trays[0].Tray.State != "closed" || trays[1].Media != nil || trays[1].Tray.State != "open" {
		t.Fatalf("unexpected tray status: %+v, %v", trays, err)
	}
	if _, err := parseTrayStatus([]byte(`<statusdoc/>`)); err == nil {
		t.Fatal("accepted missing drive status")
	}
}

func TestPanelDevelopmentAccess(t *testing.T) {
	for _, mode := range []string{"", "1"} {
		t.Setenv("PANEL_DEV", mode)
		h := testServer(t).routes()
		for _, method := range []string{"OPTIONS", "POST"} {
			r := httptest.NewRequest(method, "http://localhost/preview", strings.NewReader(`{"tool":"makemkv","action":"drives"}`))
			r.Header.Set("Origin", "http://localhost:5173")
			r.Header.Set("Sec-Fetch-Site", "cross-site")
			if method == "OPTIONS" {
				r.Header.Set("Access-Control-Request-Method", "POST")
				r.Header.Set("Access-Control-Request-Headers", "content-type")
			}
			w := httptest.NewRecorder()
			h.ServeHTTP(w, r)
			cors := w.Header().Get("Access-Control-Allow-Origin")
			if mode == "1" {
				if cors != "*" || (method == "OPTIONS" && w.Code != 204) || (method == "POST" && w.Code != 200) {
					t.Fatal(method, w.Code, w.Header(), w.Body)
				}
			} else if cors != "" || (method == "POST" && w.Code != 403) {
				t.Fatal(method, w.Code, w.Header())
			}
		}
	}
}

func TestQueueOrder(t *testing.T) {
	s := testServer(t)
	h := s.routes()
	started := make(chan int, 5)
	release := make(chan struct{})
	for i := 1; i <= 5; i++ {
		id, err := s.queue.Add("test", func(ctx context.Context, _ func(ffmpeg.ProgressState, *makemkv.Progress)) error {
			started <- i
			if i == 1 {
				select {
				case <-release:
				case <-ctx.Done():
					return ctx.Err()
				}
			}
			return nil
		})
		if err != nil || id != i {
			t.Fatal(id, err)
		}
	}
	expect := func(want int) {
		t.Helper()
		select {
		case got := <-started:
			if got != want {
				t.Fatalf("job %d started, expected %d", got, want)
			}
		case <-time.After(3 * time.Second):
			t.Fatalf("job %d never started", want)
		}
	}
	expect(1)
	const path = "/queue/order"
	call(t, h, "PUT", path, `{"before":[2,3,4,5],"after":[5,3,2,4]}`, 204)
	for _, body := range []string{
		`{"before":[2,3,4,5],"after":[2,3,4,5]}`,
		`{"before":[5,3,2,4],"after":[1,5,2,4]}`,
		`{"before":[5,3,2,4],"after":[5,3,3,4]}`,
		`{"before":[5,3,2,4],"after":[5,3,4]}`,
	} {
		call(t, h, "PUT", path, body, 409)
	}
	if got := strings.TrimSpace(call(t, h, "GET", "/tasks", "", 200)); got != "[1,5,3,2,4]" {
		t.Fatal(got)
	}
	call(t, h, "DELETE", "/tasks/3", "", 204)
	call(t, h, "PUT", path, `{"before":[5,3,2,4],"after":[4,5,2,3]}`, 409)
	close(release)
	expect(5)
	expect(2)
	expect(4)
}

func testServer(t *testing.T) server {
	t.Helper()
	s := server{root: t.TempDir(), queue: jobs.New()}
	t.Cleanup(s.queue.Shutdown)
	return s
}

func call(t *testing.T, h http.Handler, method, path, body string, status int) string {
	t.Helper()
	w := httptest.NewRecorder()
	r := httptest.NewRequest(method, "http://localhost"+path, strings.NewReader(body))
	h.ServeHTTP(w, r)
	if w.Code != status {
		t.Fatalf("%s: %d: %s", path, w.Code, w.Body.String())
	}
	return w.Body.String()
}

func queueAndWait(t *testing.T, h http.Handler, body string) string {
	t.Helper()
	var result struct {
		TaskID  int
		TaskIDs []int
	}
	if err := json.Unmarshal([]byte(call(t, h, "POST", "/queue", body, 200)), &result); err != nil {
		t.Fatal(err)
	}
	if len(result.TaskIDs) == 0 || result.TaskID != result.TaskIDs[0] {
		t.Fatal(result)
	}
	var final string
	for _, id := range result.TaskIDs {
		final = waitForJob(t, h, id)
	}
	return final
}

func waitForJob(t *testing.T, h http.Handler, id int) string {
	t.Helper()
	path := "/progress?taskID=" + strconv.Itoa(id)
	data := call(t, h, "GET", path, "", 200)
	if !strings.Contains(data, "event: progress") || !strings.Contains(data, `"Status":"completed"`) {
		t.Fatal(data)
	}
	return call(t, h, "GET", path, "", 200)
}

func TestDiscAPI(t *testing.T) {
	s := testServer(t)
	h := s.routes()
	body := `{"tool":"makemkv","source":"dvd","action":"rip","output":"raw/new","title":0}`
	preview := call(t, h, "POST", "/preview", body, 200)
	if !strings.Contains(preview, `"makemkvcon","mkv","-r","--cache=512","disc:0","0"`) {
		t.Fatal(preview)
	}
	call(t, h, "POST", "/queue", body, 403)
	call(t, h, "POST", "/queue", `{"tool":"makemkv","replay":true,"action":"rip","output":"../bad","source":"bd"}`, 400)
	call(t, h, "POST", "/queue", `{"tool":"ffmpeg","args":["-y"]}`, 400)
	final := queueAndWait(t, h, `{"tool":"makemkv","action":"drives","replay":true}`)
	if !strings.Contains(final, "THE_BRUTALIST") {
		t.Fatal(final)
	}
	if files, err := os.ReadDir(s.root); err != nil || len(files) > 0 {
		t.Fatal(files, err)
	}
}

func TestMediaRoot(t *testing.T) {
	s := testServer(t)
	if err := os.Symlink(t.TempDir(), filepath.Join(s.root, "link")); err != nil {
		t.Fatal(err)
	}
	for _, name := range []string{"..", "/tmp/video.mp4", "./movie.mp4", "link/out.mp4", "folder/../bad.mp4", ""} {
		if _, err := s.path(name); err == nil {
			t.Errorf("allowed %s", name)
		}
	}
}

func TestTitleSelection(t *testing.T) {
	s := testServer(t)
	s.live = true
	h := s.routes()
	const start = `{"tool":"makemkv","action":"rip","source":"bd","drive":2,"output":"raw/Disc one",`
	for _, fields := range []string{`"titles":[]`, `"titles":[-1]`, `"titles":[null]`, `"titles":[1,1]`, `"title":0,"titles":[1]`} {
		call(t, h, "POST", "/preview", start+fields+"}", 400)
	}
	// A shorter extra can precede title zero even though its ID is higher.
	body := start + `"titles":[3,0]}`
	var preview plan
	if err := json.Unmarshal([]byte(call(t, h, "POST", "/preview", body, 200)), &preview); err != nil {
		t.Fatal(err)
	}
	if len(preview.Commands) != 2 || preview.Commands[0][5] != "3" || preview.Commands[1][5] != "0" {
		t.Fatal(preview.Commands)
	}

	// Restrict PATH to a test double: never use the system optical drive.
	t.Setenv("PATH", s.root)
	stub := `#!/bin/sh
set -eu
test "$1" = mkv
test "$4" = disc:2
echo "$5" >> "$6/ids"
echo 'PRGV:1,2,3'
`
	if err := os.WriteFile(filepath.Join(s.root, "makemkvcon"), []byte(stub), 0700); err != nil {
		t.Fatal(err)
	}
	final := queueAndWait(t, h, body)
	if !strings.Contains(final, `"TitleID":0`) || !strings.Contains(final, `"Position":1,"Count":1`) {
		t.Fatal(final)
	}
	got, err := os.ReadFile(filepath.Join(s.root, "raw/Disc one/ids"))
	if err != nil || string(got) != "3\n0\n" {
		t.Fatal(string(got), err)
	}
}

func TestIndependentRipJobs(t *testing.T) {
	s := testServer(t)
	s.live = true
	h := s.routes()
	t.Setenv("PATH", s.root)
	t.Setenv("ORDER", filepath.Join(s.root, "order"))
	stub := `#!/bin/sh
set -eu
echo "$5" >> "$ORDER"
if [ "$5" = 2 ]; then exit 1; fi
echo "$5" > "$6/title.mkv"
echo 'PRGV:1,2,3'
`
	if err := os.WriteFile(filepath.Join(s.root, "makemkvcon"), []byte(stub), 0700); err != nil {
		t.Fatal(err)
	}
	// Keep the worker occupied until we have reordered the waiting titles.
	started, release := make(chan struct{}), make(chan struct{})
	_, err := s.queue.Add("active", func(ctx context.Context, _ func(ffmpeg.ProgressState, *makemkv.Progress)) error {
		close(started)
		select {
		case <-release:
		case <-ctx.Done():
		}
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}
	<-started
	const body = `{"tool":"makemkv","action":"rip","source":"dvd","output":"raw/Disc","numbered":true,"titles":[3,0,2,4]}`
	var result struct {
		TaskID  int
		TaskIDs []int
	}
	if err := json.Unmarshal([]byte(call(t, h, "POST", "/queue", body, 200)), &result); err != nil {
		t.Fatal(err)
	}
	if result.TaskID != 2 || !slices.Equal(result.TaskIDs, []int{2, 3, 4, 5}) {
		t.Fatal(result)
	}
	// A conflict on the last title must not enqueue the first title.
	call(t, h, "POST", "/queue", strings.Replace(body, "3,0,2,4", "7,4", 1), 503)
	call(t, h, "DELETE", "/tasks/2", "", 204)
	call(t, h, "PUT", "/queue/order", `{"before":[3,4,5],"after":[5,4,3]}`, 204)
	close(release)
	last := waitForJob(t, h, 3)
	if !strings.Contains(last, `"TitleID":0`) {
		t.Fatal(last)
	}
	if got := call(t, h, "GET", "/progress?taskID=4", "", 200); !strings.Contains(got, `"Status":"failed"`) {
		t.Fatal(got)
	}
	if got, err := os.ReadFile(os.Getenv("ORDER")); err != nil || string(got) != "4\n2\n0\n" {
		t.Fatal(string(got), err)
	}
	for _, id := range []string{"04", "00"} {
		path := filepath.Join(s.root, "raw/Disc/Title "+id+".mkv")
		if got, err := os.ReadFile(path); err != nil || string(got) != id[1:]+"\n" {
			t.Fatal(string(got), err)
		}
	}
}

func TestMakeMKVExitHint(t *testing.T) {
	for _, code := range []string{"253", "1"} {
		err := exec.CommandContext(t.Context(), "sh", "-c", "exit "+code).Run()
		var exitErr *exec.ExitError
		if !errors.As(err, &exitErr) {
			t.Fatalf("expected exit error, got %v", err)
		}
		got := explainMakeMKVError(err)
		if !errors.Is(got, err) || strings.Contains(got.Error(), "MakeMKV key has expired") != (code == "253") {
			t.Errorf("exit %s: %v", code, got)
		}
	}
}

func TestEncodeAPI(t *testing.T) {
	for _, bin := range []string{"ffmpeg", "ffprobe"} {
		if _, err := exec.LookPath(bin); err != nil {
			t.Skip(err)
		}
	}
	s := catalogServer(t, t.TempDir(), filepath.Join(t.TempDir(), "catalog.sqlite"))
	h := s.routes()
	in := filepath.Join(s.root, "test video.mkv")
	cmd := exec.CommandContext(t.Context(), "ffmpeg", "-v", "error", "-f", "lavfi", "-i", "testsrc2=s=320x240:r=24", "-f", "lavfi", "-i", "sine=frequency=440", "-t", "0.5", "-c:v", "mpeg2video", "-c:a", "ac3", in)
	if log, err := cmd.CombinedOutput(); err != nil {
		t.Fatal(string(log), err)
	}
	body := `{"tool":"ffmpeg","source":"dvd","input":"test video.mkv","output":"compressed/out.mp4","height":120,"deinterlace":"yadif","preset":"fast","tune":"film"}`
	final := queueAndWait(t, h, body)
	if !strings.Contains(final, `"Percent":100`) {
		t.Fatal(final)
	}
	probe := call(t, h, "GET", "/probe?input=compressed/out.mp4", "", 200)
	for _, want := range []string{`"codec_name":"h264"`, `"Height":120`, `"Width":160`, `"codec_name":"aac"`} {
		if !strings.Contains(probe, want) {
			t.Error(probe)
		}
	}
	call(t, h, "POST", "/queue", body, 400)
	call(t, h, "POST", "/queue", `{"tool":"ffmpeg","input":"compressed/out.mp4","output":"compressed/out.mp4","overwrite":true,"source":"bd"}`, 400)

	twoPass := `{"tool":"ffmpeg","source":"dvd","input":"test video.mkv","output":"compressed/movie/Film/Film.mp4","versionTag":"Grain test","height":120,"deinterlace":"yadif","preset":"fast","rateControl":"two-pass","videoKbps":400,"audio":"copy"}`
	const tagged = "compressed/movie/Film/Film - Grain test.mp4"
	var preview plan
	if err := json.Unmarshal([]byte(call(t, h, "POST", "/preview", twoPass, 200)), &preview); err != nil ||
		len(preview.Commands) != 2 || preview.Commands[1][len(preview.Commands[1])-1] != filepath.Join(s.root, tagged) {
		t.Fatalf("preview: %+v %v", preview, err)
	}
	call(t, h, "POST", "/preview", strings.Replace(twoPass, "Grain test", "Grain/test", 1), 400)
	final = queueAndWait(t, h, twoPass)
	if !strings.Contains(final, `"EncodePass":2`) || !strings.Contains(final, `"Percent":100`) || len(s.queue.List()) != 2 {
		t.Fatal(final)
	}
	encoded, err := ffmpeg.Probe(t.Context(), filepath.Join(s.root, tagged))
	if err != nil || encoded.Video.Codec != "h264" || encoded.Video.Height != 120 || len(encoded.Audio) != 2 || encoded.Audio[0].Codec != "aac" || encoded.Audio[1].Codec != "ac3" {
		t.Fatalf("output: %+v %v", encoded, err)
	}
	if files, err := os.ReadDir(filepath.Join(s.root, "compressed")); err != nil || len(files) != 2 {
		t.Fatalf("unexpected files: %v %v", files, err)
	}
	var tag string
	if err := s.catalog.db.QueryRow(`SELECT version_tag FROM media_tags WHERE location=?`, "local:"+tagged).Scan(&tag); err != nil || tag != "Grain test" {
		t.Fatalf("encoded version tag = %q, %v", tag, err)
	}
	call(t, h, "POST", "/queue", twoPass, 400)

	server := httptest.NewServer(h)
	defer server.Close()
	native, err := client.New(server.URL)
	if err != nil {
		t.Fatal(err)
	}
	var spec map[string]any
	if err := json.Unmarshal([]byte(twoPass), &spec); err != nil {
		t.Fatal(err)
	}
	var review client.Plan
	if err := native.Call(t.Context(), "POST", "/api/v1/jobs/preview", spec, &review); err != nil ||
		!slices.Equal(review.Existing, []string{tagged}) || review.Revisions[tagged] == "" {
		t.Fatalf("replacement review: %+v %v", review, err)
	}
	spec["overwrite"] = true
	spec["replaceRevisions"] = map[string]string{tagged: "stale"}
	err = native.Call(t.Context(), "POST", "/api/v1/jobs", spec, nil)
	var conflict *client.APIError
	if !errors.As(err, &conflict) || conflict.Status != http.StatusConflict || len(s.queue.List()) != 2 {
		t.Fatalf("stale replacement should not enqueue: %v", err)
	}
	spec["replaceRevisions"] = review.Revisions
	var accepted client.Submission
	if err := native.Call(t.Context(), "POST", "/api/v1/jobs", spec, &accepted); err != nil || len(accepted.JobIDs) != 1 {
		t.Fatalf("confirmed replacement: %+v %v", accepted, err)
	}
	if err := native.Watch(t.Context(), accepted.JobIDs[0], func(job client.Job) error {
		if job.Finished && job.Status != "completed" {
			return errors.New(job.Error)
		}
		return nil
	}); err != nil {
		t.Fatal(err)
	}
}

func TestTwoPassCleanup(t *testing.T) {
	for _, scenario := range []string{"failed analysis", "failed final pass", "cancelled", "changed input", "changed output"} {
		t.Run(scenario, func(t *testing.T) {
			s := testServer(t)
			writeTestMedia(t, s.root, "raw/input.mkv", "original")
			writeTestMedia(t, s.root, "compressed/movie.mp4", "existing")
			tools := t.TempDir()
			t.Setenv("PATH", tools+string(os.PathListSeparator)+os.Getenv("PATH"))
			t.Setenv("SCENARIO", scenario)
			for name, script := range map[string]string{
				"ffprobe": `echo '{"streams":[{"codec_type":"video","width":320,"height":240}],"format":{"duration":"10"}}'`,
				"ffmpeg": `case " $* " in
  *" -pass 1 "*)
    echo stats > x264-0.log
    [ "$SCENARIO" != "failed analysis" ] || exit 1
    echo out_time_us=10000000
    echo progress=end
    ;;
  *" -pass 2 "*)
    [ -s x264-0.log ] || exit 2
    echo partial > video.mp4
    [ "$SCENARIO" != "failed final pass" ] || exit 1
    ;;
  *) exit 3 ;;
esac`,
			} {
				if err := os.WriteFile(filepath.Join(tools, name), []byte("#!/bin/sh\n"+script+"\n"), 0755); err != nil {
					t.Fatal(err)
				}
			}
			p, err := s.encode(t.Context(), request{Input: "raw/input.mkv", Output: "compressed/movie.mp4", Options: ffmpeg.Options{Source: "bd", RateControl: "two-pass", VideoKbps: 10000, Overwrite: true}}, false)
			if err != nil || len(p.specs) != 1 {
				t.Fatalf("%v %v", p, err)
			}
			ctx, cancel := context.WithCancel(t.Context())
			defer cancel()
			var seen []int
			err = p.specs[0].Run(ctx, func(state ffmpeg.ProgressState, _ *makemkv.Progress) {
				seen = append(seen, state.EncodePass)
				if state.EncodePass == 1 && state.Percent == 50 {
					switch scenario {
					case "cancelled":
						cancel()
					case "changed input":
						writeTestMedia(t, s.root, "raw/input.mkv", "a different input")
					case "changed output":
						writeTestMedia(t, s.root, "compressed/movie.mp4", "other operation")
					}
				}
			})
			if err == nil || slices.Contains(seen, 2) != (scenario == "failed final pass") {
				t.Fatalf("passes %v, err %v", seen, err)
			}
			if scenario == "cancelled" && !errors.Is(err, context.Canceled) {
				t.Fatal(err)
			}
			files, err := os.ReadDir(filepath.Join(s.root, "compressed"))
			if err != nil || len(files) != 1 {
				t.Fatalf("unexpected files: %v %v", files, err)
			}
			want := "existing"
			if scenario == "changed output" {
				want = "other operation"
			}
			if got, err := os.ReadFile(filepath.Join(s.root, "compressed/movie.mp4")); err != nil || string(got) != want {
				t.Fatalf("destination: %q %v", got, err)
			}
		})
	}
}
