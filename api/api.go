package main

import (
	"context"
	"encoding/json"
	"fmt"
	"log"
	"net/http"
	"strconv"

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

		// get the process ID specified
		queryParams := r.URL.Query()
		pid, err := strconv.Atoi(queryParams.Get("taskID"))
		if err != nil {
			http.Error(w, "missing taskID parameter", http.StatusBadRequest)
			return
		}

		updates := tracker.Subscribe(r.Context(), pid)
		if updates == nil {
			http.Error(w, fmt.Sprintf("Process not found: %v", pid), http.StatusBadRequest)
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

func getTasksHandler(t *ffmpeg.ProgressTracker) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		pids := t.GetActivePids()
		w.Header().Set("Content-Type", "application/json")
		w.Header().Set("Accept", "application/json")

		data, err := json.Marshal(pids)
		if err != nil {
			http.Error(w, fmt.Sprintf("%v", err), http.StatusInternalServerError)
			return
		}
		w.WriteHeader(http.StatusOK)
		w.Write(data)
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
	tracker := ffmpeg.NewProgressTracker()
	mux := http.NewServeMux()
	mux.HandleFunc("GET /progress", progressHandler(tracker))
	mux.HandleFunc("GET /tasks", getTasksHandler(tracker))
	mux.HandleFunc("POST /startProgress", func(w http.ResponseWriter, r *http.Request) {

		path := "/Users/jackoconnor/Downloads/jellyfin/raw/movie/test/test-small-mkv.mkv"
		duration, err := ffmpeg.GetDuration(path)
		if err != nil {
			http.Error(w, "Failed to get duration", http.StatusInternalServerError)
			return
		}

		ctx, cancel := context.WithCancel(context.Background())
		cmd := ffmpeg.SampleCmd(ctx, path)
		stdout, err := cmd.StdoutPipe()
		if err != nil {
			http.Error(w, fmt.Sprintf("%v", err), http.StatusInternalServerError)
			cancel()
			return
		}

		if err := cmd.Start(); err != nil {
			http.Error(w, fmt.Sprintf("%v", err), http.StatusInternalServerError)
			cancel()
			return
		}

		pid := cmd.Process.Pid
		err = tracker.Add(pid)
		if err != nil {
			http.Error(w, fmt.Sprintf("%v", err), http.StatusBadRequest)
			cancel()
			cmd.Wait()
			return
		}

		go func() {
			defer cancel()
			updateStateCh := ffmpeg.ScanProgress(ctx, stdout, duration)
			var state ffmpeg.ProgressState
			for state = range updateStateCh {
				if state.Finished {
					break
				}
				tracker.Update(pid, state)
			}
			if err = cmd.Wait(); err != nil {
				state.Failed = true
				state.ErrMsg = fmt.Sprintf("%v", err)
			} else {
				state.Percent = 100.0
			}
			// log.Println("FFmpeg has exited")
			// send the final finished details then remove from tracker (will persist in database/logs)
			tracker.Update(pid, state)
			tracker.Remove(pid)
		}()
		taskData := map[string]int{
			"taskID": pid,
		}
		data, err := json.Marshal(taskData)
		if err != nil {
			http.Error(w, "Unable to prepare response data", http.StatusInternalServerError)
			return
		}
		w.WriteHeader(http.StatusOK)
		w.Write(data)
	})

	srv := &http.Server{
		Addr:    ":8080",
		Handler: withCORS(mux),
	}
	log.Fatal(srv.ListenAndServe())
}
