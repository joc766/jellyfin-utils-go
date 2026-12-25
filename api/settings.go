package main

import (
	"database/sql"
	"encoding/json"
	"fmt"
	"log"
	"net/http"
	"os"
	"path/filepath"
	"slices"
	"strings"
)

// A single settings database stays put when the media root changes.
type settings struct{ db *sql.DB }

type settingsUpdate struct {
	OMDbKey, LocalBase, JellyfinHost, JellyfinUser, JellyfinBase *string
	TMDbKey                                                      *string
	IgnoredFiles                                                 *string
}

// Ignored files are clutter such as .DS_Store that never counts as media.
// Folders holding only these files are treated as empty for safe deletion.
func parseIgnoredFiles(value string) ([]string, error) {
	var names []string
	for _, name := range strings.Split(value, ",") {
		name = strings.TrimSpace(name)
		if name == "" {
			continue
		}
		if name == "." || name == ".." || len(name) > 255 || strings.ContainsAny(name, "/\\\x00") ||
			strings.IndexFunc(name, func(r rune) bool { return r < 32 }) >= 0 {
			return nil, fmt.Errorf("ignored files must be plain filenames: %q", name)
		}
		if !slices.Contains(names, name) {
			names = append(names, name)
		}
	}
	return names, nil
}

func (s *settings) ignoredFiles() []string {
	value, err := s.value("IGNORED_FILES", ".DS_Store")
	if err != nil {
		log.Print("Could not read ignored files settings")
		value = ".DS_Store"
	}
	names, err := parseIgnoredFiles(value)
	if err != nil {
		return []string{".DS_Store"}
	}
	return names
}

func (s server) ignoredFiles() []string { return s.preferences().ignoredFiles() }

func openSettings(dir string) (*settings, error) {
	path := filepath.Join(dir, "settings.sqlite")
	f, err := os.OpenFile(path, os.O_CREATE|os.O_RDWR, 0600)
	if err != nil {
		return nil, err
	}
	err = f.Chmod(0600)
	f.Close()
	if err != nil {
		return nil, err
	}
	db, err := sql.Open("sqlite", path)
	if err != nil {
		return nil, err
	}
	db.SetMaxOpenConns(1)
	if _, err := db.Exec(`CREATE TABLE IF NOT EXISTS settings (name TEXT PRIMARY KEY, value TEXT NOT NULL)`); err != nil {
		db.Close()
		return nil, err
	}
	return &settings{db}, nil
}

func (s *settings) value(name, fallback string) (string, error) {
	if s == nil {
		return fallback, nil
	}
	var value string
	err := s.db.QueryRow("SELECT value FROM settings WHERE name=?", name).Scan(&value)
	if err == sql.ErrNoRows {
		return fallback, nil
	}
	return value, err
}

func (s *settings) omdbKey() string {
	key, err := s.value("OMDB_API_KEY", strings.TrimSpace(os.Getenv("OMDB_API_KEY")))
	if err != nil {
		log.Print("Could not read OMDb settings")
	}
	return key
}

func (s *settings) tmdbKey() string {
	key, err := s.value("TMDB_API_KEY", strings.TrimSpace(os.Getenv("TMDB_API_KEY")))
	if err != nil {
		log.Print("Could not read TMDb settings")
	}
	return key
}

func (s server) preferences() *settings {
	if s.catalog != nil {
		return s.catalog.settings
	}
	return nil
}

var checkSettingsOrigin = http.NewCrossOriginProtection()

func (s server) getSettings(w http.ResponseWriter, r *http.Request) {
	p := s.preferences()
	view := map[string]any{"activeLocalBase": s.root, "omdbConfigured": p.omdbKey() != "", "tmdbConfigured": p.tmdbKey() != "",
		"ignoredFiles": strings.Join(p.ignoredFiles(), ", ")}
	for field, name := range map[string]string{
		"localBase": "LOCAL_BASE", "jellyfinHost": "JELLYFIN_HOST", "jellyfinUser": "JELLYFIN_USER", "jellyfinBase": "JELLYFIN_BASE",
	} {
		fallback := os.Getenv(name)
		if name == "LOCAL_BASE" {
			fallback = s.root
		}
		value, err := p.value(name, fallback)
		if err != nil {
			http.Error(w, "Could not load settings", 500)
			return
		}
		view[field] = value
	}
	respond(w, view)
}

func (s server) putSettings(w http.ResponseWriter, r *http.Request) {
	// Keep credential writes same-origin even when PANEL_DEV enables CORS.
	if err := checkSettingsOrigin.Check(r); err != nil {
		http.Error(w, "Settings can only be changed from the panel", 403)
		return
	}
	var update settingsUpdate
	d := json.NewDecoder(http.MaxBytesReader(w, r.Body, 16384))
	d.DisallowUnknownFields()
	if err := d.Decode(&update); err != nil {
		http.Error(w, "Invalid settings", 400)
		return
	}
	if update.LocalBase != nil {
		path := strings.TrimSpace(*update.LocalBase)
		if path != s.root {
			resolved, err := filepath.EvalSymlinks(path)
			if !filepath.IsAbs(path) || err != nil {
				http.Error(w, "Local media directory must be an existing absolute path", 400)
				return
			}
			if info, err := os.Stat(resolved); err != nil || !info.IsDir() {
				http.Error(w, "Local media path must be a directory", 400)
				return
			}
			path = resolved
		}
		update.LocalBase = &path
	}
	if update.IgnoredFiles != nil {
		names, err := parseIgnoredFiles(*update.IgnoredFiles)
		if err != nil {
			http.Error(w, err.Error(), 400)
			return
		}
		joined := strings.Join(names, ", ")
		update.IgnoredFiles = &joined
	}
	if err := s.preferences().save(update); err != nil {
		log.Print("Could not save settings")
		http.Error(w, "Could not save settings", 500)
		return
	}
	if s.catalog != nil {
		s.catalog.titleFolders.invalidate()
	}
	s.getSettings(w, r)
}

func (s *settings) save(update settingsUpdate) error {
	tx, err := s.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	for name, field := range map[string]*string{
		"LOCAL_BASE": update.LocalBase, "OMDB_API_KEY": update.OMDbKey, "JELLYFIN_HOST": update.JellyfinHost,
		"JELLYFIN_USER": update.JellyfinUser, "JELLYFIN_BASE": update.JellyfinBase, "TMDB_API_KEY": update.TMDbKey,
		"IGNORED_FILES": update.IgnoredFiles,
	} {
		if field == nil {
			continue
		}
		if _, err := tx.Exec(`INSERT INTO settings(name,value) VALUES(?,?)
			ON CONFLICT(name) DO UPDATE SET value=excluded.value`, name, strings.TrimSpace(*field)); err != nil {
			return fmt.Errorf("save %s: %w", name, err)
		}
	}
	return tx.Commit()
}
