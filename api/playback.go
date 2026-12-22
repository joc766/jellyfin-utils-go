package main

import (
	"bytes"
	"context"
	"fmt"
	"io"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"time"

	"github.com/joc766/jellyfin-utils-go/ffmpeg"
)

func (s server) frame(w http.ResponseWriter, r *http.Request) {
	s.previewMedia(w, r, "frame", nil)
}

type clipKey struct {
	path, revision string
	percent        int
	audioTrack     int // -1 for a video clip
}

type cachedClip struct {
	key     clipKey
	content []byte
	expires time.Time
}

type clipCache struct {
	encode chan struct{}
	recent []cachedClip
}

func (s server) playback() http.HandlerFunc {
	cache := &clipCache{encode: make(chan struct{}, 1)}
	return func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path == "/audio/preview" {
			s.previewMedia(w, r, "audio", cache)
			return
		}
		mode := r.URL.Query().Get("mode")
		if mode != "clip" && mode != "full" {
			http.Error(w, "choose clip or full", 400)
			return
		}
		s.previewMedia(w, r, mode, cache)
	}
}

// Review reads published raw titles. Full playback uses fragmented MP4
// so the browser can start without buffering a whole film.
func (s server) previewMedia(w http.ResponseWriter, r *http.Request, mode string, cache *clipCache) {
	q := r.URL.Query()
	name := q.Get("input")
	if mode != "audio" && !reviewSource(name) {
		http.Error(w, "expected a reviewable raw MKV", 400)
		return
	}
	path, err := s.input(name)
	if err != nil {
		http.Error(w, err.Error(), 400)
		return
	}
	ctx, cancel := context.WithCancel(r.Context())
	defer cancel()
	if mode != "full" {
		var stop context.CancelFunc
		ctx, stop = context.WithTimeout(ctx, 45*time.Second)
		defer stop()
	}
	w.Header().Set("Cache-Control", "no-store")
	percent := 0
	if mode != "full" {
		percent, err = strconv.Atoi(q.Get("percent"))
		if err != nil || percent < 0 || percent > 90 {
			http.Error(w, "invalid preview position", 400)
			return
		}
	}
	if mode == "clip" || mode == "audio" {
		info, err := os.Stat(path)
		if err != nil {
			http.Error(w, "title unavailable", 422)
			return
		}
		key := clipKey{path: path, revision: revision(info), percent: percent, audioTrack: -1}
		if mode == "audio" {
			key.audioTrack, err = strconv.Atoi(q.Get("track"))
			if err != nil || key.audioTrack < 0 {
				http.Error(w, "invalid audio track", 400)
				return
			}
			if expected := q.Get("revision"); expected != "" && expected != key.revision {
				http.Error(w, "source changed; inspect its audio tracks again", 409)
				return
			}
		}
		data, err := cache.clip(ctx, key)
		if err != nil {
			http.Error(w, "could not prepare preview", 422)
			return
		}
		contentType := "video/mp4"
		if mode == "audio" {
			contentType = "audio/mp4"
		}
		w.Header().Set("Content-Type", contentType)
		http.ServeContent(w, r, "preview.mp4", time.Time{}, bytes.NewReader(data))
		return
	}
	args, err := previewArgs(ctx, path, percent)
	if err != nil {
		http.Error(w, err.Error(), 422)
		return
	}
	if mode == "frame" {
		args = append(args, "-frames:v", "1", "-vf", "scale=640:-2", "-c:v", "mjpeg", "-f", "image2pipe", "pipe:1")
		w.Header().Set("Content-Type", "image/jpeg")
	} else {
		args = appendPreviewVideo(args, "960")
		args = append(args, "-movflags", "+frag_keyframe+empty_moov+default_base_moof", "-frag_duration", "1000000", "-f", "mp4", "pipe:1")
		w.Header().Set("Content-Type", "video/mp4")
	}
	cmd := exec.CommandContext(ctx, "ffmpeg", args...)
	stdout, err := cmd.StdoutPipe()
	if err != nil || cmd.Start() != nil {
		http.Error(w, "could not start FFmpeg", 500)
		return
	}
	n, err := io.Copy(w, stdout)
	if err != nil {
		cancel()
	}
	waitErr := cmd.Wait()
	if n == 0 {
		http.Error(w, "preview unavailable", 422)
		return
	}
	if err != nil || waitErr != nil {
		panic(http.ErrAbortHandler)
	}
}

func previewInput(ctx context.Context, path string, percent int) ([]string, error) {
	args := []string{"-v", "error", "-nostdin", "-threads", "2", "-protocol_whitelist", "file"}
	if percent > 0 {
		m, err := ffmpeg.Probe(ctx, path)
		if err != nil || m.Duration <= 0 {
			return nil, fmt.Errorf("could not determine title length")
		}
		args = append(args, "-ss", fmt.Sprintf("%.3f", m.Duration*float64(percent)/100))
	}
	return append(args, "-i", path, "-sn", "-dn", "-map_metadata", "-1", "-map_chapters", "-1"), nil
}

func previewArgs(ctx context.Context, path string, percent int) ([]string, error) {
	args, err := previewInput(ctx, path, percent)
	return append(args, "-map", "0:v:0"), err
}

func appendPreviewVideo(args []string, width string) []string {
	return append(args, "-map", "0:a:0?", "-vf", "yadif=deint=interlaced,scale=w='trunc(min(iw,"+width+")/2)*2':h=-2",
		"-c:v", "libx264", "-threads:v", "2", "-preset", "ultrafast", "-crf", "24", "-pix_fmt", "yuv420p", "-g", "30",
		"-c:a", "aac", "-ac", "2", "-b:a", "128k")
}

func (c *clipCache) clip(ctx context.Context, key clipKey) ([]byte, error) {
	// Limit preview CPU use and share the completed bytes across Safari's
	// initial range probe and subsequent reads.
	select {
	case c.encode <- struct{}{}:
		defer func() { <-c.encode }()
	case <-ctx.Done():
		return nil, ctx.Err()
	}
	for _, clip := range c.recent {
		if clip.key == key && time.Now().Before(clip.expires) {
			return clip.content, nil
		}
	}
	args, err := previewInput(ctx, key.path, key.percent)
	if err != nil {
		return nil, err
	}
	dir, err := os.MkdirTemp("", "media-review-*")
	if err != nil {
		return nil, err
	}
	out := filepath.Join(dir, "preview.mp4")
	defer os.Remove(dir)
	defer os.Remove(out)
	args = append(args, "-t", "12")
	if key.audioTrack >= 0 {
		args = append(args, "-map", fmt.Sprintf("0:a:%d", key.audioTrack), "-vn", "-c:a", "aac", "-ac", "2", "-b:a", "128k")
	} else {
		args = appendPreviewVideo(append(args, "-map", "0:v:0"), "640")
		args = append(args, "-maxrate", "1800k", "-bufsize", "1800k")
	}
	args = append(args, "-movflags", "+faststart", out)
	if err := exec.CommandContext(ctx, "ffmpeg", args...).Run(); err != nil {
		return nil, err
	}
	info, err := os.Stat(key.path)
	if err != nil || revision(info) != key.revision {
		return nil, fmt.Errorf("title changed during preview")
	}
	data, err := os.ReadFile(out)
	if err != nil {
		return nil, err
	}
	const maxClips = 4
	if len(c.recent) == maxClips {
		c.recent = c.recent[1:]
	}
	c.recent = append(c.recent, cachedClip{key, data, time.Now().Add(2 * time.Minute)})
	return data, nil
}
