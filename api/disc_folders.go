package main

import (
	"fmt"
	"net/http"
	"os"
	"path/filepath"
	"strconv"
	"strings"

	"github.com/joc766/jellyfin-utils-go/jobs"
)

func discNumber(name string) int {
	prefix, digits, ok := strings.Cut(name, " ")
	n, err := strconv.Atoi(digits)
	if !ok || !strings.EqualFold(prefix, "Disc") || err != nil || n < 1 || n > 999 {
		return 0
	}
	return n
}

func (s server) discFolders(w http.ResponseWriter, r *http.Request) {
	folder := r.URL.Query().Get("folder")
	if folder == "" || strings.HasPrefix(folder, ".") || strings.Contains(folder, "/") {
		http.Error(w, "choose a TV show folder", 400)
		return
	}
	root := "raw/tv/" + folder
	dir, err := s.path(root)
	if err != nil {
		http.Error(w, err.Error(), 400)
		return
	}
	entries, err := os.ReadDir(dir)
	if err != nil && !os.IsNotExist(err) {
		http.Error(w, err.Error(), 400)
		return
	}
	used := map[int]string{}
	for _, entry := range entries {
		// Reserve case variants too, including on case-sensitive volumes.
		if n := discNumber(entry.Name()); n != 0 {
			if _, ok := used[n]; !ok {
				used[n] = "unavailable"
			}
			if entry.IsDir() && entry.Name() == fmt.Sprintf("Disc %02d", n) {
				used[n] = "existing"
			}
		}
	}
	for _, job := range s.queue.List() {
		if job.Finished || job.Media == nil {
			continue
		}
		parent := filepath.Dir(job.Media.Output)
		if n := discNumber(filepath.Base(parent)); n != 0 && strings.EqualFold(filepath.Dir(parent), root) {
			used[n] = "queued"
		}
	}
	next := 1
	for next <= 999 && used[next] != "" {
		next++
	}
	if next > 999 {
		next = 0
	}
	respond(w, map[string]any{"Next": next, "Used": used})
}

func (s server) validateDisc(rel, out string, reuse bool) (os.FileInfo, error) {
	n := discNumber(filepath.Base(out))
	if !validLibraryPath(rel, 4) || strings.Count(rel, "/") != 3 || n == 0 || filepath.Base(out) != fmt.Sprintf("Disc %02d", n) {
		return nil, fmt.Errorf("choose a TV disc folder from Disc 01 to Disc 999")
	}
	for _, job := range s.queue.List() {
		if !job.Finished && job.Media != nil && strings.EqualFold(filepath.Dir(job.Media.Output), rel) {
			return nil, fmt.Errorf("disc folder already queued; choose another number")
		}
	}
	info, err := os.Lstat(out)
	if os.IsNotExist(err) {
		if reuse {
			return nil, fmt.Errorf("existing disc folder is missing; choose New disc folder")
		}
		return nil, nil
	}
	if err != nil {
		return nil, err
	}
	if !info.IsDir() || !reuse {
		return nil, fmt.Errorf("%s already exists; choose another number or Use existing folder for a retry", rel)
	}
	return info, nil
}

func (c *catalog) latestScan() (*jobs.State, error) {
	scans, err := c.history(`WHERE (json_extract(state,'$.Media.Kind')='scan' OR
		(json_extract(state,'$.Media') IS NULL AND json_extract(state,'$.Label') GLOB 'MakeMKV · info · disc:*'))
		AND json_extract(state,'$.Status')='completed' ORDER BY id DESC LIMIT 1`)
	if err != nil || len(scans) == 0 {
		return nil, err
	}
	return &scans[0], nil
}

// Restore only the organization workspace, never an instruction to use a
// previously scanned drive. A scan job ID distinguishes identical disc labels.
func (s server) latestDisc(w http.ResponseWriter, r *http.Request) {
	scan, err := s.catalog.latestScan()
	if err != nil {
		http.Error(w, err.Error(), 500)
		return
	}
	var result struct {
		Dir, Label string
		ScanID     int
		Jobs       []jobs.State
	}
	if scan != nil && scan.MakeMKV != nil {
		result.ScanID, result.Label = scan.ID, scan.MakeMKV.Disc
		var rips []jobs.State
		if scan.Media == nil {
			// Pre-upgrade history has no scan IDs. Show only completed,
			// numbered outputs recorded since the last successful live scan.
			result.ScanID = 0
			rips, err = s.catalog.history(`WHERE id>? AND json_extract(state,'$.Label') GLOB 'MakeMKV · rip · disc:*'
				AND json_extract(state,'$.Status')='completed' AND json_extract(state,'$.Media.Output') IS NOT NULL
				ORDER BY id DESC`, scan.ID)
		} else {
			rips, err = s.catalog.history(`WHERE id>? AND json_extract(state,'$.Media.ScanID')=? ORDER BY id DESC`, result.ScanID, result.ScanID)
		}
		if err != nil {
			http.Error(w, err.Error(), 500)
			return
		}
		if len(rips) > 0 && numberedPath.MatchString(rips[0].Media.Output) {
			result.Dir = filepath.Dir(rips[0].Media.Output)
			seen := map[string]bool{}
			for _, job := range rips {
				path := job.Media.Output
				if filepath.Dir(path) == result.Dir && !seen[path] {
					seen[path] = true
					job.MakeMKV = nil
					result.Jobs = append(result.Jobs, job)
				}
			}
		}
	}
	respond(w, result)
}
