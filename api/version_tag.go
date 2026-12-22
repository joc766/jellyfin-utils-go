package main

import (
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"path"
	"strings"
	"unicode"
	"unicode/utf8"
)

type versionTagRequest struct {
	Path, Revision, Tag string
}

func validVersionTag(tag string) bool {
	return len(tag) <= 100 && utf8.ValidString(tag) && strings.TrimSpace(tag) == tag &&
		!strings.ContainsAny(tag, `/\:*?"<>|`) && !strings.Contains(tag, " - ") &&
		strings.IndexFunc(tag, unicode.IsControl) < 0
}

func (s server) tagVersion(w http.ResponseWriter, r *http.Request) {
	if checkSettingsOrigin.Check(r) != nil {
		http.Error(w, "Use the panel to edit a version tag", 403)
		return
	}
	var in versionTagRequest
	if err := json.NewDecoder(http.MaxBytesReader(w, r.Body, 8192)).Decode(&in); err != nil ||
		!validLibraryPath(in.Path, 4) || !videoFile(in.Path) || numberedPath.MatchString(in.Path) || in.Revision == "" {
		http.Error(w, "Choose an organized local video", 400)
		return
	}
	in.Tag = strings.TrimSpace(in.Tag)
	if !validVersionTag(in.Tag) {
		http.Error(w, "Enter a short tag without filename separators", 400)
		return
	}
	target, err := s.renameVersion(in)
	if err != nil {
		http.Error(w, err.Error(), 409)
		return
	}
	respond(w, map[string]string{"path": target})
}

func (s server) renameVersion(in versionTagRequest) (string, error) {
	c := s.catalog
	parts := strings.SplitN(in.Path, "/", 4)
	tag := inferTag(parts[1], parts[2], parts[3])
	err := c.db.QueryRow(`SELECT role,label,season,episode,height,version_tag FROM media_tags
		WHERE location=? AND revision=? AND version_tag IS NOT NULL`, "local:"+in.Path, in.Revision).
		Scan(&tag.Role, &tag.Label, &tag.Season, &tag.Episode, &tag.Height, &tag.Version)
	if err != nil && err != sql.ErrNoRows {
		return "", err
	}
	ext := path.Ext(in.Path)
	stem := strings.TrimSuffix(in.Path, ext)
	if tag.Version != "" {
		stem = strings.TrimSuffix(stem, " - "+tag.Version)
	}
	if in.Tag != "" {
		stem += " - " + in.Tag
	}
	target := stem + ext
	if len(path.Base(target)) > 255 || !validLibraryPath(target, 4) || numberedPath.MatchString(target) {
		return "", fmt.Errorf("the tagged filename is not valid")
	}
	from, err := s.path(in.Path)
	if err != nil {
		return "", err
	}
	to, err := s.path(target)
	if err != nil {
		return "", err
	}
	release, err := s.queue.ReservePaths(from, to)
	if err != nil {
		return "", err
	}
	defer release()
	current, size, err := s.fileVersion(in.Path)
	if err != nil || current != in.Revision || size == 0 {
		return "", fmt.Errorf("the file changed; refresh before editing its tag")
	}
	if target == in.Path {
		return target, nil
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	old, err := s.localCopyEntry(in.Path)
	if err != nil {
		return "", err
	}
	var movieData *movie
	if folder := folderFor(in.Path); folder != "" {
		movieData, err = c.load(folder)
		if err != nil {
			return "", err
		}
	}
	tx, err := c.db.Begin()
	if err != nil {
		return "", err
	}
	defer tx.Rollback()
	if err := moveNew(from, to); err != nil {
		return "", fmt.Errorf("could not rename the file: %w", err)
	}
	tag.Version = in.Tag
	if err := s.saveVersionMove(tx, in, target, old, tag, movieData); err != nil {
		return "", errors.Join(err, moveNew(to, from))
	}
	if err := tx.Commit(); err != nil {
		return "", errors.Join(err, moveNew(to, from))
	}
	return target, nil
}

func (s server) saveVersionMove(tx *sql.Tx, in versionTagRequest, target string, old backupEntry, tag *mediaTag, m *movie) error {
	current, err := s.localCopyEntry(target)
	if err != nil {
		return err
	}
	if backupIdentity(current.Revision) != backupIdentity(old.Revision) {
		return fmt.Errorf("the renamed file no longer matches the original")
	}
	revision, _, err := s.fileVersion(target)
	if err != nil || revision != in.Revision {
		return fmt.Errorf("the file changed during the rename")
	}
	from, to := "local:"+in.Path, "local:"+target
	parts := strings.SplitN(in.Path, "/", 4)
	dir, oldName := strings.Join(parts[:3], "/"), parts[3]
	newName := strings.TrimPrefix(target, dir+"/")
	for _, update := range []struct {
		query string
		args  []any
	}{
		{`UPDATE OR REPLACE file_details SET location=? WHERE location=? AND revision=?`, []any{to, from, in.Revision}},
		{`UPDATE file_details SET raw_source=? WHERE raw_source=?`, []any{target, in.Path}},
		{`UPDATE OR REPLACE raw_titles SET path=? WHERE path=? AND revision=?`, []any{target, in.Path, in.Revision}},
		{`UPDATE raw_titles SET output=? WHERE output=?`, []any{target, in.Path}},
		{`UPDATE OR REPLACE raw_source_choices SET output=? WHERE output=?`, []any{target, in.Path}},
		{`UPDATE raw_source_choices SET raw=? WHERE raw=?`, []any{target, in.Path}},
		{`UPDATE OR REPLACE file_copy_checks SET local_name=?,local_revision=?
			WHERE local_dir=? AND local_name=? AND local_revision=?`,
			[]any{newName, current.Revision, dir, oldName, old.Revision}},
		{`UPDATE vmaf_scores SET raw=?,raw_stamp=?,result=json_set(result,'$.Raw',?)
			WHERE raw=? AND raw_stamp=?`, []any{target, current.Revision, target, in.Path, old.Revision}},
		{`UPDATE OR REPLACE vmaf_scores SET output=?,output_stamp=?,result=json_set(result,'$.Output',?)
			WHERE output=? AND output_stamp=?`, []any{target, current.Revision, target, in.Path, old.Revision}},
		{`DELETE FROM media_tags WHERE location=?`, []any{from}},
	} {
		if _, err := tx.Exec(update.query, update.args...); err != nil {
			return err
		}
	}
	if err := saveMediaTag(tx, to, in.Revision, tag); err != nil {
		return err
	}
	if m == nil {
		return nil
	}
	if file := m.Files[in.Path]; file != nil {
		delete(m.Files, in.Path)
		file.Raw = target
		m.Files[target] = file
	}
	for _, file := range m.Files {
		if file.Output == in.Path {
			file.Output = target
			file.VersionTag = tag.Version
		}
	}
	data, err := json.Marshal(m)
	if err != nil {
		return err
	}
	_, err = tx.Exec(`UPDATE movies SET data=? WHERE folder=?`, string(data), m.Folder)
	return err
}
