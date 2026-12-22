package main

import (
	"encoding/json"
	"fmt"
	"net/http"
	"strings"
)

type rawSourceRequest struct {
	Output, OutputRevision, RawRevision string
	Raw                                 *string
}

func (s server) setRawSource(w http.ResponseWriter, r *http.Request) {
	if checkSettingsOrigin.Check(r) != nil {
		http.Error(w, "Use the panel to choose a raw source", 403)
		return
	}
	var in rawSourceRequest
	if err := json.NewDecoder(http.MaxBytesReader(w, r.Body, 8192)).Decode(&in); err != nil ||
		!validLibraryPath(in.Output, 4) || !strings.HasPrefix(in.Output, "compressed/") ||
		!videoFile(in.Output) || in.OutputRevision == "" {
		http.Error(w, "Choose a local compressed video", 400)
		return
	}
	if in.Raw != nil && *in.Raw != "" {
		raw, output := strings.SplitN(*in.Raw, "/", 4), strings.SplitN(in.Output, "/", 4)
		if !validLibraryPath(*in.Raw, 4) || raw[0] != "raw" || raw[1] != output[1] ||
			!sameTitle(raw[2], output[2]) || !videoFile(*in.Raw) || numberedPath.MatchString(*in.Raw) || in.RawRevision == "" {
			http.Error(w, "Choose an organized raw video from the same title", 400)
			return
		}
	}
	if err := s.saveRawSource(in); err != nil {
		http.Error(w, err.Error(), 409)
		return
	}
	w.WriteHeader(http.StatusNoContent)
}

func (s server) saveRawSource(in rawSourceRequest) error {
	c := s.catalog
	c.mu.Lock()
	defer c.mu.Unlock()

	revision, size, err := s.fileVersion(in.Output)
	if err != nil || revision != in.OutputRevision || size == 0 {
		return fmt.Errorf("the compressed file changed; refresh before choosing its source")
	}
	if in.Raw == nil {
		_, err := c.db.Exec(`DELETE FROM raw_source_choices WHERE output=?`, in.Output)
		return err
	}
	if *in.Raw != "" {
		revision, size, err := s.fileVersion(*in.Raw)
		if err != nil || revision != in.RawRevision || size == 0 {
			return fmt.Errorf("the raw file changed; refresh before choosing it")
		}
	}
	_, err = c.db.Exec(`INSERT OR REPLACE INTO raw_source_choices(output,output_revision,raw) VALUES(?,?,?)`,
		in.Output, in.OutputRevision, *in.Raw)
	return err
}

func (c *catalog) rawSourceChoices(root string, files []transferFile) (map[string]string, error) {
	rows, err := c.db.Query(`SELECT output,output_revision,raw FROM raw_source_choices WHERE instr(output,?)=1`, root+"/")
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	revisions := make(map[string]string, len(files))
	for _, file := range files {
		revisions[root+"/"+file.Name] = file.Revision
	}
	result := make(map[string]string)
	for rows.Next() {
		var output, revision, raw string
		if err := rows.Scan(&output, &revision, &raw); err != nil {
			return nil, err
		}
		if revisions[output] == revision {
			result[output] = raw
		}
	}
	return result, rows.Err()
}
