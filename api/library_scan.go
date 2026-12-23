package main

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"path"
	"sort"
	"strconv"
	"strings"
	"time"

	"github.com/joc766/jellyfin-utils-go/client"
)

type libraryVideo struct {
	Kind     string `json:"kind"`
	Side     string `json:"side"`
	Folder   string `json:"folder"`
	IMDb     string `json:"imdb,omitempty"`
	Path     string `json:"path"`
	Revision string `json:"revision"`
	Bytes    int64  `json:"bytes"`
	Height   int    `json:"height,omitempty"`
	Bitrate  int64  `json:"bitrate,omitempty"`
}

// Use the live inventory for membership; file_details can outlive a file.
func (s server) videoInventory(ctx context.Context, kind string, remote transferPlan) ([]transferFile, error) {
	if remote.Host != "" {
		files, err := remote.libraryInventory(ctx, kind)
		for i, f := range files {
			tree, rest, _ := strings.Cut(f.Name, "/")
			files[i].Name = tree + "/" + kind + "/" + rest
		}
		return files, err
	}
	var files []transferFile
	for _, tree := range []string{"raw", "compressed"} {
		root := tree + "/" + kind
		dir, err := s.path(root)
		if err != nil {
			return nil, err
		}
		inv, err := s.collectTransferFiles(transferPlan{}, dir)
		if err != nil {
			return nil, err
		}
		for _, f := range inv.Files {
			f.Name = root + "/" + f.Name
			files = append(files, f)
		}
	}
	return files, nil
}

func (s server) scanProbe(ctx context.Context, remote transferPlan, f transferFile) (json.RawMessage, error) {
	ctx, cancel := context.WithTimeout(ctx, 18*time.Second)
	defer cancel()
	if remote.Host != "" {
		base := remote.Destination
		remote.Destination = path.Join(base, f.Name)
		return remote.remoteProbe(ctx, base, f.Revision)
	}
	filename, err := s.input(f.Name)
	if err != nil {
		return nil, err
	}
	check := func() error {
		version, _, err := s.fileVersion(f.Name)
		if err != nil {
			return err
		}
		if version != f.Revision {
			return fmt.Errorf("local file changed during scan")
		}
		return nil
	}
	if err := check(); err != nil {
		return nil, err
	}
	probe, err := detailedProbe(ctx, filename)
	if err != nil {
		return nil, err
	}
	return probe, check()
}

func (v *libraryVideo) readProbe(data json.RawMessage) error {
	var info struct {
		Streams []struct {
			Type   string `json:"codec_type"`
			Height int
		}
		Format struct {
			Bitrate string `json:"bit_rate"`
		}
	}
	if err := json.Unmarshal(data, &info); err != nil {
		return err
	}
	for _, stream := range info.Streams {
		if stream.Type == "video" && stream.Height > 0 {
			v.Height = stream.Height
			break
		}
	}
	if n, err := strconv.ParseInt(info.Format.Bitrate, 10, 64); err == nil && n > 0 {
		v.Bitrate = n
	}
	return nil
}

func (s server) libraryVideos(w http.ResponseWriter, r *http.Request) {
	q := r.URL.Query()
	kind, side := q.Get("kind"), q.Get("side")
	scan := r.Method == http.MethodPost
	if (kind != "movie" && kind != "tv" && kind != "all") || (side != "local" && side != "remote") {
		http.Error(w, "Choose movie, tv or all and local or remote", 400)
		return
	}
	var minHeight, minBitrate int64
	for key, values := range q {
		if key == "kind" || key == "side" {
			continue
		}
		n, err := strconv.ParseInt(values[0], 10, 64)
		if scan || (key != "minHeight" && key != "minBitrate") || len(values) != 1 || err != nil || n <= 0 {
			http.Error(w, "Only video queries accept minHeight and minBitrate (positive integers)", 400)
			return
		}
		if key == "minHeight" {
			minHeight = n
		} else {
			minBitrate = n
		}
	}
	if s.catalog == nil {
		http.Error(w, "No library catalog", 503)
		return
	}
	if scan {
		if !s.catalog.scanMu.TryLock() {
			http.Error(w, "Library scan already running", 409)
			return
		}
		defer s.catalog.scanMu.Unlock()
	}
	var remote transferPlan
	if side == "remote" {
		var err error
		remote, err = s.remoteLocation("")
		if err != nil {
			http.Error(w, err.Error(), 400)
			return
		}
	}
	result := client.ScanResult{Failures: map[string]string{}}
	videos := []libraryVideo{}
	for _, k := range []string{"movie", "tv"} {
		if kind != "all" && kind != k {
			continue
		}
		files, err := s.videoInventory(r.Context(), k, remote)
		if err != nil {
			http.Error(w, err.Error(), 502)
			return
		}
		for _, f := range files {
			if r.Context().Err() != nil {
				return
			}
			if !validLibraryPath(f.Name, 4) || !videoFile(f.Name) {
				continue
			}
			result.Found++
			key := "local:" + f.Name
			if side == "remote" {
				key = remoteKey(remote, path.Join(remote.Destination, f.Name))
			}
			details, err := s.catalog.fileDetails(key, f.Revision)
			if err != nil {
				http.Error(w, err.Error(), 500)
				return
			}
			if scan {
				if len(details.Probe) > 0 {
					result.Cached++
					continue
				}
				probe, err := s.scanProbe(r.Context(), remote, f)
				if err != nil {
					result.Failures[f.Name] = err.Error()
					continue
				}
				if err := s.catalog.saveFileDetails(key, f.Revision, probe, nil); err != nil {
					http.Error(w, err.Error(), 500)
					return
				}
				result.Probed++
				continue
			}
			v := libraryVideo{Kind: k, Side: side, Folder: strings.SplitN(f.Name, "/", 4)[2], Path: f.Name, Revision: f.Revision, Bytes: f.Bytes}
			if m := titleIMDb.FindStringSubmatch(v.Folder); m != nil {
				v.IMDb = strings.ToLower(m[1])
			}
			if len(details.Probe) > 0 {
				if err := v.readProbe(details.Probe); err != nil {
					http.Error(w, err.Error(), 500)
					return
				}
			}
			if int64(v.Height) >= minHeight && v.Bitrate >= minBitrate {
				videos = append(videos, v)
			}
		}
	}
	if scan {
		respond(w, result)
		return
	}
	sort.Slice(videos, func(i, j int) bool { return videos[i].Path < videos[j].Path })
	respond(w, videos)
}
