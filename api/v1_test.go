package main

import (
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"net/http/httptest"
	"net/url"
	"path/filepath"
	"strings"
	"testing"

	"github.com/joc766/jellyfin-utils-go/client"
	"github.com/joc766/jellyfin-utils-go/ffmpeg"
	"github.com/joc766/jellyfin-utils-go/jobs"
)

func TestV1Jobs(t *testing.T) {
	s := catalogServer(t, t.TempDir(), filepath.Join(t.TempDir(), "library.sqlite"))
	for _, id := range []int{100, 101, 102} {
		if err := s.catalog.saveJobs([]jobs.State{{ID: id, Status: "completed", EndedAt: int64(id),
			ProgressState: ffmpeg.ProgressState{Finished: true}}}); err != nil {
			t.Fatal(err)
		}
	}
	ts := httptest.NewServer(s.routes())
	defer ts.Close()
	api, err := client.New(ts.URL)
	if err != nil {
		t.Fatal(err)
	}
	ctx := t.Context()
	var page client.JobPage
	if err := api.Call(ctx, "GET", "/api/v1/jobs/history?limit=2", nil, &page); err != nil ||
		len(page.Jobs) != 2 || page.Jobs[0].ID != 102 || page.NextBeforeID != 101 {
		t.Fatalf("first page: %+v, %v", page, err)
	}
	page = client.JobPage{}
	if err := api.Call(ctx, "GET", "/api/v1/jobs/history?limit=2&beforeId=101", nil, &page); err != nil ||
		len(page.Jobs) != 1 || page.Jobs[0].ID != 100 || page.NextBeforeID != 0 {
		t.Fatalf("second page: %+v, %v", page, err)
	}
	var job client.Job
	if err := api.Call(ctx, "GET", "/api/v1/jobs/100", nil, &job); err != nil || job.ID != 100 || !job.Finished {
		t.Fatalf("catalog lookup: %+v, %v", job, err)
	}
	if err := api.Watch(ctx, 100, func(job client.Job) error {
		if job.ID != 100 || !job.Finished {
			return fmt.Errorf("unexpected historical snapshot: %+v", job)
		}
		return nil
	}); err != nil {
		t.Fatal(err)
	}
	request := json.RawMessage(`{"tool":"makemkv","action":"drives","replay":true}`)
	var plan client.Plan
	if err := api.Call(ctx, "POST", "/api/v1/jobs/preview", request, &plan); err != nil || len(plan.Command) == 0 {
		t.Fatalf("preview: %+v, %v", plan, err)
	}
	var submission client.Submission
	if err := api.Call(ctx, "POST", "/api/v1/jobs", request, &submission); err != nil || len(submission.JobIDs) != 1 {
		t.Fatalf("submit: %+v, %v", submission, err)
	}
	if err := api.Watch(ctx, submission.JobIDs[0], func(job client.Job) error {
		if job.Finished && job.Status != "completed" {
			return fmt.Errorf("unexpected terminal state: %+v", job)
		}
		return nil
	}); err != nil {
		t.Fatal(err)
	}
	err = api.Call(ctx, "GET", "/api/v1/jobs/10000", nil, nil)
	var apiErr *client.APIError
	if !errors.As(err, &apiErr) || apiErr.Status != 404 || apiErr.Code != "not_found" {
		t.Fatalf("expected structured not-found error, got %v", err)
	}
}

func TestV1WriteProtection(t *testing.T) {
	t.Setenv("PANEL_DEV", "1")
	s := testServer(t)
	h := s.routes()
	for _, test := range []struct {
		origin, contentType, code string
		status                    int
	}{
		{"http://elsewhere.local", "application/json", "forbidden", 403},
		{"", "text/plain", "unsupported_media_type", 415},
	} {
		r := httptest.NewRequest("POST", "http://mini.local/api/v1/jobs", strings.NewReader(`{"tool":"makemkv","action":"drives","replay":true}`))
		r.Header.Set("Origin", test.origin)
		r.Header.Set("Content-Type", test.contentType)
		w := httptest.NewRecorder()
		h.ServeHTTP(w, r)
		if w.Code != test.status || w.Header().Get("Access-Control-Allow-Origin") != "" ||
			!strings.Contains(w.Body.String(), `"code":"`+test.code+`"`) {
			t.Fatalf("unexpected response: %d %s", w.Code, w.Body.String())
		}
	}
	if jobs := s.queue.List(); len(jobs) != 0 {
		t.Fatalf("blocked requests queued jobs: %+v", jobs)
	}
}

func TestV1TitleSources(t *testing.T) {
	t.Setenv("JELLYFIN_HOST", "")
	s := catalogServer(t, t.TempDir(), filepath.Join(t.TempDir(), "library.sqlite"))
	const folder = "Show (2001) [imdbid-tt1234567]"
	const raw = "raw/tv/" + folder + "/Season 01/Show S01E01.mkv"
	const encoded = "compressed/tv/" + folder + "/Season 01/Custom encode.mp4"
	const imported = "compressed/tv/" + folder + "/Season 01/Show S01E01.mp4"
	for _, file := range []string{raw, encoded, imported} {
		writeTestMedia(t, s.root, file, "media")
	}
	rev, _, err := s.fileVersion(encoded)
	if err != nil {
		t.Fatal(err)
	}
	rawPath := raw
	if err := s.catalog.saveDetails("local:"+encoded, rev, nil, &ffmpeg.Options{}, &rawPath); err != nil {
		t.Fatal(err)
	}
	h := s.routes()
	details := func() titleDetails {
		t.Helper()
		var result titleDetails
		query := url.Values{"kind": {"tv"}, "folder": {folder}}
		if err := json.Unmarshal([]byte(call(t, h, "GET", "/api/v1/library/title?"+query.Encode(), "", 200)), &result); err != nil {
			t.Fatal(err)
		}
		if len(result.Inventories) != 2 || result.Inventories[0].RemoteError == "" || len(result.Files) != 3 {
			t.Fatalf("unexpected partial title inventory: %+v", result)
		}
		return result
	}
	findSource := func(result titleDetails, output string) *titleSource {
		t.Helper()
		for _, file := range result.Files {
			if file.Local != nil && file.Local.Path == output {
				return file.Source
			}
		}
		t.Fatalf("missing %s: %+v", output, result.Files)
		return nil
	}
	initial := details()
	if link := findSource(initial, encoded); link.Kind != "recorded" || link.Path != raw || link.FileID == "" {
		t.Fatalf("bad recorded source: %+v", link)
	}
	if link := findSource(initial, imported); link.Kind != "assumed" || link.Path != raw {
		t.Fatalf("bad assumed source: %+v", link)
	}
	importedRevision, _, err := s.fileVersion(imported)
	if err != nil {
		t.Fatal(err)
	}
	noSource := ""
	if err := s.saveRawSource(rawSourceRequest{Output: imported, OutputRevision: importedRevision, Raw: &noSource}); err != nil {
		t.Fatal(err)
	}
	if link := findSource(details(), imported); link.Kind != "selected" || link.Choice == nil || *link.Choice != "" || link.FileID != "" {
		t.Fatalf("bad explicit no-source choice: %+v", link)
	}
	tagged, err := s.renameVersion(versionTagRequest{Path: encoded, Revision: rev, Tag: "new"})
	if err != nil {
		t.Fatal(err)
	}
	if link := findSource(details(), tagged); link.Kind != "recorded" {
		t.Fatalf("tag rename lost recorded source: %+v", link)
	}
	writeTestMedia(t, s.root, tagged, "a different file")
	if link := findSource(details(), tagged); link.Kind == "recorded" {
		t.Fatalf("replaced encode retained stale recorded source: %+v", link)
	}
}

func TestV1CompressedRange(t *testing.T) {
	s := testServer(t)
	const name = "compressed/movie/Film/Film.mp4"
	writeTestMedia(t, s.root, name, "video bytes")
	r := httptest.NewRequest(http.MethodGet, "/api/v1/media/play?side=local&path="+url.QueryEscape(name), nil)
	r.Header.Set("Range", "bytes=2-6")
	w := httptest.NewRecorder()
	s.routes().ServeHTTP(w, r)
	if w.Code != 206 || w.Header().Get("Content-Range") != "bytes 2-6/11" || w.Body.String() != "deo b" {
		t.Fatalf("unexpected range: %d %v %q", w.Code, w.Header(), w.Body.String())
	}
}
