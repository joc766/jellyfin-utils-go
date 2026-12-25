package main

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"log"
	"net/http"
	"os"
	"path"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
	"time"
)

const (
	cleanupEmpty       = "empty"
	cleanupOccupied    = "occupied"
	cleanupMissing     = "missing"
	cleanupBusy        = "busy"
	cleanupUnavailable = "unavailable"
)

// folderCleanup reports whether a local title directory contains only empty
// directories and configured ignored clutter files such as .DS_Store.
type folderCleanup struct {
	Status       string   `json:"status"`
	IgnoredFiles []string `json:"ignoredFiles,omitempty"`
}

type libraryTitle struct {
	VMAF                                []vmafResult `json:",omitempty"`
	Folder, RawFolder, CompressedFolder string
	Raw, Compressed                     bool
	RawCleanup, CompressedCleanup       *folderCleanup `json:",omitempty"`
	Artwork                             string         `json:",omitempty"`
	Thumb                               string         `json:",omitempty"`
	HasPoster                           bool           `json:",omitempty"`
	PosterPath                          string         `json:",omitempty"`
	SelectedPoster                      bool           `json:",omitempty"`
	ArtworkOnly                         bool           `json:",omitempty"`
	Empty                               bool           `json:",omitempty"`
}

var titleIMDb = regexp.MustCompile(`(?i)\[(?:imdbid-)?(tt[0-9]{5,12})\]$`)

// Join differently named raw and compressed folders only when their IMDb ID
// resolves to one folder on each side. Never hide same-tree variants.
func mergeLibraryTitles(titles map[string]libraryTitle) {
	groups := map[string][]libraryTitle{}
	for _, title := range titles {
		if match := titleIMDb.FindStringSubmatch(title.Folder); match != nil {
			id := strings.ToLower(match[1])
			groups[id] = append(groups[id], title)
		}
	}
	for _, group := range groups {
		if len(group) != 2 {
			continue
		}
		raw, compressed := group[0], group[1]
		if raw.Compressed {
			raw, compressed = compressed, raw
		}
		if !raw.Raw || raw.Compressed || compressed.Raw || !compressed.Compressed {
			continue
		}
		compressed.Raw = true
		compressed.RawFolder = raw.Folder
		compressed.RawCleanup = raw.RawCleanup
		compressed.ArtworkOnly = compressed.ArtworkOnly && raw.ArtworkOnly
		compressed.Empty = compressed.Empty && raw.Empty
		if compressed.Artwork == "" {
			compressed.Artwork = raw.Artwork
		}
		if compressed.Thumb == "" {
			compressed.Thumb = raw.Thumb
		}
		delete(titles, raw.Folder)
		titles[compressed.Folder] = compressed
	}
}

func addLibraryFolder(titles map[string]libraryTitle, tree, kind, folder, artwork, thumb string, artworkOnly, empty bool, cleanup *folderCleanup) {
	title, exists := titles[folder]
	title.Folder = folder
	title.ArtworkOnly = artworkOnly && (!exists || title.ArtworkOnly)
	title.Empty = empty && (!exists || title.Empty)
	if tree == "raw" {
		title.Raw = true
		title.RawFolder = folder
		title.RawCleanup = cleanup
	} else {
		title.Compressed = true
		title.CompressedFolder = folder
		title.CompressedCleanup = cleanup
	}
	if artwork != "" && (title.Artwork == "" || tree == "compressed") {
		title.Artwork = path.Join(tree, kind, folder, artwork)
	}
	if thumb != "" && (title.Thumb == "" || tree == "compressed") {
		title.Thumb = path.Join(tree, kind, folder, thumb)
	}
	titles[folder] = title
}

func (s server) localLibraryTitles(kind string, withArtwork bool) (map[string]libraryTitle, error) {
	if err := s.checkLocalLibraryRoot(); err != nil {
		return nil, err
	}
	titles := map[string]libraryTitle{}
	ignored := s.ignoredFiles()
	for _, tree := range []string{"raw", "compressed"} {
		dir, err := s.path(path.Join(tree, kind))
		if err != nil {
			return nil, err
		}
		entries, err := os.ReadDir(dir)
		if os.IsNotExist(err) {
			continue
		}
		if err != nil {
			return nil, err
		}
		for _, entry := range entries {
			if !entry.IsDir() || strings.HasPrefix(entry.Name(), ".") {
				continue
			}
			var artwork, thumb string
			var artworkOnly, empty bool
			var cleanup *folderCleanup
			if withArtwork {
				folderPath := filepath.Join(dir, entry.Name())
				files, _ := os.ReadDir(folderPath)
				artwork, thumb, artworkOnly = folderArtwork(files, ignored)
				inspected := inspectFolderCleanup(folderPath, ignored)
				cleanup = &inspected
				empty = inspected.Status == cleanupEmpty
			}
			addLibraryFolder(titles, tree, kind, entry.Name(), artwork, thumb, artworkOnly, empty, cleanup)
		}
	}
	return titles, nil
}

func (s server) checkLocalLibraryRoot() error {
	info, err := os.Stat(s.root)
	if err != nil {
		return err
	}
	if !info.IsDir() {
		return fmt.Errorf("local library root unavailable")
	}
	return nil
}

func folderArtwork(files []os.DirEntry, ignored []string) (cover, thumb string, artworkOnly bool) {
	var hasArtwork, hasOtherFiles bool
	for _, file := range files {
		name := file.Name()
		if file.Type().IsRegular() {
			if isCover(name) {
				hasArtwork = true
				if cover == "" {
					cover = name
				}
				continue
			}
			if isThumb(name) {
				hasArtwork = true
				if thumb == "" || artworkPriority(name) < artworkPriority(thumb) {
					thumb = name
				}
				continue
			}
			if isBackdrop(name) {
				hasArtwork = true
				continue
			}
			if slices.Contains(ignored, name) {
				continue
			}
		}
		hasOtherFiles = true
	}
	return cover, thumb, hasArtwork && !hasOtherFiles
}

// A folder is empty when it holds only ignored clutter files. Symlinks,
// special files and unreadable entries are never treated as disposable.
func inspectFolderCleanup(dir string, ignored []string) folderCleanup {
	cleanup := folderCleanup{Status: cleanupEmpty}
	info, err := os.Lstat(dir)
	if errors.Is(err, fs.ErrNotExist) {
		return folderCleanup{Status: cleanupMissing}
	}
	if err != nil || !info.IsDir() {
		return folderCleanup{Status: cleanupUnavailable}
	}
	_ = filepath.WalkDir(dir, func(filename string, entry fs.DirEntry, err error) error {
		if err != nil {
			cleanup.Status = cleanupUnavailable
			return filepath.SkipAll
		}
		if entry.IsDir() {
			return nil
		}
		if !entry.Type().IsRegular() {
			cleanup.Status = cleanupOccupied
			return filepath.SkipAll
		}
		if slices.Contains(ignored, entry.Name()) {
			if rel, err := filepath.Rel(dir, filename); err == nil {
				cleanup.IgnoredFiles = append(cleanup.IgnoredFiles, filepath.ToSlash(rel))
			}
			return nil
		}
		cleanup.Status = cleanupOccupied
		return filepath.SkipAll
	})
	return cleanup
}

func (s server) localFolderCleanup(kind, tree, folder string, ignored []string) folderCleanup {
	if folder == "" {
		return folderCleanup{Status: cleanupMissing}
	}
	rel := path.Join(tree, kind, folder)
	if !validLibraryPath(rel, 3) {
		return folderCleanup{Status: cleanupUnavailable}
	}
	dir, err := s.path(rel)
	if err != nil {
		return folderCleanup{Status: cleanupUnavailable}
	}
	return inspectFolderCleanup(dir, ignored)
}

func (s server) libraryTitles(w http.ResponseWriter, r *http.Request) {
	kind := r.URL.Query().Get("kind")
	if kind != "movie" && kind != "tv" {
		http.Error(w, "Choose a library type", 400)
		return
	}
	side := r.URL.Query().Get("side")
	var titles map[string]libraryTitle
	switch side {
	case "local":
		var err error
		titles, _, err = s.localTitleFolders(r.Context(), kind, true, false)
		if err != nil {
			status := http.StatusServiceUnavailable
			if errors.Is(err, os.ErrPermission) {
				status = http.StatusForbidden
			}
			http.Error(w, err.Error(), status)
			return
		}
	case "remote":
		ctx, cancel := context.WithTimeout(r.Context(), 15*time.Second)
		defer cancel()
		var err error
		titles, _, err = s.remoteTitleFolders(ctx, kind, true)
		if err != nil {
			var configErr jellyfinLocationError
			if errors.As(err, &configErr) {
				http.Error(w, err.Error(), http.StatusBadRequest)
				return
			}
			http.Error(w, err.Error(), 502)
			return
		}
	default:
		http.Error(w, "Choose Local or Remote", 400)
		return
	}
	posters, err := s.catalog.posterIDs()
	if err != nil {
		http.Error(w, "Could not check the poster cache", 500)
		return
	}
	selected, err := s.catalog.selectedPosters()
	if err != nil {
		http.Error(w, "Could not check the poster cache", 500)
		return
	}
	result := make([]libraryTitle, 0, len(titles))
	var scores map[string][]vmafResult
	if side == "local" {
		scores, err = s.titleScores(kind)
		if err != nil {
			http.Error(w, "Could not load VMAF scores", 500)
			return
		}
	}
	for _, title := range titles {
		title.VMAF = scores[title.CompressedFolder]
		if match := titleIMDb.FindStringSubmatch(title.Folder); match != nil {
			id := strings.ToLower(match[1])
			title.HasPoster = posters[id]
			title.PosterPath, title.SelectedPoster = selected[id]
		}
		result = append(result, title)
	}
	slices.SortFunc(result, func(a, b libraryTitle) int {
		return strings.Compare(strings.ToLower(a.Folder), strings.ToLower(b.Folder))
	})
	respond(w, result)
}

func (p transferPlan) remoteLibraryTitles(ctx context.Context, kind string) (map[string]libraryTitle, error) {
	out, err := p.ssh(ctx, nil, remotePathCheck+`
`+remoteLibraryBaseCheck+`
for tree in raw compressed; do
  dir=$1/$tree/$2
check_path "$dir" "$1"
[ ! -d "${dir%/*}" ] || [ -x "${dir%/*}" ] || { echo 'Jellyfin library tree unavailable' >&2; exit 1; }
[ -d "$dir" ] || continue
[ -r "$dir" ] && [ -x "$dir" ] || { echo 'Jellyfin library folder unavailable' >&2; exit 1; }
  for folder in "$dir"/*; do
    [ -d "$folder" ] && [ ! -L "$folder" ] || continue
    artwork=
    for name in "$folder"/poster.* "$folder"/cover.* "$folder"/folder.* "$folder"/*-poster.*; do
      case "$name" in *.jpg|*.jpeg|*.png|*.webp)
        if [ -f "$name" ] && [ ! -L "$name" ]; then artwork=${name##*/}; break; fi ;;
      esac
    done
    thumb=
    for name in "$folder"/thumb.* "$folder"/thumbnail.* "$folder"/landscape.* "$folder"/*-thumb.*; do
      case "$name" in *.jpg|*.jpeg|*.png|*.webp)
        if [ -f "$name" ] && [ ! -L "$name" ]; then thumb=${name##*/}; break; fi ;;
      esac
    done
    printf '%s\0%s\0%s\0%s\0' "$tree" "${folder##*/}" "$artwork" "$thumb"
  done
done
`, p.Destination, kind)
	if err != nil {
		return nil, err
	}
	titles := map[string]libraryTitle{}
	if out != "" {
		parts := strings.Split(strings.TrimSuffix(out, "\x00"), "\x00")
		if len(parts)%4 != 0 {
			return nil, fmt.Errorf("invalid remote title listing")
		}
		for i := 0; i < len(parts); i += 4 {
			addLibraryFolder(titles, parts[i], kind, parts[i+1], parts[i+2], parts[i+3], false, false, nil)
		}
	}
	return titles, nil
}

func (s server) libraryArtwork(w http.ResponseWriter, r *http.Request) {
	rel := r.URL.Query().Get("path")
	ext := strings.ToLower(path.Ext(rel))
	if !validLibraryPath(rel, 4) || len(strings.Split(rel, "/")) != 4 ||
		(!isCover(path.Base(rel)) && !isThumb(path.Base(rel))) ||
		(ext != ".jpg" && ext != ".jpeg" && ext != ".png" && ext != ".webp") {
		http.NotFound(w, r)
		return
	}
	if r.URL.Query().Get("side") == "local" {
		filename, err := s.path(rel)
		if err != nil {
			http.NotFound(w, r)
			return
		}
		info, err := os.Stat(filename)
		if err != nil || !info.Mode().IsRegular() || info.Size() > 4194304 {
			http.NotFound(w, r)
			return
		}
		data, err := os.ReadFile(filename)
		if err != nil || len(data) > 4194304 {
			http.NotFound(w, r)
			return
		}
		serveLibraryArtwork(w, r, data)
		return
	}
	p, err := s.remoteLocation(rel)
	if err != nil {
		http.NotFound(w, r)
		return
	}
	ctx, cancel := context.WithTimeout(r.Context(), 8*time.Second)
	defer cancel()
	out, err := p.ssh(ctx, nil, remotePathCheck+`
check_path "$1" "$2"
test -f "$1"
head -c 4194305 -- "$1"
printf '\0'
`, p.Destination, strings.TrimSuffix(p.Destination, "/"+rel))
	if err != nil || !strings.HasSuffix(out, "\x00") || len(out) > 4194305 {
		http.NotFound(w, r)
		return
	}
	serveLibraryArtwork(w, r, []byte(strings.TrimSuffix(out, "\x00")))
}

func serveLibraryArtwork(w http.ResponseWriter, r *http.Request, data []byte) {
	switch content := http.DetectContentType(data); content {
	case "image/jpeg", "image/png", "image/webp":
		w.Header().Set("Content-Type", content)
		w.Header().Set("X-Content-Type-Options", "nosniff")
		if w.Header().Get("Cache-Control") == "" {
			w.Header().Set("Cache-Control", "private, max-age=300")
		}
		w.Write(data)
	default:
		http.NotFound(w, r)
	}
}

type removeMediaRequest struct {
	Side, Path, Revision string
	Permanent            bool
}

func (s server) removeMedia(w http.ResponseWriter, r *http.Request) {
	if err := checkSettingsOrigin.Check(r); err != nil {
		http.Error(w, "Use the panel to remove a file", 403)
		return
	}
	var in removeMediaRequest
	if err := json.NewDecoder(http.MaxBytesReader(w, r.Body, 8192)).Decode(&in); err != nil ||
		!validLibraryPath(in.Path, 4) || in.Revision == "" || (in.Side != "local" && in.Side != "remote") {
		http.Error(w, "Choose a file to remove", 400)
		return
	}
	if !in.Permanent {
		http.Error(w, "Refresh the panel and confirm permanent deletion", 400)
		return
	}
	ctx, cancel := context.WithTimeout(r.Context(), 15*time.Second)
	defer cancel()
	var err error
	if in.Side == "remote" {
		err = s.removeRemote(ctx, in)
	} else {
		err = s.removeLocal(in)
	}
	if err != nil {
		http.Error(w, err.Error(), 409)
		return
	}
	w.WriteHeader(http.StatusNoContent)
}

func (s server) removeRemote(ctx context.Context, in removeMediaRequest) error {
	p, err := s.remoteLocation(in.Path)
	if err != nil {
		return err
	}
	release, err := s.queue.ReserveFile("ssh://" + p.Host + ":" + p.Destination)
	if err != nil {
		return err
	}
	defer release()
	base := strings.TrimSuffix(p.Destination, "/"+in.Path)
	_, err = p.ssh(ctx, nil, remotePathCheck+`
check_path "$1" "$2"
if [ -L "$1" ] || ! [ -f "$1" ] || [ "$(find "$1" -maxdepth 0 -printf '%s:%T@:%i')" != "$3" ]; then
  echo 'Remote file changed. Refresh the title before deleting it.' >&2; exit 1
fi
rm -- "$1"
`, p.Destination, base, in.Revision)
	return err
}

func (s server) removeLocal(in removeMediaRequest) error {
	filename, err := s.path(in.Path)
	if err != nil {
		return err
	}
	release, err := s.queue.ReserveFile(filename)
	if err != nil {
		return err
	}
	defer release()
	current, _, err := s.fileVersion(in.Path)
	if err != nil || current != in.Revision {
		return fmt.Errorf("local file changed; refresh the title before deleting it")
	}
	if err := os.Remove(filename); err != nil {
		return err
	}
	s.recordLibraryRemoval(in.Path)
	return nil
}

func (s server) recordLibraryRemoval(rel string) {
	s.recordLibraryRemovals([]string{rel})
}

// All paths in one removal belong to the same library folder.
func (s server) recordLibraryRemovals(paths []string) {
	if len(paths) > 0 && s.catalog != nil {
		s.catalog.titleFolders.invalidate()
	}
	if len(paths) == 0 {
		return
	}
	folder := folderFor(paths[0])
	if folder == "" {
		return
	}
	if err := s.catalog.edit(folder, func(m *movie) {
		removed := make(map[string]bool, len(paths))
		for _, rel := range paths {
			removed[rel] = true
			if numberedPath.MatchString(rel) {
				m.Discarded[rel] = true
			}
		}
		for key, file := range m.Files {
			switch {
			case removed[file.Raw]:
				if version, _, _ := s.fileVersion(file.Output); version == "" {
					delete(m.Files, key)
				}
			case removed[file.Output]:
				if version, _, _ := s.fileVersion(file.Raw); version == "" {
					delete(m.Files, key)
				}
			}
		}
	}); err != nil {
		log.Printf("recording local media removal: %v", err)
	}
}
