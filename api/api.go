package main

import (
	"context"
	"embed"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"log"
	"net"
	"net/http"
	"os"
	"os/signal"
	"path/filepath"
	"strconv"
	"strings"
	"syscall"
	"time"

	"github.com/joc766/jellyfin-utils-go/ffmpeg"
	"github.com/joc766/jellyfin-utils-go/jobs"
)

//go:embed panel
var panel embed.FS

type server struct {
	root    string
	live    bool
	queue   *jobs.Queue
	catalog *catalog
}

func respond(w http.ResponseWriter, value any) {
	w.Header().Set("Content-Type", "application/json")
	w.Header().Set("Cache-Control", "no-store")
	if err := json.NewEncoder(w).Encode(value); err != nil {
		log.Print(err)
	}
}

func (s server) routes() http.Handler {
	mux := http.NewServeMux()
	if s.catalog != nil {
		s.movieRoutes(mux)
	}
	files, _ := fs.Sub(panel, "panel")
	static := http.FileServerFS(files)
	registerRuneWeb(mux)
	mux.HandleFunc("GET /", func(w http.ResponseWriter, r *http.Request) {
		if isV1(w) {
			http.NotFound(w, r)
			return
		}
		static.ServeHTTP(w, r)
	})
	mux.HandleFunc("GET /storage", s.storage)
	mux.HandleFunc("GET /files", s.files)
	mux.HandleFunc("POST /omdb/search", s.searchOMDB)
	if s.preferences() != nil {
		mux.HandleFunc("GET /settings", s.getSettings)
		mux.HandleFunc("PUT /settings", s.putSettings)
	}
	mux.HandleFunc("GET /frame", s.frame)
	mux.HandleFunc("GET /media/play", s.playCompressed)
	play := s.playback()
	mux.HandleFunc("GET /play", play)
	mux.HandleFunc("GET /audio/preview", play)
	mux.HandleFunc("DELETE /title", s.deleteTitle)
	mux.HandleFunc("POST /organize", s.organize)
	mux.HandleFunc("GET /disc/folders", s.discFolders)
	mux.HandleFunc("POST /disc/eject", s.ejectDisc)
	mux.HandleFunc("POST /disc/open-tray", s.openTray)
	mux.HandleFunc("GET /config", func(w http.ResponseWriter, r *http.Request) {
		host, _ := os.Hostname()
		respond(w, map[string]any{"host": host, "root": s.root, "live": s.live, "canEjectDisc": s.canEjectDisc(),
			"presets": ffmpeg.Presets, "tunes": ffmpeg.Tunes, "omdbConfigured": s.preferences().omdbKey() != ""})
	})
	mux.HandleFunc("GET /probe", func(w http.ResponseWriter, r *http.Request) {
		input, err := s.input(r.URL.Query().Get("input"))
		if err != nil {
			http.Error(w, err.Error(), 400)
			return
		}
		info, err := os.Stat(input)
		if err != nil {
			http.Error(w, err.Error(), 400)
			return
		}
		m, err := ffmpeg.Probe(r.Context(), input)
		if err != nil {
			http.Error(w, err.Error(), 400)
			return
		}
		if err := checkTitleTarget(input, info); err != nil {
			http.Error(w, err.Error(), 409)
			return
		}
		respond(w, struct {
			ffmpeg.Media
			Revision string
		}{m, revision(info)})
	})
	mux.HandleFunc("POST /queue", s.submit)
	mux.HandleFunc("PUT /queue/order", func(w http.ResponseWriter, r *http.Request) {
		var order struct{ Before, After []int }
		d := json.NewDecoder(http.MaxBytesReader(w, r.Body, 4096))
		d.DisallowUnknownFields()
		if d.Decode(&order) != nil || d.Decode(new(any)) != io.EOF || order.Before == nil || order.After == nil {
			http.Error(w, "expected before and after arrays of waiting job IDs", 400)
			return
		}
		if err := s.queue.Reorder(order.Before, order.After); err != nil {
			http.Error(w, err.Error(), 409)
			return
		}
		w.WriteHeader(http.StatusNoContent)
	})
	mux.HandleFunc("POST /preview", s.submit)
	mux.HandleFunc("GET /tasks", func(w http.ResponseWriter, r *http.Request) {
		states := s.queue.List()
		if r.URL.Query().Has("details") {
			respond(w, states)
			return
		}
		ids := []int{}
		for _, state := range states {
			if !state.Finished {
				ids = append(ids, state.ID)
			}
		}
		respond(w, ids)
	})
	mux.HandleFunc("DELETE /tasks/{id}", func(w http.ResponseWriter, r *http.Request) {
		id, _ := strconv.Atoi(r.PathValue("id"))
		if !s.queue.Cancel(id) {
			http.Error(w, "job cannot be cancelled right now", 409)
			return
		}
		w.WriteHeader(204)
	})
	mux.HandleFunc("POST /tasks/{id}/pause", func(w http.ResponseWriter, r *http.Request) {
		id, _ := strconv.Atoi(r.PathValue("id"))
		if !s.queue.Pause(id) {
			http.Error(w, "job cannot be paused right now", 409)
			return
		}
		w.WriteHeader(204)
	})
	mux.HandleFunc("POST /tasks/{id}/resume", func(w http.ResponseWriter, r *http.Request) {
		id, _ := strconv.Atoi(r.PathValue("id"))
		if err := s.queue.Resume(id); err != nil {
			http.Error(w, err.Error(), 409)
			return
		}
		w.WriteHeader(204)
	})
	mux.HandleFunc("GET /progress", s.progress)
	versioned := s.v1Routes(mux)
	// Accept any hostname. Cross-origin browser writes require development mode.
	protected := http.NewCrossOriginProtection().Handler(mux)
	dev := os.Getenv("PANEL_DEV") == "1"
	if dev {
		log.Print("WARNING: PANEL_DEV allows any website to read media, control jobs and delete files")
	}
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Security-Policy", "default-src 'self'; frame-ancestors 'none'")
		if r.URL.Path == "/api/v1" {
			http.Redirect(w, r, "/api/v1/", http.StatusPermanentRedirect)
			return
		}
		if strings.HasPrefix(r.URL.Path, "/api/v1/") {
			versioned.ServeHTTP(w, r)
			return
		}
		if dev {
			w.Header().Set("Access-Control-Allow-Origin", "*")
			if r.Method == http.MethodOptions {
				w.Header().Set("Access-Control-Allow-Methods", "GET, HEAD, POST, PUT, DELETE, OPTIONS")
				w.Header().Set("Access-Control-Allow-Headers", "Content-Type, Range, Last-Event-ID")
				w.WriteHeader(http.StatusNoContent)
				return
			}
			mux.ServeHTTP(w, r)
			return
		}
		protected.ServeHTTP(w, r)
	})
}

func (s server) submit(w http.ResponseWriter, r *http.Request) {
	var req request
	// A replacement batch includes each confirmed path and its revision.
	d := json.NewDecoder(http.MaxBytesReader(w, r.Body, 128<<10))
	d.DisallowUnknownFields()
	if err := d.Decode(&req); err != nil {
		http.Error(w, err.Error(), 400)
		return
	}
	if d.Decode(new(any)) != io.EOF {
		http.Error(w, "expected one JSON object", 400)
		return
	}
	preview := r.URL.Path == "/preview" || r.URL.Path == "/jobs/preview"
	req.versioned = isV1(w)
	if req.Tool == "makemkv" && !preview && !req.Replay && !s.live {
		http.Error(w, "live MakeMKV disabled; select replay or preview", 403)
		return
	}
	p, err := s.plan(r.Context(), req, preview)
	if err != nil {
		status := http.StatusBadRequest
		if req.versioned && errors.Is(err, errStalePlan) {
			status = http.StatusConflict
		}
		http.Error(w, err.Error(), status)
		return
	}
	if preview {
		if isV1(w) {
			respond(w, s.previewView(p))
			return
		}
		respond(w, p)
		return
	}
	ids, err := s.queue.AddBatch(p.specs)
	if err != nil {
		http.Error(w, err.Error(), 503)
		return
	}
	respondSubmission(w, ids, map[string]any{"taskID": ids[0], "taskIDs": ids})
}

func (s server) progress(w http.ResponseWriter, r *http.Request) {
	id, _ := strconv.Atoi(r.URL.Query().Get("taskID"))
	updates := s.queue.Subscribe(r.Context(), id)
	if updates == nil {
		http.Error(w, "unknown task", 404)
		return
	}
	writeProgress(w, updates, false)
}

func writeProgress(w http.ResponseWriter, updates <-chan jobs.State, versioned bool) {
	w.Header().Set("Content-Type", "text/event-stream")
	w.Header().Set("Cache-Control", "no-store")
	rc := http.NewResponseController(w)
	for state := range updates {
		var snapshot any = state
		if versioned {
			snapshot = jobView(state)
		}
		data, err := json.Marshal(snapshot)
		if err != nil {
			return
		}
		if _, err = fmt.Fprintf(w, "event: progress\ndata: %s\n\n", data); err != nil {
			return
		}
		if rc.Flush() != nil {
			return
		}
	}
}

func main() {
	dir, err := stateDirectory()
	if err != nil {
		log.Fatal(err)
	}
	preferences, err := openSettings(dir)
	if err != nil {
		log.Fatal(err)
	}
	defer preferences.db.Close()
	root := os.Getenv("MEDIA_ROOT")
	if root == "" {
		root = os.Getenv("LOCAL_BASE")
	}
	if root == "" {
		root = "."
	}
	savedRoot, err := preferences.value("LOCAL_BASE", "")
	if err != nil {
		log.Fatal(err)
	}
	if savedRoot != "" {
		root = savedRoot
	}
	root, err = filepath.Abs(root)
	if err != nil {
		log.Fatal(err)
	}
	if resolved, err := filepath.EvalSymlinks(root); err == nil {
		root = resolved
	} else if !os.IsNotExist(err) {
		log.Fatal(err)
	}
	path := catalogPath(dir, root)
	if info, err := os.Stat(root); err != nil {
		// A previously configured removable volume may be disconnected at boot.
		if _, dbErr := os.Stat(path); !os.IsNotExist(err) || (savedRoot == "" && dbErr != nil) {
			log.Fatal("invalid MEDIA_ROOT")
		}
		log.Printf("Media root offline: %s", root)
	} else if !info.IsDir() {
		log.Fatal("invalid MEDIA_ROOT")
	}
	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()
	address := os.Getenv("PANEL_LISTEN_ADDR")
	if address == "" {
		address = "0.0.0.0:8080"
	}
	srv := &http.Server{Addr: address, ReadHeaderTimeout: 5 * time.Second,
		BaseContext: func(net.Listener) context.Context { return ctx }}
	listener, err := net.Listen("tcp4", srv.Addr)
	if err != nil {
		log.Fatal(err)
	}
	catalog, err := openCatalog(path, preferences)
	if err != nil {
		log.Fatal(err)
	}
	defer catalog.close()
	s := server{root: root, live: os.Getenv("ENABLE_MAKEMKV") == "1", catalog: catalog}
	if os.Getenv("PANEL_BACKFILL_TAGS") == "1" {
		go s.backfillTags(ctx)
	}
	s.queue, err = s.restoreQueue()
	if err != nil {
		log.Fatal(err)
	}
	srv.Handler = s.routes()
	log.Printf("Movie catalog: %s", path)
	log.Printf("Panel listening on %s (no login) • media root: %s • live MakeMKV: %t", listener.Addr(), root, s.live)
	go func() {
		if err := srv.Serve(listener); err != nil && !errors.Is(err, http.ErrServerClosed) {
			log.Print(err)
			stop()
		}
	}()
	<-ctx.Done()
	stop()
	deadline, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	defer cancel()
	done := make(chan struct{})
	go func() { s.queue.Shutdown(); close(done) }()
	if err := srv.Shutdown(deadline); err != nil {
		log.Print(err)
		_ = srv.Close()
	}
	select {
	case <-done:
	case <-deadline.Done():
		log.Print("tracker shutdown timed out")
	}
}

// Use server-relative paths only. Reject symlinks, including existing parents
// of outputs that have not been created yet.
func (s server) path(name string) (string, error) {
	if err := s.checkRoot(); err != nil {
		return "", err
	}
	if !filepath.IsLocal(name) || name == "." || name != filepath.Clean(name) || strings.ContainsAny(name, "\r\n\x00") {
		return "", fmt.Errorf("use a clean path relative to the media root")
	}
	path := s.root
	for _, part := range strings.Split(name, "/") {
		path = filepath.Join(path, part)
		info, err := os.Lstat(path)
		if errors.Is(err, os.ErrNotExist) {
			continue
		}
		if err != nil {
			return "", err
		}
		if info.Mode()&os.ModeSymlink != 0 {
			return "", fmt.Errorf("symlink not allowed: %s", part)
		}
	}
	return path, nil
}

func videoFile(name string) bool {
	switch strings.ToLower(filepath.Ext(name)) {
	case ".mkv", ".mp4", ".mov", ".m2ts", ".vob", ".ts", ".avi", ".mpeg", ".mpg":
		return true
	}
	return false
}

func (s server) files(w http.ResponseWriter, r *http.Request) {
	dir := s.root
	if name := r.URL.Query().Get("dir"); name != "" {
		var err error
		dir, err = s.path(name)
		if err != nil {
			http.Error(w, err.Error(), 400)
			return
		}
	}
	entries, err := os.ReadDir(dir)
	if err != nil {
		http.Error(w, err.Error(), 400)
		return
	}
	var result struct {
		Folders, Files []string
		Revisions      map[string]string       `json:",omitempty"`
		Details        map[string]transferFile `json:",omitempty"`
	}
	all := r.URL.Query().Has("all")
	for _, e := range entries {
		if strings.HasPrefix(e.Name(), ".") || e.Type()&os.ModeSymlink != 0 {
			continue
		}
		if e.IsDir() {
			result.Folders = append(result.Folders, e.Name())
		} else if e.Type().IsRegular() && (all || videoFile(e.Name())) {
			result.Files = append(result.Files, e.Name())
			if all {
				if info, err := e.Info(); err == nil {
					if result.Details == nil {
						result.Details = map[string]transferFile{}
					}
					result.Details[e.Name()] = transferFile{Name: e.Name(), Bytes: info.Size(), Revision: revision(info), Modified: info.ModTime().UnixMilli()}
				}
			}
			if numberedPath.MatchString(filepath.Join(r.URL.Query().Get("dir"), e.Name())) {
				if info, err := e.Info(); err == nil {
					if result.Revisions == nil {
						result.Revisions = map[string]string{}
					}
					result.Revisions[e.Name()] = revision(info)
				}
			}
		}
	}
	respond(w, result)
}

func (s server) input(name string) (string, error) {
	path, err := s.path(name)
	if err != nil {
		return "", err
	}
	if !videoFile(path) {
		return "", fmt.Errorf("expected a video file")
	}
	if info, err := os.Stat(path); err != nil || !info.Mode().IsRegular() {
		return "", fmt.Errorf("input file unavailable: %s", name)
	}
	return path, nil
}
