package main

import (
	"database/sql"
	"log"
	"net/http"
	"os"
	"path/filepath"
	"strconv"
	"strings"

	"github.com/joc766/jellyfin-utils-go/jobs"
)

// A file has to exist at the recorded revision before any of the scan or
// encode information can be associated with it.
type rawTitle struct {
	Path, Revision, Origin, Duration, Output string
	ScanID                                   int
	Pending                                  bool
	Bytes                                    int64
}

func (s server) recordRawTitle(m *jobs.Media) {
	input := m.Input
	if input == "" {
		input = m.Output
	}
	if !reviewSource(input) {
		return
	}
	version, _, err := s.fileVersion(input)
	if err != nil || version == "" {
		return
	}
	if m.Input == "" {
		_, err = s.catalog.db.Exec(`INSERT OR REPLACE INTO raw_titles VALUES(?,?,?,?,?, '')`,
			input, version, input, m.ScanID, m.RipDuration)
	} else {
		_, err = s.catalog.db.Exec(`INSERT INTO raw_titles VALUES(?,?,'',0,'',?)
			ON CONFLICT(path) DO UPDATE SET output=excluded.output,
			origin=CASE WHEN revision=excluded.revision THEN origin ELSE '' END,
			scan=CASE WHEN revision=excluded.revision THEN scan ELSE 0 END,
			duration=CASE WHEN revision=excluded.revision THEN duration ELSE '' END,
			revision=excluded.revision`, input, version, m.Output)
	}
	if err != nil {
		log.Printf("recording raw title: %v", err)
	}
}

func (s server) moveRawTitle(from, to, version string) {
	if s.catalog == nil {
		return
	}
	var err error
	if to == "" {
		_, err = s.catalog.db.Exec("DELETE FROM raw_titles WHERE path=?", from)
	} else {
		if _, err := s.catalog.db.Exec(`UPDATE file_details SET raw_source=? WHERE raw_source=?`, to, from); err != nil {
			log.Printf("recording encode source move: %v", err)
		}
		var origin string
		if numberedPath.MatchString(from) {
			origin = from
		}
		var result sql.Result
		result, err = s.catalog.db.Exec(`UPDATE OR REPLACE raw_titles SET path=?,
			origin=CASE WHEN origin='' THEN ? ELSE origin END WHERE path=? AND revision=?`, to, origin, from, version)
		if err == nil {
			if n, _ := result.RowsAffected(); n == 0 && origin != "" {
				// Older rips predate the scan linkage. Retain their disc grouping.
				_, err = s.catalog.db.Exec("INSERT OR REPLACE INTO raw_titles VALUES(?,?,?,0,'','')", to, version, from)
			}
		}
	}
	if err != nil {
		log.Printf("recording raw title move: %v", err)
	}
}

func (s server) rawRecords(root string) (map[string]rawTitle, error) {
	rows, err := s.catalog.db.Query(`SELECT path,revision,origin,scan,duration,output FROM raw_titles
		WHERE instr(path,?)=1`, root+"/")
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	records := map[string]rawTitle{}
	for rows.Next() {
		var f rawTitle
		if err := rows.Scan(&f.Path, &f.Revision, &f.Origin, &f.ScanID, &f.Duration, &f.Output); err != nil {
			return nil, err
		}
		records[f.Path] = f
	}
	return records, rows.Err()
}

func (s server) organizerFiles(w http.ResponseWriter, r *http.Request) {
	root := r.URL.Query().Get("root")
	if !reviewRoot(root) {
		http.Error(w, "choose a matched movie or TV show", 400)
		return
	}
	dir, err := s.path(root)
	if err != nil {
		http.Error(w, err.Error(), 400)
		return
	}
	inventory, err := s.collectTransferFiles(transferPlan{}, dir)
	if err != nil {
		http.Error(w, err.Error(), 500)
		return
	}
	records, err := s.rawRecords(root)
	if err != nil {
		http.Error(w, err.Error(), 500)
		return
	}
	var movieData *movie
	if folder := folderFor(root); folder != "" {
		movieData, err = s.catalog.load(folder)
		if err != nil {
			http.Error(w, err.Error(), 500)
			return
		}
	}
	files := []rawTitle{}
	for _, file := range inventory.Files {
		name := root + "/" + file.Name
		if file.ReadOnly || !reviewSource(name) {
			continue
		}
		f := records[name]
		if f.Revision != file.Revision {
			f = rawTitle{Path: name, Revision: file.Revision}
		}
		f.Bytes, f.Pending = file.Bytes, numberedPath.MatchString(name)
		if f.Pending {
			f.Origin = name
		}
		if movieData != nil {
			if old := movieData.Files[name]; old != nil && old.RawRevision == file.Revision {
				if f.Origin == "" {
					f.Origin = old.Origin
				}
				if f.Output == "" && old.OutputRevision != "" {
					f.Output = old.Output
				}
			}
			if f.Duration == "" && numberedPath.MatchString(f.Origin) {
				n, _ := strconv.Atoi(strings.TrimSuffix(strings.TrimPrefix(filepath.Base(f.Origin), "Title "), ".mkv"))
				f.Duration = movieData.Discs[filepath.Dir(f.Origin)].Titles[n].Duration
			}
		}
		files = append(files, f)
	}
	respond(w, files)
}

// Home needs only numbered rips. Skip season trees, extras and staging areas.
func (s server) tvReview() (map[string]int, error) {
	result := map[string]int{}
	root, err := s.path("raw/tv")
	if err != nil {
		return nil, err
	}
	err = filepath.WalkDir(root, func(path string, entry os.DirEntry, err error) error {
		if os.IsNotExist(err) {
			return nil
		}
		if err != nil || path == root {
			return err
		}
		rel, err := filepath.Rel(s.root, path)
		if err != nil {
			return err
		}
		parts := strings.Split(rel, "/")
		if entry.IsDir() {
			if len(parts) == 3 && movieFolder.MatchString(parts[2]) || len(parts) == 4 && discNumber(entry.Name()) > 0 {
				return nil
			}
			return filepath.SkipDir
		}
		if entry.Type().IsRegular() && numberedPath.MatchString(rel) {
			info, err := entry.Info()
			if os.IsNotExist(err) {
				return nil
			}
			if err != nil {
				return err
			}
			if info.Size() > 0 {
				result[parts[2]]++
			}
		}
		return nil
	})
	return result, err
}
