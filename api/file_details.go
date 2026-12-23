package main

import (
	"context"
	"database/sql"
	"encoding/json"
	"fmt"
	"net/http"
	"os"
	"os/exec"
	"path"
	"sort"
	"strconv"
	"strings"
	"time"

	"github.com/joc766/jellyfin-utils-go/ffmpeg"
)

type fileDetails struct {
	transferFile
	Probe      json.RawMessage `json:",omitempty"`
	ProbeError string          `json:",omitempty"`
	Encoding   *ffmpeg.Options `json:",omitempty"`
}

func (c *catalog) fileDetails(location, revision string) (fileDetails, error) {
	var result fileDetails
	var probe, encoding []byte
	err := c.db.QueryRow(`SELECT probe, encoding FROM file_details WHERE location=? AND revision=?`,
		location, revision).Scan(&probe, &encoding)
	if err == sql.ErrNoRows {
		return result, nil
	}
	if err != nil {
		return result, err
	}
	result.Probe = probe
	if len(encoding) > 0 {
		err = json.Unmarshal(encoding, &result.Encoding)
	}
	return result, err
}

func (c *catalog) saveFileDetails(location, revision string, probe json.RawMessage, options *ffmpeg.Options) error {
	return c.saveDetails(location, revision, probe, options, nil)
}

func (c *catalog) saveDetails(location, revision string, probe json.RawMessage, options *ffmpeg.Options, rawSource *string) error {
	var encoding any
	if options != nil {
		data, err := json.Marshal(options)
		if err != nil {
			return err
		}
		encoding = string(data)
	}
	var details any
	if len(probe) > 0 {
		details = string(probe)
	}
	_, err := c.db.Exec(`INSERT INTO file_details(location,revision,probe,encoding,raw_source) VALUES(?,?,?,?,?)
		ON CONFLICT(location) DO UPDATE SET revision=excluded.revision,
		probe=coalesce(excluded.probe, CASE WHEN revision=excluded.revision THEN probe END),
		encoding=coalesce(excluded.encoding, CASE WHEN revision=excluded.revision THEN encoding END),
		raw_source=coalesce(excluded.raw_source, CASE WHEN revision=excluded.revision THEN raw_source END)`,
		location, revision, details, encoding, rawSource)
	return err
}

func (s server) localDetails(rel, version string) (fileDetails, error) {
	result, err := s.catalog.fileDetails("local:"+rel, version)
	if err != nil || result.Encoding != nil {
		return result, err
	}
	if folder := folderFor(rel); folder != "" {
		m, err := s.catalog.load(folder)
		if err != nil {
			return result, err
		}
		for _, f := range m.Files {
			if f.Output == rel && f.EncodedTo == version && f.Options != nil {
				result.Encoding = f.Options
				break
			}
		}
	}
	return result, nil
}

func validLibraryPath(rel string, minParts int) bool {
	parts := strings.Split(rel, "/")
	if len(parts) < minParts || (parts[0] != "raw" && parts[0] != "compressed") ||
		(parts[1] != "movie" && parts[1] != "tv") || strings.ContainsAny(rel, "\\\r\n\x00") {
		return false
	}
	for _, part := range parts {
		if part == "" || strings.HasPrefix(part, ".") {
			return false
		}
	}
	return true
}

func remoteKey(p transferPlan, name string) string {
	return "ssh://" + p.User + "@" + p.Host + ":" + name
}

func remoteModified(revision string) int64 {
	seconds, _, _ := strings.Cut(revision, ":")
	n, _ := strconv.ParseFloat(seconds, 64)
	return int64(n * 1000)
}

// Arguments are absolute paths composed from the configured root and a clean
// library-relative path. Reject links along the library-relative portion.
const remotePathCheck = `
set -eu
check_path() {
  item=$1
  base=$2
  while [ "$item" != "$base" ]; do
    if [ -L "$item" ]; then echo 'Symlink in media path' >&2; exit 1; fi
    item=${item%/*}
  done
}
`

func (p transferPlan) remoteFile(ctx context.Context, base string) (transferFile, error) {
	out, err := p.ssh(ctx, nil, remotePathCheck+`
check_path "$1" "$2"
test -f "$1"
find "$1" -maxdepth 0 -printf '%s:%T@:%i'
`, p.Destination, base)
	if err != nil {
		return transferFile{}, err
	}
	size, stamp, found := strings.Cut(out, ":")
	n, err := strconv.ParseInt(size, 10, 64)
	if !found || err != nil {
		return transferFile{}, fmt.Errorf("invalid remote file revision")
	}
	return transferFile{Name: path.Base(p.Destination), Revision: out, Bytes: n, Modified: remoteModified(stamp)}, nil
}

func (s server) remoteLibraryFiles(w http.ResponseWriter, r *http.Request) {
	dir := r.URL.Query().Get("dir")
	if !validLibraryPath(dir, 2) {
		http.Error(w, "Choose a remote library folder", 400)
		return
	}
	p, err := s.remoteLocation(dir)
	if err != nil {
		http.Error(w, err.Error(), 400)
		return
	}
	ctx, cancel := context.WithTimeout(r.Context(), 15*time.Second)
	defer cancel()
	base := strings.TrimSuffix(p.Destination, "/"+dir)
	out, err := p.ssh(ctx, nil, remotePathCheck+`
check_path "$1" "$2"
test -d "$1"
find "$1" -mindepth 1 -maxdepth 1 ! -name '.*' \( -type d -o -type f \) -printf '%y\0%f\0%s\0%T@:%i\0'
`, p.Destination, base)
	if err != nil {
		http.Error(w, err.Error(), 502)
		return
	}
	result := struct {
		Folders, Files []string
		Details        map[string]transferFile
	}{[]string{}, []string{}, map[string]transferFile{}}
	all := r.URL.Query().Has("all")
	if out != "" {
		fields := strings.Split(strings.TrimSuffix(out, "\x00"), "\x00")
		if len(fields)%4 != 0 {
			http.Error(w, "Invalid remote listing", 502)
			return
		}
		for i := 0; i < len(fields); i += 4 {
			kind, name, size, stamp := fields[i], fields[i+1], fields[i+2], fields[i+3]
			if kind == "d" {
				result.Folders = append(result.Folders, name)
			} else if all || videoFile(name) {
				n, _ := strconv.ParseInt(size, 10, 64)
				result.Files = append(result.Files, name)
				result.Details[name] = transferFile{Name: name, Bytes: n, Modified: remoteModified(stamp), Revision: size + ":" + stamp}
			}
		}
	}
	sort.Strings(result.Folders)
	sort.Strings(result.Files)
	respond(w, result)
}

const probeEntries = "format=duration,bit_rate,format_name:stream=index,codec_type,codec_name,width,height,channels,channel_layout,bit_rate,sample_rate:stream_tags=language,title"

func detailedProbe(ctx context.Context, filename string) (json.RawMessage, error) {
	data, err := exec.CommandContext(ctx, "ffprobe", "-v", "error", "-protocol_whitelist", "file", "-show_entries", probeEntries, "-of", "json", filename).Output()
	if err != nil {
		return nil, fmt.Errorf("ffprobe: %w", err)
	}
	if !json.Valid(data) {
		return nil, fmt.Errorf("invalid ffprobe response")
	}
	return data, nil
}

// Keep both revision checks and the probe in a single SSH request.
func (p transferPlan) remoteProbe(ctx context.Context, base, revision string) (json.RawMessage, error) {
	out, err := p.ssh(ctx, nil, remotePathCheck+`
check_revision() {
  check_path "$1" "$2"
  [ "$(find "$1" -maxdepth 0 -type f -printf '%s:%T@:%i')" = "$3" ] ||
    { echo 'remote file changed during inspection' >&2; exit 1; }
}
check_revision "$1" "$2" "$3"
ffprobe -v error -protocol_whitelist file -show_entries "$4" -of json "$1"
check_revision "$1" "$2" "$3"
`, p.Destination, base, revision, probeEntries)
	if err != nil {
		return nil, err
	}
	if !json.Valid([]byte(out)) {
		return nil, fmt.Errorf("invalid ffprobe response")
	}
	return json.RawMessage(out), nil
}

func (s server) inspectFile(w http.ResponseWriter, r *http.Request) {
	rel := r.URL.Query().Get("path")
	remote := r.URL.Query().Get("side") == "remote"
	runProbe := r.Method == http.MethodPost
	if !validLibraryPath(rel, 4) || !videoFile(rel) {
		http.Error(w, "Choose a media file", 400)
		return
	}
	ctx, cancel := context.WithTimeout(r.Context(), 18*time.Second)
	defer cancel()
	result, err := s.inspectDetails(ctx, rel, remote, runProbe)
	if err != nil {
		http.Error(w, err.Error(), 400)
		return
	}
	respond(w, result)
}

func (s server) inspectDetails(ctx context.Context, rel string, remote, runProbe bool) (fileDetails, error) {
	if remote {
		p, err := s.remoteLocation(rel)
		if err != nil {
			return fileDetails{}, err
		}
		base := strings.TrimSuffix(p.Destination, "/"+rel)
		file, err := p.remoteFile(ctx, base)
		if err != nil {
			return fileDetails{}, err
		}
		location := remoteKey(p, p.Destination)
		result, err := s.catalog.fileDetails(location, file.Revision)
		if err != nil {
			return result, err
		}
		result.transferFile = file
		if runProbe {
			result.Probe, err = p.remoteProbe(ctx, base, file.Revision)
			if err != nil {
				return result, err
			}
			err = s.catalog.saveFileDetails(location, file.Revision, result.Probe, nil)
			if err != nil {
				return result, err
			}
		}
		return result, nil
	}
	filename, err := s.input(rel)
	if err != nil {
		return fileDetails{}, err
	}
	info, err := os.Stat(filename)
	if err != nil {
		return fileDetails{}, err
	}
	version := revision(info)
	result, err := s.localDetails(rel, version)
	if err != nil {
		return result, err
	}
	result.transferFile = transferFile{Name: path.Base(rel), Bytes: info.Size(), Modified: info.ModTime().UnixMilli(), Revision: version}
	if runProbe || len(result.Probe) == 0 {
		result.Probe, err = detailedProbe(ctx, filename)
		if err != nil {
			result.ProbeError = err.Error()
			return result, nil
		}
		current, _, err := s.fileVersion(rel)
		if err != nil || current != version {
			return result, fmt.Errorf("local file changed during inspection")
		}
		if err := s.catalog.saveFileDetails("local:"+rel, version, result.Probe, nil); err != nil {
			return result, err
		}
	}
	return result, nil
}
