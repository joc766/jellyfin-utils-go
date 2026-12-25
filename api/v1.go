package main

import (
	_ "embed"
	"fmt"
	"log"
	"mime"
	"net/http"
	"strconv"
	"strings"

	"github.com/joc766/jellyfin-utils-go/client"
	"github.com/joc766/jellyfin-utils-go/jobs"
)

//go:embed openapi.yaml
var openAPI []byte

// Keep successful media and event responses streaming. Only error bodies
// emitted by shared handlers are translated into the v1 JSON envelope.
type v1Response struct {
	http.ResponseWriter
	status int
	error  strings.Builder
}

func (w *v1Response) Unwrap() http.ResponseWriter { return w.ResponseWriter }

func (w *v1Response) WriteHeader(status int) {
	if w.status != 0 {
		return
	}
	w.status = status
	if status < 400 {
		w.ResponseWriter.WriteHeader(status)
	}
}

func (w *v1Response) Write(data []byte) (int, error) {
	if w.status >= 400 {
		return w.error.Write(data)
	}
	if w.status == 0 {
		w.WriteHeader(http.StatusOK)
	}
	return w.ResponseWriter.Write(data)
}

func (w *v1Response) finish() {
	if w.status < 400 {
		return
	}
	message := strings.TrimSpace(w.error.String())
	if message == "" {
		message = http.StatusText(w.status)
	}
	code := "internal_error"
	switch w.status {
	case 400:
		code = "invalid_request"
	case 403:
		code = "forbidden"
	case 404:
		code = "not_found"
	case 405:
		code = "method_not_allowed"
	case 409:
		code = "conflict"
	case 413:
		code = "request_too_large"
	case 415:
		code = "unsupported_media_type"
	case 416:
		code = "invalid_range"
	case 422:
		code = "unprocessable"
	case 501:
		code = "unsupported"
	case 502:
		code = "upstream_error"
	case 503:
		code = "unavailable"
	}
	w.Header().Del("Content-Length")
	w.Header().Set("Content-Type", "application/json")
	w.Header().Set("Cache-Control", "no-store")
	w.ResponseWriter.WriteHeader(w.status)
	respond(w.ResponseWriter, map[string]any{"error": map[string]string{"code": code, "message": message}})
}

func isV1(w http.ResponseWriter) bool {
	_, ok := w.(*v1Response)
	return ok
}

func respondSubmission(w http.ResponseWriter, ids []int, legacy any) {
	if isV1(w) {
		w.Header().Set("Location", fmt.Sprintf("/api/v1/jobs/%d", ids[0]))
		w.Header().Set("Content-Type", "application/json")
		w.Header().Set("Cache-Control", "no-store")
		w.WriteHeader(http.StatusAccepted)
		respond(w, client.Submission{JobIDs: ids})
		return
	}
	respond(w, legacy)
}

func (s server) v1Routes(legacy *http.ServeMux) http.Handler {
	mux := http.NewServeMux()
	mux.HandleFunc("GET /jobs", s.v1JobList)
	mux.HandleFunc("POST /jobs", s.submit)
	mux.HandleFunc("POST /jobs/preview", s.submit)
	mux.HandleFunc("GET /jobs/history", s.v1JobHistory)
	mux.HandleFunc("GET /jobs/{id}", s.v1Job)
	mux.HandleFunc("GET /jobs/{id}/events", s.v1JobEvents)
	mux.HandleFunc("GET /library/title", s.titleDetail)
	mux.HandleFunc("POST /library/scan", s.libraryVideos)
	mux.HandleFunc("GET /library/videos", s.libraryVideos)
	mux.HandleFunc("GET /omdb/artwork", s.previewOMDbArtwork)
	mux.HandleFunc("GET /openapi.yaml", func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/yaml")
		w.Write(openAPI)
	})
	// Reuse the legacy handlers for job commands and for domains whose
	// resource payloads are already in use by the web panel.
	commands := map[string]string{
		"PUT /jobs/order":        "/queue/order",
		"DELETE /jobs/{id}":      "/tasks/{id}",
		"POST /jobs/{id}/pause":  "/tasks/{id}/pause",
		"POST /jobs/{id}/resume": "/tasks/{id}/resume",
	}
	for pattern, target := range commands {
		mux.HandleFunc(pattern, func(w http.ResponseWriter, r *http.Request) {
			destination := target
			if strings.Contains(target, "{id}") {
				id, ok := s.v1JobID(w, r)
				if !ok {
					return
				}
				destination = strings.ReplaceAll(target, "{id}", strconv.Itoa(id))
			}
			r.URL.Path = destination
			r.URL.RawPath = ""
			legacy.ServeHTTP(w, r)
		})
	}
	route := http.StripPrefix("/api/v1", http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch {
		case strings.HasPrefix(r.URL.Path, "/api/"),
			r.URL.Path == "/queue", strings.HasPrefix(r.URL.Path, "/queue/"),
			r.URL.Path == "/preview", r.URL.Path == "/progress", r.URL.Path == "/tasks", strings.HasPrefix(r.URL.Path, "/tasks/"):
			http.NotFound(w, r)
		case r.URL.Path == "/jobs", strings.HasPrefix(r.URL.Path, "/jobs/"), r.URL.Path == "/library/title",
			r.URL.Path == "/library/scan", r.URL.Path == "/library/videos", r.URL.Path == "/openapi.yaml":
			mux.ServeHTTP(w, r)
		default:
			legacy.ServeHTTP(w, r)
		}
	}))
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		out := &v1Response{ResponseWriter: w}
		if err := checkSettingsOrigin.Check(r); err != nil {
			http.Error(out, "Cross-origin writes are not allowed on the API", http.StatusForbidden)
		} else if r.Method != http.MethodGet && r.Method != http.MethodHead && r.ContentLength != 0 {
			contentType, _, _ := mime.ParseMediaType(r.Header.Get("Content-Type"))
			if contentType != "application/json" {
				http.Error(out, "Send request bodies as application/json", http.StatusUnsupportedMediaType)
			} else {
				route.ServeHTTP(out, r)
			}
		} else {
			route.ServeHTTP(out, r)
		}
		out.finish()
	})
}

func (s server) previewView(p plan) client.Plan {
	relative := func(paths []string) []string {
		result := make([]string, 0, len(paths))
		for _, name := range paths {
			result = append(result, s.replacementPath(true, name))
		}
		return result
	}
	revisions := make(map[string]string, len(p.Revisions))
	for name, revision := range p.Revisions {
		revisions[s.replacementPath(true, name)] = revision
	}
	return client.Plan{Label: p.Label, Command: p.Command, Commands: p.Commands, Targets: relative(p.Targets),
		Existing: relative(p.Existing), Incomplete: relative(p.Incomplete), Revisions: revisions}
}

func jobView(s jobs.State) client.Job {
	return client.Job{
		ID: s.ID, Label: s.Label, Status: s.Status, Finished: s.Finished, Failed: s.Failed,
		Error: s.ErrMsg, Percent: s.Percent, PositionSeconds: s.OutTimeSeconds, DurationSeconds: s.Duration,
		ElapsedSeconds: s.ElapsedSeconds, RemainingSeconds: s.RemainingSeconds, QueuedAt: s.QueuedAt, EndedAt: s.EndedAt,
		Bytes: s.TotalSize, Speed: s.Speed, EncodePass: s.EncodePass, TransferBytesPerSecond: s.TransferBytesPerSecond,
		TransferTotalBytes: s.TransferTotalBytes, TransferPhase: s.TransferPhase,
		CanPause: s.CanPause, CleaningUp: s.CleaningUp, Media: s.Media, MakeMKV: s.MakeMKV,
	}
}

func jobPage(states []jobs.State) client.JobPage {
	page := client.JobPage{Jobs: make([]client.Job, 0, len(states))}
	for _, state := range states {
		page.Jobs = append(page.Jobs, jobView(state))
	}
	return page
}

func (s server) v1JobList(w http.ResponseWriter, r *http.Request) {
	respond(w, jobPage(s.queue.List()))
}

func (s server) v1JobHistory(w http.ResponseWriter, r *http.Request) {
	if s.catalog == nil {
		http.Error(w, "No job catalog", http.StatusServiceUnavailable)
		return
	}
	query := r.URL.Query()
	before, limit := 0, 50
	for key, number := range map[string]*int{"beforeId": &before, "limit": &limit} {
		if query.Has(key) {
			value, err := strconv.Atoi(query.Get(key))
			if err != nil || value < 1 || (key == "limit" && value > 100) {
				http.Error(w, "Invalid "+key, http.StatusBadRequest)
				return
			}
			*number = value
		}
	}
	filter := "WHERE ended>0"
	args := []any{}
	if before != 0 {
		filter += " AND id<?"
		args = append(args, before)
	}
	if folder := query.Get("folder"); folder != "" {
		filter += " AND folder=?"
		args = append(args, folder)
	}
	states, err := s.catalog.history(filter+" ORDER BY id DESC LIMIT ?", append(args, limit+1)...)
	if err != nil {
		log.Printf("read v1 job history: %v", err)
		http.Error(w, "Could not read job history", http.StatusInternalServerError)
		return
	}
	page := jobPage(states[:min(len(states), limit)])
	if len(states) > limit {
		page.NextBeforeID = states[limit-1].ID
	}
	respond(w, page)
}

func (s server) v1JobID(w http.ResponseWriter, r *http.Request) (int, bool) {
	id, err := strconv.Atoi(r.PathValue("id"))
	if err != nil || id < 1 {
		http.Error(w, "Invalid job ID", http.StatusBadRequest)
		return 0, false
	}
	return id, true
}

func (s server) findV1Job(w http.ResponseWriter, id int) (jobs.State, bool) {
	if snapshot, ok := s.queue.Snapshot(id); ok {
		return snapshot, true
	}
	if s.catalog != nil {
		states, err := s.catalog.history("WHERE id=? AND ended>0", id)
		if err != nil {
			log.Printf("read v1 job %d: %v", id, err)
			http.Error(w, "Could not read job", http.StatusInternalServerError)
			return jobs.State{}, false
		}
		if len(states) != 0 {
			return states[0], true
		}
	}
	http.Error(w, "Unknown job", http.StatusNotFound)
	return jobs.State{}, false
}

func (s server) v1Job(w http.ResponseWriter, r *http.Request) {
	if id, ok := s.v1JobID(w, r); ok {
		if state, ok := s.findV1Job(w, id); ok {
			respond(w, jobView(state))
		}
	}
}

func (s server) v1JobEvents(w http.ResponseWriter, r *http.Request) {
	id, ok := s.v1JobID(w, r)
	if !ok {
		return
	}
	updates := s.queue.Subscribe(r.Context(), id)
	if updates == nil {
		state, found := s.findV1Job(w, id)
		if !found {
			return
		}
		snapshot := make(chan jobs.State, 1)
		snapshot <- state
		close(snapshot)
		updates = snapshot
	}
	writeProgress(w, updates, true)
}
