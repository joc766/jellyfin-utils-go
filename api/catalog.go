package main

import (
	"context"
	"crypto/sha256"
	"database/sql"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"sync"
	"time"

	"github.com/joc766/jellyfin-utils-go/jobs"
	_ "modernc.org/sqlite"
)

// The catalog is local to the server. Each media root gets a separate file so
// identical relative paths on two volumes never share state.
type catalog struct {
	titleFolders titleFolderCache
	settings     *settings
	db           *sql.DB
	mu           sync.Mutex // serialize workspace read-modify-write operations
	scanMu       sync.Mutex // one bulk probe pass per catalog
	enrich       chan string
	backupWork   chan func(context.Context)
	backupDone   chan struct{}
	stop         context.CancelFunc
	done         chan struct{}
}

func stateDirectory() (string, error) {
	dir := os.Getenv("MEDIA_STATE_DIR")
	if dir == "" {
		base, err := os.UserConfigDir()
		if err != nil {
			return "", err
		}
		dir = filepath.Join(base, "jellyfin-utils")
	}
	if err := os.MkdirAll(dir, 0700); err != nil {
		return "", err
	}
	return dir, nil
}

func catalogPath(dir, root string) string {
	sum := sha256.Sum256([]byte(root))
	return filepath.Join(dir, fmt.Sprintf("library-%x.sqlite", sum[:12]))
}

var migrations = []string{`
	CREATE TABLE movies (folder TEXT PRIMARY KEY, data TEXT NOT NULL, poster BLOB);
	CREATE TABLE jobs (id INTEGER PRIMARY KEY, folder TEXT NOT NULL, ended INTEGER NOT NULL, state TEXT NOT NULL);
	CREATE INDEX jobs_by_movie ON jobs(folder,ended DESC);
	CREATE INDEX jobs_by_time ON jobs(ended DESC);
`, `
	CREATE TABLE file_details (
		location TEXT PRIMARY KEY, revision TEXT NOT NULL, probe TEXT, encoding TEXT
	);
`, `
	CREATE TABLE library_posters (imdb TEXT PRIMARY KEY, poster BLOB NOT NULL);
`, `
	CREATE TABLE library_tmdb_artwork (
		imdb TEXT NOT NULL, kind TEXT NOT NULL, image_path TEXT NOT NULL, image BLOB NOT NULL,
		PRIMARY KEY(imdb,kind)
	);
`, `
	CREATE TABLE backup_checks (
		title TEXT PRIMARY KEY, snapshot TEXT NOT NULL, verified INTEGER, checked INTEGER NOT NULL
	);
`, `
	CREATE TABLE upload_names (
		destination TEXT NOT NULL, local_dir TEXT NOT NULL, local_name TEXT NOT NULL, remote_name TEXT NOT NULL,
		local_revision TEXT NOT NULL, remote_revision TEXT NOT NULL, verified INTEGER NOT NULL,
		PRIMARY KEY (destination,local_dir,local_name,remote_name)
	);
`, `
	ALTER TABLE upload_names RENAME TO file_copy_checks;
	ALTER TABLE file_copy_checks ADD COLUMN checksum TEXT NOT NULL DEFAULT '';
	ALTER TABLE file_copy_checks ADD COLUMN checked INTEGER NOT NULL DEFAULT 0;
`, `
	ALTER TABLE library_tmdb_artwork RENAME TO library_artwork;
	INSERT INTO library_artwork(imdb,kind,image_path,image)
		SELECT imdb,'thumb',image_path,image FROM library_artwork WHERE kind='backdrop';
`, `
	CREATE TABLE raw_titles (
		path TEXT PRIMARY KEY, revision TEXT NOT NULL, origin TEXT NOT NULL,
		scan INTEGER NOT NULL, duration TEXT NOT NULL, output TEXT NOT NULL
	);
`, `
	CREATE TABLE media_tags (
		location TEXT PRIMARY KEY, revision TEXT NOT NULL, role TEXT NOT NULL,
		label TEXT NOT NULL, season INTEGER, episode INTEGER, height INTEGER NOT NULL
	);
`, `
	CREATE TABLE vmaf_scores (
		output TEXT NOT NULL, full INTEGER NOT NULL, raw TEXT NOT NULL,
		raw_stamp TEXT NOT NULL, output_stamp TEXT NOT NULL, result TEXT NOT NULL,
		PRIMARY KEY(output,full)
	);
`, `
	ALTER TABLE media_tags ADD COLUMN version_tag TEXT;
`, `
	CREATE TABLE raw_source_choices (
		output TEXT PRIMARY KEY NOT NULL, output_revision TEXT NOT NULL, raw TEXT NOT NULL
	);
`, `
	ALTER TABLE file_details ADD COLUMN raw_source TEXT;
`}

func migrate(db *sql.DB) error {
	tx, err := db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	var version int
	if err := tx.QueryRow("PRAGMA user_version").Scan(&version); err != nil {
		return err
	}
	if version < 0 || version > len(migrations) {
		return fmt.Errorf("unsupported catalog schema %d", version)
	}
	for ; version < len(migrations); version++ {
		if _, err := tx.Exec(migrations[version]); err != nil {
			return err
		}
		if _, err := tx.Exec(fmt.Sprintf("PRAGMA user_version = %d", version+1)); err != nil {
			return err
		}
	}
	return tx.Commit()
}

func openCatalog(path string, preferences *settings) (*catalog, error) {
	db, err := sql.Open("sqlite", path)
	if err != nil {
		return nil, err
	}
	db.SetMaxOpenConns(1)
	if _, err = db.Exec("PRAGMA busy_timeout=5000; PRAGMA journal_mode=WAL;"); err == nil {
		err = migrate(db)
	}
	if err != nil {
		db.Close()
		return nil, err
	}
	ctx, stop := context.WithCancel(context.Background())
	c := &catalog{
		db: db, settings: preferences, enrich: make(chan string, 64), stop: stop, done: make(chan struct{}),
		backupWork: make(chan func(context.Context)), backupDone: make(chan struct{}),
	}
	go c.metadataWorker(ctx)
	go c.backupWorker(ctx)
	return c, nil
}

func (c *catalog) close() {
	c.stop()
	<-c.done
	<-c.backupDone
	c.db.Close()
}

type storedJob struct {
	jobs.State
	Resume json.RawMessage `json:",omitempty"`
}

func (c *catalog) saveJobs(states []jobs.State) error {
	tx, err := c.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	for _, state := range states {
		var folder string
		if state.Media != nil {
			folder = state.Media.Folder
		}
		data, err := json.Marshal(storedJob{state, state.ResumeData})
		if err != nil {
			return err
		}
		if _, err := tx.Exec(`INSERT INTO jobs(id,folder,ended,state) VALUES(?,?,?,?)
			ON CONFLICT(id) DO UPDATE SET ended=excluded.ended,state=excluded.state`, state.ID, folder, state.EndedAt, string(data)); err != nil {
			return err
		}
	}
	return tx.Commit()
}

func (c *catalog) history(query string, args ...any) ([]jobs.State, error) {
	rows, err := c.db.Query("SELECT state FROM jobs "+query, args...)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	list := []jobs.State{}
	for rows.Next() {
		var data []byte
		var j storedJob
		if err := rows.Scan(&data); err != nil {
			return nil, err
		}
		if err := json.Unmarshal(data, &j); err != nil {
			return nil, err
		}
		j.State.ResumeData = j.Resume
		list = append(list, j.State)
	}
	return list, rows.Err()
}

// Never restart a command against an unknown disc after a crash.
func (s server) restoreQueue() (*jobs.Queue, error) {
	c := s.catalog
	old, err := c.history("WHERE ended=0 ORDER BY id")
	if err != nil {
		return nil, err
	}
	var paused []jobs.PausedJob
	for i := range old {
		j := &old[i]
		if len(j.ResumeData) > 0 {
			var transfer transferJob
			if err := json.Unmarshal(j.ResumeData, &transfer); err != nil {
				return nil, fmt.Errorf("restore transfer #%d: %w", j.ID, err)
			}
			if j.Status == "cancelling" {
				j.ErrMsg = "Server stopped during cancellation. Cancel again to finish discarding the partial upload."
			}
			j.Status, j.CanPause, j.CleaningUp = "paused", true, false
			j.TransferBytesPerSecond = 0
			paused = append(paused, jobs.PausedJob{State: *j, Spec: s.transferSpec(transfer)})
			continue
		}
		j.Status, j.Finished, j.Failed = "interrupted", true, true
		j.ErrMsg = "Server stopped before this job finished. Check the files and disc before retrying."
		j.EndedAt = time.Now().UnixMilli()
	}
	if len(old) > 0 {
		if err := c.saveJobs(old); err != nil {
			return nil, err
		}
	}
	var next int
	if err := c.db.QueryRow("SELECT COALESCE(MAX(id),0) FROM jobs").Scan(&next); err != nil {
		return nil, err
	}
	list, err := c.history("ORDER BY ended DESC,id DESC LIMIT 100")
	if err != nil {
		return nil, err
	}
	slices.Reverse(list)
	return jobs.NewWithHistory(next, list, paused, c.saveJobs), nil
}
