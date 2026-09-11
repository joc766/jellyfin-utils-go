package main

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"log"
	"net/http"
	"os"
	"os/signal"
	"strconv"
	"syscall"

	"github.com/joc766/jellyfin-utils-go/ffmpeg"
)

func writeSSE(w http.ResponseWriter, event string, value any) error {
	data, err := json.Marshal(value)
	if err != nil {
		return err
	}

	if event != "" {
		if _, err := fmt.Fprintf(w, "event: %s\n", event); err != nil {
			return err
		}
	}

	_, err = fmt.Fprintf(w, "data: %s\n\n", data)
	return err
}

func progressHandler(tracker *ffmpeg.ProgressTracker) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {

		flusher, ok := w.(http.Flusher)
		if !ok {
			http.Error(w, "streaming unsupported", http.StatusInternalServerError)
			return
		}

		// get the process ID specified
		queryParams := r.URL.Query()
		taskID, err := strconv.Atoi(queryParams.Get("taskID"))

		if err != nil {
			http.Error(w, "missing taskID parameter", http.StatusBadRequest)
			return
		}

		updates := tracker.Subscribe(r.Context(), taskID)
		if updates == nil {
			http.Error(w, fmt.Sprintf("Task not found: %v", taskID), http.StatusBadRequest)
			return
		}

		w.Header().Set("Content-Type", "text/event-stream")
		w.Header().Set("Cache-Control", "no-cache")

		for {
			select {
			case <-r.Context().Done():
				return
			case state, ok := <-updates:
				if !ok {
					return
				}
				err := writeSSE(w, "progress", state)
				if err != nil {
					http.Error(w, fmt.Sprintf("%v", err), http.StatusInternalServerError)
					return
				}
				flusher.Flush()
			}
		}
	}
}

func getTasksHandler(t *ffmpeg.ProgressTracker) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		taskIDs := t.GetTasks()
		w.Header().Set("Content-Type", "application/json")
		w.Header().Set("Accept", "application/json")

		data, err := json.Marshal(taskIDs)
		if err != nil {
			http.Error(w, fmt.Sprintf("%v", err), http.StatusInternalServerError)
			return
		}
		w.WriteHeader(http.StatusOK)
		_, _ = w.Write(data)
	}
}

func withCORS(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Access-Control-Allow-Origin", "*")
		w.Header().Set("Access-Control-Allow-Methods", "GET, POST, OPTIONS")
		w.Header().Set("Access-Control-Allow-Headers", "Content-Type")

		if r.Method == http.MethodOptions {
			w.WriteHeader(http.StatusNoContent)
			return
		}

		log.Printf("%v %v", r.Method, r.URL.Path)

		next.ServeHTTP(w, r)
	})
}

// TODO: add database state to send an initial value upon connect instead of waiting for next event.
// TODO: log stderr
func main() {
	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()
	tracker := ffmpeg.NewProgressTracker()
	mux := http.NewServeMux()
	mux.HandleFunc("GET /progress", progressHandler(tracker))
	mux.HandleFunc("GET /tasks", getTasksHandler(tracker))
	mux.HandleFunc("POST /queue", func(w http.ResponseWriter, r *http.Request) {

		path := "/Users/jackoconnor/Downloads/jellyfin/raw/movie/test/test-small-mkv.mkv"

		spec, err := ffmpeg.SampleCmd(path)
		if err != nil {
			http.Error(w, fmt.Sprintf("%v", err), http.StatusInternalServerError)
			return
		}
		taskID, err := tracker.Add(spec)
		if err != nil {
			http.Error(w, fmt.Sprintf("%v", err), http.StatusInternalServerError)
			return
		}

		taskData := map[string]ffmpeg.TaskID{
			"taskID": taskID,
		}
		data, err := json.Marshal(taskData)
		if err != nil {
			http.Error(w, "Unable to prepare response data", http.StatusInternalServerError)
			return
		}
		w.WriteHeader(http.StatusOK)
		_, _ = w.Write(data)
	})

	if err := tracker.Run(); err != nil {
		log.Fatal("Tracker has already been started")
	}

	srv := &http.Server{
		Addr:    ":8080",
		Handler: withCORS(mux),
	}

	go func() {
		log.Println("Server is running on :8080...")
		if err := srv.ListenAndServe(); err != nil && !errors.Is(err, http.ErrServerClosed) {
			log.Fatalf("Server forced to shutdown: %v", err)
		}
	}()

	<-ctx.Done()
	log.Println("Shutdown signal received, starting graceful termination...")

	tracker.Shutdown()
	log.Println("Application exited completely and cleanly.")
}
