package main

import (
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"log"
	"net/http"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strings"

	"github.com/joc766/jellyfin-utils-go/ffmpeg"
	"github.com/joc766/jellyfin-utils-go/jobs"
	"github.com/joc766/jellyfin-utils-go/makemkv"
)

var movieFolder = regexp.MustCompile(`^([^./][^/]*) \(([^/()]+)\) \[imdbid-(tt[0-9]{5,12})\]$`)
var discFolder = regexp.MustCompile(`^Disc [0-9]{2,3}$`)

type discRecord struct {
	Label, Source string
	Titles        map[int]makemkv.Title
}

type movieFile struct {
	Raw, Output, Origin, Source, Role string
	RawBytes, OutputBytes             int64
	RawRevision, OutputRevision       string
	// Versions at encode time let us distinguish replaced files from a
	// known pair. Imported pairs have no known encoding settings.
	EncodedFrom, EncodedTo string
	Options                *ffmpeg.Options `json:",omitempty"`
	VersionTag             string          `json:",omitempty"`
}

type movie struct {
	Folder, Title, Year, IMDb string
	Runtime, Director, Genre  string
	HasPoster, Metadata       bool
	Discs                     map[string]discRecord
	PendingScan               *discRecord `json:",omitempty"`
	PendingDisc               string
	Files                     map[string]*movieFile
	Discarded                 map[string]bool
}

func folderFor(path string) string {
	p := strings.Split(path, "/")
	if len(p) >= 3 && (p[0] == "raw" || p[0] == "compressed") && p[1] == "movie" && movieFolder.MatchString(p[2]) {
		return p[2]
	}
	return ""
}

func (c *catalog) load(folder string) (*movie, error) {
	match := movieFolder.FindStringSubmatch(folder)
	if match == nil {
		return nil, fmt.Errorf("expected a matched movie folder")
	}
	m := &movie{Folder: folder, Title: match[1], Year: match[2], IMDb: match[3], Files: map[string]*movieFile{}, Discs: map[string]discRecord{}, Discarded: map[string]bool{}}
	var data string
	err := c.db.QueryRow("SELECT data FROM movies WHERE folder=?", folder).Scan(&data)
	if err == sql.ErrNoRows {
		return m, nil
	}
	if err != nil {
		return nil, err
	}
	return m, json.Unmarshal([]byte(data), m)
}

func (c *catalog) save(m *movie) error {
	data, err := json.Marshal(m)
	if err != nil {
		return err
	}
	_, err = c.db.Exec(`INSERT INTO movies(folder,data) VALUES(?,?)
		ON CONFLICT(folder) DO UPDATE SET data=excluded.data WHERE movies.data!=excluded.data`, m.Folder, string(data))
	return err
}

func (c *catalog) edit(folder string, change func(*movie)) error {
	c.mu.Lock()
	defer c.mu.Unlock()
	m, err := c.load(folder)
	if err != nil {
		return err
	}
	change(m)
	return c.save(m)
}

func (m *movie) file(raw string) *movieFile {
	if f := m.Files[raw]; f != nil {
		return f
	}
	f := &movieFile{Raw: raw, Output: "compressed/" + strings.TrimSuffix(strings.TrimPrefix(raw, "raw/"), filepath.Ext(raw)) + ".mp4"}
	if numberedPath.MatchString(raw) {
		f.Origin = raw
	}
	m.Files[raw] = f
	return f
}

func (s server) recordMove(input, output, revision string) {
	if s.catalog != nil {
		s.catalog.titleFolders.invalidate()
	}
	s.moveRawTitle(input, output, revision)
	folder := folderFor(input)
	if s.catalog == nil || folder == "" {
		return
	}
	err := s.catalog.edit(folder, func(m *movie) {
		f := m.file(input)
		delete(m.Files, input)
		if output == "" {
			m.Discarded[input] = true
			return
		}
		dest := m.file(output)
		dest.Origin, dest.Source = f.Origin, f.Source
		dest.RawRevision, dest.RawBytes = revision, f.RawBytes
		if f.OutputRevision != "" {
			dest.Output, dest.Options, dest.EncodedFrom, dest.EncodedTo = f.Output, f.Options, f.EncodedFrom, f.EncodedTo
			dest.VersionTag = f.VersionTag
			dest.OutputRevision, dest.OutputBytes = f.OutputRevision, f.OutputBytes
		}
	})
	if err != nil {
		log.Printf("recording title classification: %v", err)
	}
}

func (s server) recordOutput(media *jobs.Media) {
	if s.catalog != nil {
		s.catalog.titleFolders.invalidate()
	}
	if s.catalog == nil || media == nil {
		return
	}
	s.recordRawTitle(media)
	if media.Folder == "" {
		return
	}
	err := s.catalog.edit(media.Folder, func(m *movie) {
		if media.Input == "" {
			f := m.file(media.Output)
			f.Source = media.Source
			delete(m.Discarded, media.Output)
			return
		}
		f := m.file(media.Input)
		f.Output, f.Options = media.Output, media.Options
		f.VersionTag = media.VersionTag
		f.EncodedFrom, _, _ = s.fileVersion(media.Input)
		f.EncodedTo, _, _ = s.fileVersion(media.Output)
		f.OutputRevision = f.EncodedTo
	})
	if err != nil {
		log.Printf("recording movie output: %v", err)
	}
}

func (s server) fileVersion(name string) (string, int64, error) {
	p, err := s.path(name)
	if err != nil {
		return "", 0, err
	}
	info, err := os.Lstat(p)
	if os.IsNotExist(err) {
		return "", 0, nil
	}
	if err != nil {
		return "", 0, err
	}
	if !info.Mode().IsRegular() {
		return "", 0, nil
	}
	return revision(info), info.Size(), nil
}

// Walk only known movie trees. Never enter partial rips, symlinks or hidden
// FFmpeg working directories. File presence always comes from this volume.
func (s server) discover() (map[string][]string, error) {
	found := map[string][]string{}
	for _, base := range []string{"raw/movie", "compressed/movie"} {
		dir, err := s.path(base)
		if err != nil {
			return nil, err
		}
		err = filepath.WalkDir(dir, func(path string, d fs.DirEntry, err error) error {
			if err != nil {
				if os.IsNotExist(err) && path == dir {
					return nil
				}
				return err
			}
			if path == dir {
				return nil
			}
			if strings.HasPrefix(d.Name(), ".") {
				if d.IsDir() {
					return fs.SkipDir
				}
				return nil
			}
			if d.Type()&os.ModeSymlink != 0 {
				return nil
			}
			if filepath.Dir(path) == dir {
				if !d.IsDir() {
					return nil
				}
				if !movieFolder.MatchString(d.Name()) {
					return fs.SkipDir
				}
				if _, ok := found[d.Name()]; !ok {
					found[d.Name()] = nil
				}
				return nil
			}
			if d.Type().IsRegular() && videoFile(path) {
				rel, err := filepath.Rel(s.root, path)
				if err != nil {
					return err
				}
				folder := folderFor(rel)
				found[folder] = append(found[folder], rel)
			}
			return nil
		})
		if err != nil {
			return nil, err
		}
	}
	return found, nil
}

func (s server) reconcile(m *movie, paths []string) error {
	for _, path := range paths {
		if strings.HasPrefix(path, "raw/") {
			m.file(path)
			delete(m.Discarded, path)
		}
	}
	outputs := map[string]bool{}
	for _, file := range m.Files {
		outputs[file.Output] = true
	}
	for _, path := range paths {
		if strings.HasPrefix(path, "compressed/") && !outputs[path] {
			raw := "raw/" + strings.TrimSuffix(strings.TrimPrefix(path, "compressed/"), filepath.Ext(path)) + ".mkv"
			if _, ok := m.Files[raw]; ok {
				raw = path
			}
			m.file(raw).Output = path
		}
	}
	for raw, f := range m.Files {
		var err error
		if strings.HasPrefix(raw, "raw/") {
			f.RawRevision, f.RawBytes, err = s.fileVersion(raw)
			if err != nil {
				return err
			}
		}
		f.OutputRevision, f.OutputBytes, err = s.fileVersion(f.Output)
		if err != nil {
			return err
		}
		if f.VersionTag == "" {
			_, name, _ := strings.Cut(f.Output, "/"+m.Folder+"/")
			if tag := inferTag("movie", m.Folder, name); tag != nil {
				f.VersionTag = tag.Version
			}
		}
		_, name, _ := strings.Cut(raw, "/"+m.Folder+"/")
		tag := inferTag("movie", m.Folder, name)
		switch {
		case numberedPath.MatchString(raw):
			f.Role = "Unreviewed"
		case strings.Contains(raw, "/extras/"):
			f.Role = "Extra"
		case strings.EqualFold(filepath.Base(raw), "trailer.mkv"):
			f.Role = "Trailer"
		case tag != nil && tag.Role == "feature":
			f.Role = "Main feature"
		default:
			f.Role = "Video"
		}
		if f.EncodedFrom == "" && f.EncodedTo == "" && f.RawRevision != "" && f.OutputRevision != "" {
			// Record the first observed pair without guessing its settings.
			f.EncodedFrom, f.EncodedTo = f.RawRevision, f.OutputRevision
		}
		if f.Source == "" && f.Origin != "" {
			f.Source = m.Discs[filepath.Dir(f.Origin)].Source
		}
	}
	return nil
}

type library struct {
	Online   bool
	Movies   []*movie
	TVReview map[string]int
}

func (s server) library() (library, error) {
	c := s.catalog
	c.mu.Lock()
	defer c.mu.Unlock()
	result := library{Movies: []*movie{}}
	found := map[string][]string{}
	if err := s.checkRoot(); err == nil {
		var err error
		found, err = s.discover()
		if err != nil {
			return result, err
		}
		result.Online = s.checkRoot() == nil
		if result.Online {
			result.TVReview, err = s.tvReview()
			if err != nil {
				return result, err
			}
		}
	}
	rows, err := c.db.Query("SELECT folder FROM movies")
	if err != nil {
		return result, err
	}
	defer rows.Close()
	for rows.Next() {
		var folder string
		if err := rows.Scan(&folder); err != nil {
			return result, err
		}
		if _, ok := found[folder]; !ok {
			found[folder] = nil
		}
	}
	if err := rows.Err(); err != nil {
		return result, err
	}
	enrich := c.settings.omdbKey() != ""
	posters, err := c.posterIDs()
	if err != nil {
		return result, err
	}
	for folder, paths := range found {
		m, err := c.load(folder)
		if err != nil {
			return result, err
		}
		if result.Online {
			if err := s.reconcile(m, paths); err != nil {
				return result, err
			}
			if err := s.checkRoot(); err != nil {
				return result, err
			}
			if err := c.save(m); err != nil {
				return result, err
			}
		}
		if !m.Metadata && enrich {
			select {
			case c.enrich <- folder:
			default:
			}
		}
		m.HasPoster = m.HasPoster || posters[m.IMDb]
		result.Movies = append(result.Movies, m)
	}
	slices.SortFunc(result.Movies, func(a, b *movie) int { return strings.Compare(a.Title, b.Title) })
	return result, nil
}

func (s server) checkRoot() error {
	info, err := os.Lstat(s.root)
	if err != nil || !info.IsDir() {
		return errors.New("media root offline")
	}
	return nil
}

func (s server) movieRoutes(mux *http.ServeMux) {
	mux.HandleFunc("GET /disc/latest", s.latestDisc)
	mux.HandleFunc("GET /organize", s.organizerFiles)
	mux.HandleFunc("GET /movies", func(w http.ResponseWriter, r *http.Request) {
		list, err := s.library()
		if err != nil {
			http.Error(w, err.Error(), 500)
			return
		}
		respond(w, list)
	})
	mux.HandleFunc("GET /movies/history", func(w http.ResponseWriter, r *http.Request) {
		list, err := s.catalog.history("WHERE folder=? AND ended>0 ORDER BY ended DESC,id DESC", r.URL.Query().Get("folder"))
		if err != nil {
			http.Error(w, err.Error(), 500)
			return
		}
		respond(w, list)
	})
	mux.HandleFunc("POST /movies/match", s.matchMovie)
	mux.HandleFunc("POST /movies/metadata", s.refreshMetadata)
	mux.HandleFunc("GET /movies/poster", s.poster)
	mux.HandleFunc("POST /movies/transfer/preview", s.transfer)
	mux.HandleFunc("POST /movies/transfer", s.transfer)
	mux.HandleFunc("POST /vmaf", s.queueVMAF)
	mux.HandleFunc("GET /remote/files", s.remoteLibraryFiles)
	mux.HandleFunc("POST /remote/download", s.queueDownload)
	mux.HandleFunc("GET /media/info", s.inspectFile)
	mux.HandleFunc("POST /media/info", s.inspectFile)
	mux.HandleFunc("GET /library/titles", s.libraryTitles)
	mux.HandleFunc("GET /library/local-only", s.localOnlyTitles)
	mux.HandleFunc("GET /library/artwork", s.libraryArtwork)
	mux.HandleFunc("GET /library/poster", s.libraryPoster)
	mux.HandleFunc("POST /library/poster", s.libraryPoster)
	mux.HandleFunc("GET /library/poster-status", s.posterStatus)
	mux.HandleFunc("POST /library/poster-upload", s.queuePosterUpload)
	mux.HandleFunc("GET /tmdb/gallery", s.tmdbGallery)
	mux.HandleFunc("POST /tmdb/gallery", s.tmdbGallery)
	mux.HandleFunc("GET /tmdb/thumbnail", s.tmdbThumbnail)
	mux.HandleFunc("GET /tmdb/selection", s.tmdbSelection)
	mux.HandleFunc("GET /tmdb/artwork", s.tmdbSavedArtwork)
	mux.HandleFunc("DELETE /library/file", s.removeMedia)
	mux.HandleFunc("POST /library/version-tag", s.tagVersion)
	mux.HandleFunc("PUT /library/raw-source", s.setRawSource)
	mux.HandleFunc("POST /library/backup", s.checkBackup)
	mux.HandleFunc("POST /library/remove-folder", s.removeFolder)
	mux.HandleFunc("POST /library/remove-empty", s.removeEmptyTitle)
}
