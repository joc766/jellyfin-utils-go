package main

import (
	"encoding/json"
	"fmt"
	"net/http"
	"os"
	"path/filepath"
	"regexp"
	"strings"

	"github.com/joc766/jellyfin-utils-go/omdb"
)

func (s server) searchOMDB(w http.ResponseWriter, r *http.Request) {
	var in struct{ Query, Type, Key string }
	if err := json.NewDecoder(http.MaxBytesReader(w, r.Body, 4096)).Decode(&in); err != nil || (in.Type != "movie" && in.Type != "series") {
		http.Error(w, "expected movie or series search", 400)
		return
	}
	key := strings.TrimSpace(in.Key)
	if key == "" {
		key = s.preferences().omdbKey()
	}
	results, err := omdb.Search(r.Context(), in.Query, in.Type, key)
	if err != nil {
		http.Error(w, err.Error(), 400)
		return
	}
	type match struct {
		omdb.OmdbData
		Folder string
	}
	out := make([]match, 0, len(results))
	for _, m := range results {
		out = append(out, match{m, m.FormatFullTitle()})
	}
	respond(w, out)
}

// Reserve the name on removable filesystems that may not support hard links.
func moveNew(from, to string) error {
	f, err := os.OpenFile(to, os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0600)
	if err != nil {
		return err
	}
	if err = f.Close(); err == nil {
		err = os.Rename(from, to)
	}
	if err != nil {
		_ = os.Remove(to)
	}
	return err
}

type partialRip struct {
	path string
	info os.FileInfo
}

var stageSuffix = regexp.MustCompile(`^-[A-Z2-7]{26,}$`)

// Recognize both the original .Title 01 directory and per-attempt folders.
// Never use a client-supplied path as a deletion target.
func incompleteRips(out, name string) ([]partialRip, error) {
	dirs, err := os.ReadDir(out)
	if os.IsNotExist(err) {
		return nil, nil
	}
	if err != nil {
		return nil, err
	}
	var found []partialRip
	for _, dir := range dirs {
		suffix, ok := strings.CutPrefix(dir.Name(), "."+name)
		if !ok || !dir.IsDir() || (suffix != "" && !stageSuffix.MatchString(suffix)) {
			continue
		}
		stage := filepath.Join(out, dir.Name())
		files, err := os.ReadDir(stage)
		if os.IsNotExist(err) {
			continue
		}
		if err != nil {
			return nil, err
		}
		for _, file := range files {
			if !file.Type().IsRegular() || !strings.EqualFold(filepath.Ext(file.Name()), ".mkv") {
				continue
			}
			info, err := file.Info()
			if os.IsNotExist(err) {
				continue
			}
			if err != nil {
				return nil, err
			}
			found = append(found, partialRip{filepath.Join(stage, file.Name()), info})
		}
	}
	return found, nil
}

func (file partialRip) remove() error {
	stage := filepath.Dir(file.path)
	dir, err := os.Lstat(stage)
	if err != nil {
		return err
	}
	if !dir.IsDir() {
		return fmt.Errorf("staging directory changed")
	}
	if err := checkTitleTarget(file.path, file.info); err != nil {
		return err
	}
	if err := os.Remove(file.path); err != nil {
		return err
	}
	_ = os.Remove(stage) // Only succeeds for an empty directory.
	return nil
}

// Only hand MakeMKV an empty directory. A crash may have left one behind.
func prepareStage(path string) (os.FileInfo, error) {
	if err := os.Mkdir(path, 0755); err != nil && !os.IsExist(err) {
		return nil, err
	}
	info, err := os.Lstat(path)
	if err != nil {
		return nil, err
	}
	if !info.IsDir() {
		return nil, fmt.Errorf("expected a staging directory: %s", path)
	}
	files, err := os.ReadDir(path)
	if err != nil {
		return nil, err
	}
	if len(files) != 0 {
		return nil, fmt.Errorf("unexpected files in %s; inspect before retrying", path)
	}
	return info, nil
}

// Called after the child has stopped. Never recursively delete a folder.
func discardCancelledRip(path string, stage os.FileInfo) error {
	current, err := os.Lstat(path)
	if os.IsNotExist(err) {
		return nil
	}
	if err != nil {
		return err
	}
	if !os.SameFile(current, stage) {
		return fmt.Errorf("staging directory changed")
	}
	files, err := os.ReadDir(path)
	if err != nil {
		return err
	}
	for _, file := range files {
		if file.Type().IsRegular() && strings.EqualFold(filepath.Ext(file.Name()), ".mkv") {
			if err := os.Remove(filepath.Join(path, file.Name())); err != nil {
				return err
			}
		}
	}
	return os.Remove(path)
}

// A separate staging folder per title makes title identity independent
// of MakeMKV's filename preferences. Preserve unexpected output for recovery.
func publishTitle(stage, target string, original os.FileInfo) error {
	files, err := os.ReadDir(stage)
	if err != nil {
		return err
	}
	if len(files) != 1 || !files[0].Type().IsRegular() || !strings.EqualFold(filepath.Ext(files[0].Name()), ".mkv") {
		return fmt.Errorf("expected one MKV; inspect %s before retrying", stage)
	}
	info, err := files[0].Info()
	if err != nil || info.Size() == 0 {
		return fmt.Errorf("empty or unreadable MKV; inspect %s", stage)
	}
	if err := checkTitleTarget(target, original); err != nil {
		return err
	}
	move := moveNew
	if original != nil {
		move = os.Rename
	}
	if err := move(filepath.Join(stage, files[0].Name()), target); err != nil {
		return err
	}
	return os.Remove(stage)
}

var numberedPath = regexp.MustCompile(`^(raw/(movie|tv)/([^/]+) \([^/]+\) \[imdbid-tt[0-9]+\])(?:/Disc [0-9]+)?/(Title [0-9]+)\.mkv$`)

var seasonFolder = regexp.MustCompile(`^Season [0-9]+$`)

func reviewRoot(root string) bool {
	return strings.HasPrefix(root, "raw/") && validLibraryPath(root, 3) &&
		strings.Count(root, "/") == 2 && movieFolder.MatchString(filepath.Base(root))
}

func reviewSource(input string) bool {
	if !strings.HasSuffix(input, ".mkv") || !validLibraryPath(input, 4) {
		return false
	}
	parts := strings.Split(input, "/")
	return parts[0] == "raw" && movieFolder.MatchString(parts[2]) &&
		(len(parts) == 4 || len(parts) == 5 && (parts[3] == "extras" ||
			parts[1] == "tv" && seasonFolder.MatchString(parts[3]) || numberedPath.MatchString(input)))
}

type classification struct {
	Input, Role, Name string
	Revision          string
	Season, Episode   int
}

func (c classification) destination() (string, error) {
	if !reviewSource(c.Input) {
		return "", fmt.Errorf("choose a raw MKV from a matched movie or TV folder")
	}
	parts := strings.Split(c.Input, "/")
	root, library := strings.Join(parts[:3], "/"), parts[1]
	title := movieFolder.FindStringSubmatch(parts[2])[1]
	switch c.Role {
	case "feature":
		if library == "movie" {
			return filepath.Join(root, filepath.Base(root)+".mkv"), nil
		}
	case "trailer":
		if library == "movie" {
			return filepath.Join(root, "trailer.mkv"), nil
		}
	case "extra":
		name := strings.TrimSpace(c.Name)
		if name == "" {
			name = strings.TrimSuffix(filepath.Base(c.Input), ".mkv")
		}
		if strings.ContainsAny(name, "/\\:*?\"<>|\x00\r\n") || strings.HasPrefix(name, ".") {
			return "", fmt.Errorf("invalid extra name")
		}
		return filepath.Join(root, "extras", name+".mkv"), nil
	case "episode":
		if library == "tv" && c.Season >= 0 && c.Season <= 999 && c.Episode > 0 && c.Episode <= 9999 {
			return filepath.Join(root, fmt.Sprintf("Season %02d", c.Season), fmt.Sprintf("%s S%02dE%02d.mkv", title, c.Season, c.Episode)), nil
		}
	}
	return "", fmt.Errorf("invalid role or episode number for this library")
}

func (s server) organize(w http.ResponseWriter, r *http.Request) {
	var c classification
	if err := json.NewDecoder(http.MaxBytesReader(w, r.Body, 4096)).Decode(&c); err != nil {
		http.Error(w, "invalid classification", 400)
		return
	}
	target, err := c.destination()
	if err != nil {
		http.Error(w, err.Error(), 400)
		return
	}
	from, err := s.input(c.Input)
	if err != nil {
		http.Error(w, err.Error(), 400)
		return
	}
	to, err := s.path(target)
	if err != nil {
		http.Error(w, err.Error(), 400)
		return
	}
	release, err := s.queue.ReservePaths(from, to)
	if err != nil {
		http.Error(w, err.Error(), 409)
		return
	}
	defer release()
	err = func() error {
		current, size, err := s.fileVersion(c.Input)
		if err != nil || size == 0 || (c.Revision != current && (c.Revision != "" || !numberedPath.MatchString(c.Input))) {
			return fmt.Errorf("title changed; reload before organizing")
		}
		if err := os.MkdirAll(filepath.Dir(to), 0755); err != nil {
			return err
		}
		if err := moveNew(from, to); err != nil {
			return err
		}
		s.recordMove(c.Input, target, current)
		return nil
	}()
	if os.IsExist(err) {
		http.Error(w, "already exists: "+target, 409)
		return
	}
	if err != nil {
		http.Error(w, err.Error(), 409)
		return
	}
	respond(w, map[string]string{"output": target})
}

func revision(info os.FileInfo) string {
	return fmt.Sprintf("%d-%d", info.Size(), info.ModTime().UnixNano())
}

func (s server) deleteTitle(w http.ResponseWriter, r *http.Request) {
	var req struct{ Input, Revision string }
	if err := json.NewDecoder(http.MaxBytesReader(w, r.Body, 4096)).Decode(&req); err != nil || !numberedPath.MatchString(req.Input) || req.Revision == "" {
		http.Error(w, "choose a numbered title to delete", 400)
		return
	}
	path, err := s.input(req.Input)
	if err != nil {
		http.Error(w, err.Error(), 400)
		return
	}
	err = s.queue.WithUnusedFile(path, func() error {
		info, err := os.Lstat(path)
		if err != nil || !info.Mode().IsRegular() || revision(info) != req.Revision {
			return fmt.Errorf("title changed; reload before deleting")
		}
		if err := os.Remove(path); err != nil {
			return err
		}
		s.recordMove(req.Input, "", req.Revision)
		return nil
	})
	if err != nil {
		http.Error(w, err.Error(), 409)
		return
	}
	w.WriteHeader(http.StatusNoContent)
}
