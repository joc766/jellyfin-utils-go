package main

import (
	"context"
	"crypto/sha256"
	"encoding/json"
	"fmt"
	"net/http"
	"path"
	"slices"
	"strconv"
	"strings"
	"time"

	"github.com/joc766/jellyfin-utils-go/jobs"
)

type posterUploadStatus struct {
	Uploaded    bool   `json:",omitempty"`
	Destination string `json:",omitempty"`
	Fingerprint string `json:",omitempty"`
	Replace     bool   `json:",omitempty"`
}

func (s server) planArtworkUpload(ctx context.Context, kind, folder, art string) (transferJob, posterUploadStatus, error) {
	var job transferJob
	var status posterUploadStatus
	id := titleIMDb.FindStringSubmatch(folder)
	dir := "compressed/" + kind + "/" + folder
	if id == nil || !validLibraryPath(dir, 3) || strings.Count(dir, "/") != 2 || !validArtworkSlot(art) {
		return job, status, fmt.Errorf("choose a movie or TV show with an IMDb ID")
	}
	var data []byte
	var err error
	if art == "poster" {
		data, err = s.cachedPoster(folder)
	} else {
		data, err = s.catalog.savedArtwork(strings.ToLower(id[1]), art)
	}
	if err != nil {
		return job, status, err
	}
	ext := imageExtension(data)
	if ext == "" {
		return job, status, fmt.Errorf("choose a %s first", art)
	}
	p, err := s.remoteLocation("")
	if err != nil {
		return job, status, err
	}
	hash := fmt.Sprintf("%x", sha256.Sum256(data))
	out, err := p.ssh(ctx, nil, remotePathCheck+`
library=$1/$2
check_path "$library" "$1"
dir=$library/$3
test -d "$library" || { echo 'The compressed library has not been created on Jellyfin.' >&2; exit 1; }
if [ ! -e "$dir" ] && [ ! -L "$dir" ]; then
  count=$(find "$library" -mindepth 1 -maxdepth 1 -type d \
    \( -iname "*\\[imdbid-$4\\]" -o -iname "*\\[$4\\]" \) -printf x)
  case "$count" in
    "") ;;
    x) dir=$(find "$library" -mindepth 1 -maxdepth 1 -type d \
         \( -iname "*\\[imdbid-$4\\]" -o -iname "*\\[$4\\]" \) -print) ;;
    *) echo 'Multiple compressed folders match this title on Jellyfin.' >&2; exit 1 ;;
  esac
fi
test -n "$dir"
check_path "$dir" "$1"
printf '%s\0' "${dir##*/}"
if [ ! -e "$dir" ]; then exit 0; fi
test -d "$dir"
find "$dir" -mindepth 1 -maxdepth 1 -type f \
  \( -iname 'poster.*' -o -iname 'cover.*' -o -iname 'folder.*' -o -iname '*-poster.*' \
     -o -iname 'thumb.*' -o -iname 'thumbnail.*' -o -iname 'landscape.*' -o -iname '*-thumb.*' \) \
  \( -iname '*.jpg' -o -iname '*.jpeg' -o -iname '*.png' -o -iname '*.webp' \) \
  -exec sh -c '
    set -eu
    size=$1; shift
    for file do
      stamp=$(find "$file" -maxdepth 0 -type f -printf "%s:%T@:%i")
      test -n "$stamp"
      hash=
      if [ "${stamp%%:*}" = "$size" ]; then
        sum=$(sha256sum < "$file")
        hash=${sum%% *}
      fi
      printf "%s\0%s\0%s\0" "${file##*/}" "$stamp" "$hash"
    done
  ' sh "$5" {} +
`, p.Destination, path.Dir(dir), folder, strings.ToLower(id[1]), strconv.Itoa(len(data)))
	if err != nil {
		return job, status, err
	}
	if !strings.HasSuffix(out, "\x00") {
		return job, status, fmt.Errorf("could not read Jellyfin's artwork")
	}
	fields := strings.Split(strings.TrimSuffix(out, "\x00"), "\x00")
	remoteFolder := fields[0]
	remoteDir := path.Dir(dir) + "/" + remoteFolder
	if (len(fields)-1)%3 != 0 || !validLibraryPath(remoteDir, 3) ||
		strings.Count(remoteDir, "/") != 2 || !sameTitle(folder, remoteFolder) {
		return job, status, fmt.Errorf("could not identify the matching Jellyfin folder")
	}
	var existing []transferFile
	for i := 1; i < len(fields); i += 3 {
		name, revision, checksum := fields[i], fields[i+1], fields[i+2]
		if (art == "poster" && !isCover(name)) || (art == "thumb" && !isThumb(name)) {
			continue
		}
		if checksum == hash {
			status.Uploaded = true
			return job, status, nil
		}
		if validLibraryPath(remoteDir+"/"+name, 4) && path.Base(name) == name {
			existing = append(existing, transferFile{Name: name, Revision: revision})
		} else {
			return job, status, fmt.Errorf("Jellyfin has a %s with an unsupported filename", art)
		}
	}
	name, replace := art+ext, ""
	if len(existing) > 0 {
		// Prefer Jellyfin's primary poster when multiple cover names are present.
		slices.SortFunc(existing, func(a, b transferFile) int {
			return strings.Compare(artworkPriority(a.Name), artworkPriority(b.Name))
		})
		name, replace = existing[0].Name, existing[0].Revision
		format := strings.ToLower(path.Ext(name))
		if format == ".jpeg" {
			format = ".jpg"
		}
		if format != ext {
			return job, status, fmt.Errorf("Jellyfin's %s uses a different image format; choose a %s image to replace it", name, format)
		}
	}
	p.Tree, p.Library, p.Destination = "compressed", kind, path.Join(p.Destination, remoteDir)
	job = transferJob{
		Folder: folder, Plan: p,
		File:   transferFile{Name: art + ext, Bytes: int64(len(data)), Revision: hash, CachedPoster: art == "poster", CachedThumb: art == "thumb"},
		Choice: transferSelection{Name: art + ext, DestinationName: name, ReplaceRevision: replace},
	}
	status = posterUploadStatus{
		Destination: path.Join(remoteDir, name), Fingerprint: backupDigest(job), Replace: replace != "",
	}
	job.Artwork = data
	return job, status, nil
}

func artworkPriority(name string) string {
	stem := strings.ToLower(strings.TrimSuffix(name, path.Ext(name)))
	switch stem {
	case "poster", "thumb":
		return "0" + name
	case "cover", "thumbnail":
		return "1" + name
	case "folder", "landscape":
		return "2" + name
	default:
		return "3" + name
	}
}

func (s server) posterStatus(w http.ResponseWriter, r *http.Request) {
	w.Header().Set("Cache-Control", "no-store")
	ctx, cancel := context.WithTimeout(r.Context(), 10*time.Second)
	defer cancel()
	query := r.URL.Query()
	_, status, err := s.planArtworkUpload(ctx, query.Get("kind"), query.Get("folder"), artworkSlot(query.Get("art")))
	if err != nil {
		http.Error(w, err.Error(), 409)
		return
	}
	respond(w, status)
}

func (s server) queuePosterUpload(w http.ResponseWriter, r *http.Request) {
	if checkSettingsOrigin.Check(r) != nil {
		http.Error(w, "Use the panel to queue a poster upload", 403)
		return
	}
	var in struct {
		Folder, Kind, Art, Fingerprint string
		Replace                        bool
	}
	if err := json.NewDecoder(http.MaxBytesReader(w, r.Body, 8192)).Decode(&in); err != nil || in.Fingerprint == "" {
		http.Error(w, "Review the artwork upload first", 400)
		return
	}
	ctx, cancel := context.WithTimeout(r.Context(), 10*time.Second)
	defer cancel()
	job, status, err := s.planArtworkUpload(ctx, in.Kind, in.Folder, artworkSlot(in.Art))
	if err != nil {
		http.Error(w, err.Error(), 409)
		return
	}
	if status.Fingerprint != in.Fingerprint || status.Replace != in.Replace {
		http.Error(w, "The artwork or its destination changed; review the upload again", 409)
		return
	}
	ids, err := s.queue.AddBatch([]jobs.Spec{s.transferSpec(job)})
	if err != nil {
		http.Error(w, err.Error(), 409)
		return
	}
	respondSubmission(w, ids, map[string]int{"taskID": ids[0]})
}
