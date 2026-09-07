package main

import (
	"context"
	"encoding/json"
	"fmt"
	"log"
	"net/http"
	"os"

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
		w.Header().Set("Content-Type", "text/event-stream")
		w.Header().Set("Cache-Control", "no-cache")

		flusher, ok := w.(http.Flusher)
		if !ok {
			http.Error(w, "streaming unsupported", http.StatusInternalServerError)
			return
		}

		updates := tracker.Subscribe(r.Context(), 1)
		if updates == nil {
			http.Error(w, fmt.Sprintf("Process not found: %v", 1), http.StatusBadRequest)
			return
		}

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
func main() {
	tracker := ffmpeg.NewProgressTracker()
	mux := http.NewServeMux()
	mux.HandleFunc("GET /progress", progressHandler(tracker))
	mux.HandleFunc("POST /startProgress", func(w http.ResponseWriter, r *http.Request) {
		reader, err := os.Open("/Users/jackoconnor/Projects/github.com/joc766/jellyfin-utils-go/ffmpeg/testdata.txt")
		if err != nil {
			http.Error(w, fmt.Sprintf("%v", err), http.StatusInternalServerError)
			return
		}

		err = tracker.Add(1)
		if err != nil {
			http.Error(w, fmt.Sprintf("%v", err), http.StatusBadRequest)
			return
		}

		ctx, cancel := context.WithCancel(context.Background())
		go func() {
			defer reader.Close()
			defer cancel()
			updateStateCh := ffmpeg.ScanProgress(ctx, reader, 1280.67)
			for state := range updateStateCh {
				tracker.Update(1, state)
			}
			tracker.Remove(1)
		}()
		w.WriteHeader(http.StatusOK)
	})

	srv := &http.Server{
		Addr:    ":8080",
		Handler: withCORS(mux),
	}
	log.Fatal(srv.ListenAndServe())
}
