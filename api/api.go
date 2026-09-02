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
		if tracker.State.Finished {
			http.Error(w, "progress has already completed for this task", http.StatusBadRequest)
			return
		}
		w.Header().Set("Content-Type", "text/event-stream")
		w.Header().Set("Cache-Control", "no-cache")

		flusher, ok := w.(http.Flusher)
		if !ok {
			http.Error(w, "streaming unsupported", http.StatusInternalServerError)
			return
		}

		updates := tracker.Subscribe(r.Context())

		for {
			select {
			case <-r.Context().Done():
				return
			case state := <-updates:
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

		next.ServeHTTP(w, r)
	})
}

func main() {
	tracker := ffmpeg.NewProgressTracker()
	ctx, cancel := context.WithCancel(context.Background())
	mux := http.NewServeMux()
	mux.HandleFunc("GET /progress", progressHandler(tracker))
	mux.HandleFunc("POST /startProgress", func(w http.ResponseWriter, r *http.Request) {
		reader, err := os.Open("/Users/jack/workspace/github.com/joc766/jellyfin-utils-go/ffmpeg/testdata.txt")
		if err != nil {
			http.Error(w, fmt.Sprintf("%v", err), http.StatusInternalServerError)
		}
		go func() {
			ffmpeg.ParseProgress(ctx, reader, tracker.Update)
			cancel()
		}()
		w.WriteHeader(http.StatusOK)
	})

	srv := &http.Server{
		Addr:    ":8080",
		Handler: withCORS(mux),
	}
	log.Fatal(srv.ListenAndServe())
}
