package main

import (
	"bytes"
	"context"
	"database/sql"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"os/exec"
	"path/filepath"
	"regexp"
	"strings"
	"time"

	"github.com/joc766/jellyfin-utils-go/omdb"
)

// Scan numbers describe removable media, not an instruction to re-use a
// drive after restarting. A new rip always uses the current scan.
func (s server) matchMovie(w http.ResponseWriter, r *http.Request) {
	var in struct {
		Folder, Disc string
		Draft        bool
		Scan         discRecord
	}
	if err := json.NewDecoder(http.MaxBytesReader(w, r.Body, 1<<20)).Decode(&in); err != nil ||
		!movieFolder.MatchString(in.Folder) || (in.Disc != "" && !discFolder.MatchString(in.Disc)) ||
		(in.Scan.Source != "" && in.Scan.Source != "dvd" && in.Scan.Source != "bd") {
		http.Error(w, "invalid movie or disc", 400)
		return
	}
	if err := s.catalog.edit(in.Folder, func(m *movie) {
		if in.Draft {
			// Choosing a match precedes entering a disc number. Keep the
			// provisional scan separate from previously confirmed discs.
			m.PendingScan, m.PendingDisc = &in.Scan, in.Disc
		} else if len(in.Scan.Titles) > 0 {
			m.Discs[filepath.Join("raw/movie", in.Folder, in.Disc)] = in.Scan
			m.PendingScan, m.PendingDisc = nil, ""
		}
	}); err != nil {
		http.Error(w, err.Error(), 500)
		return
	}
	w.WriteHeader(204)
}

// Artwork is fetched only from the OMDb result, never from a caller's URL.
func posterBytes(ctx context.Context, src string) []byte {
	u, err := url.Parse(src)
	if err != nil || u.Scheme != "https" || u.User != nil || (u.Host != "m.media-amazon.com" && u.Host != "ia.media-imdb.com" && u.Host != "images-na.ssl-images-amazon.com") {
		return nil
	}
	req, err := http.NewRequestWithContext(ctx, "GET", src, nil)
	if err != nil {
		return nil
	}
	client := http.Client{Timeout: 10 * time.Second, CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse }}
	resp, err := client.Do(req)
	if err != nil {
		return nil
	}
	defer resp.Body.Close()
	if resp.StatusCode != 200 {
		return nil
	}
	const max = 4 << 20
	data, err := io.ReadAll(io.LimitReader(resp.Body, max+1))
	if err != nil || len(data) > max {
		return nil
	}
	switch http.DetectContentType(data) {
	case "image/jpeg", "image/png", "image/webp":
		return data
	}
	return nil
}

func (s server) previewOMDbArtwork(w http.ResponseWriter, r *http.Request) {
	if s.catalog == nil {
		http.Error(w, "No library catalog", http.StatusServiceUnavailable)
		return
	}
	query := r.URL.Query()
	id, kind := query.Get("imdb"), query.Get("kind")
	if !posterIMDb.MatchString(id) || (kind != "movie" && kind != "series") {
		http.Error(w, "Choose an IMDb title", http.StatusBadRequest)
		return
	}
	data, err := s.omdbArtwork(r.Context(), id, kind)
	if err != nil {
		http.Error(w, "Could not load OMDb artwork", http.StatusBadGateway)
		return
	}
	if len(data) == 0 {
		http.Error(w, "Poster is unavailable", http.StatusNotFound)
		return
	}
	serveLibraryArtwork(w, r, data)
}

func (c *catalog) fetchMetadata(ctx context.Context, folder, key string) error {
	match := movieFolder.FindStringSubmatch(folder)
	if match == nil {
		return fmt.Errorf("invalid movie")
	}
	var exists int
	if err := c.db.QueryRow("SELECT 1 FROM movies WHERE folder=?", folder).Scan(&exists); err != nil {
		return fmt.Errorf("unknown movie")
	}
	results, err := omdb.Search(ctx, match[3], "movie", key)
	if err != nil {
		return err
	}
	data := results[0]
	if data.ImdbID != match[3] {
		return fmt.Errorf("unexpected IMDb ID")
	}
	poster := posterBytes(ctx, data.Poster)
	c.mu.Lock()
	defer c.mu.Unlock()
	m, err := c.load(folder)
	if err != nil {
		return err
	}
	m.Title, m.Year = data.Title, data.Year
	m.Director, m.Runtime, m.Genre, m.Metadata = data.Director, data.Runtime, data.Genre, true
	m.HasPoster = m.HasPoster || len(poster) > 0
	info, err := json.Marshal(m)
	if err != nil {
		return err
	}
	_, err = c.db.Exec("UPDATE movies SET data=?, poster=coalesce(?,poster) WHERE folder=?", string(info), poster, folder)
	return err
}

func (c *catalog) metadataWorker(ctx context.Context) {
	defer close(c.done)
	tried := map[string]bool{}
	var previousKey string
	for {
		select {
		case <-ctx.Done():
			return
		case folder := <-c.enrich:
			key := c.settings.omdbKey()
			if key != previousKey {
				clear(tried)
				previousKey = key
			}
			if key == "" || tried[folder] {
				continue
			}
			tried[folder] = true
			// One background attempt per imported movie per server session.
			// A failed lookup never stops local review or compression.
			_ = c.fetchMetadata(ctx, folder, key)
		}
	}
}

func (s server) refreshMetadata(w http.ResponseWriter, r *http.Request) {
	var in struct{ Folder, Key string }
	if err := json.NewDecoder(http.MaxBytesReader(w, r.Body, 4096)).Decode(&in); err != nil {
		http.Error(w, "invalid movie", 400)
		return
	}
	key := strings.TrimSpace(in.Key)
	if key == "" {
		key = s.preferences().omdbKey()
	}
	if err := s.catalog.fetchMetadata(r.Context(), in.Folder, key); err != nil {
		http.Error(w, err.Error(), 400)
		return
	}
	w.WriteHeader(204)
}

func (s server) cachedPoster(folder string) ([]byte, error) {
	if match := titleIMDb.FindStringSubmatch(folder); match != nil {
		return s.catalog.posterByIMDb(strings.ToLower(match[1]))
	}
	var data []byte
	err := s.catalog.db.QueryRow("SELECT poster FROM movies WHERE folder=?", folder).Scan(&data)
	if err != nil && err != sql.ErrNoRows {
		return nil, err
	}
	return data, nil
}

func (s server) poster(w http.ResponseWriter, r *http.Request) {
	data, err := s.cachedPoster(r.URL.Query().Get("folder"))
	if err != nil || len(data) == 0 {
		http.NotFound(w, r)
		return
	}
	w.Header().Set("Content-Type", http.DetectContentType(data))
	w.Header().Set("X-Content-Type-Options", "nosniff")
	w.Header().Set("Cache-Control", "private, no-cache")
	w.Write(data)
}

var posterIMDb = regexp.MustCompile(`^tt[0-9]{5,12}$`)

func (c *catalog) posterIDs() (map[string]bool, error) {
	rows, err := c.db.Query(`SELECT imdb FROM library_posters
		UNION SELECT imdb FROM library_artwork WHERE kind='poster'
		UNION SELECT json_extract(data,'$.IMDb') FROM movies WHERE length(poster)>0`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	ids := map[string]bool{}
	for rows.Next() {
		var id string
		if err := rows.Scan(&id); err != nil {
			return nil, err
		}
		ids[id] = true
	}
	return ids, rows.Err()
}

func (c *catalog) posterByIMDb(id string) ([]byte, error) {
	data, err := c.savedArtwork(id, "poster")
	if err != nil || len(data) > 0 {
		return data, err
	}
	return c.omdbPosterByIMDb(id)
}

func (c *catalog) omdbPosterByIMDb(id string) ([]byte, error) {
	var data []byte
	err := c.db.QueryRow(`SELECT poster FROM library_posters WHERE imdb=?
		UNION ALL SELECT poster FROM movies WHERE json_extract(data,'$.IMDb')=? AND length(poster)>0
		LIMIT 1`, id, id).Scan(&data)
	if err == sql.ErrNoRows {
		return nil, nil
	}
	return data, err
}

func (s server) libraryPoster(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodPost {
		id, art := r.URL.Query().Get("imdb"), artworkSlot(r.URL.Query().Get("art"))
		if !posterIMDb.MatchString(id) || !validArtworkSlot(art) {
			http.NotFound(w, r)
			return
		}
		var data []byte
		var err error
		if art == "poster" {
			data, err = s.catalog.posterByIMDb(id)
		} else {
			data, err = s.catalog.savedArtwork(id, art)
		}
		if err != nil || len(data) == 0 {
			http.NotFound(w, r)
			return
		}
		w.Header().Set("Cache-Control", "private, no-cache")
		serveLibraryArtwork(w, r, data)
		return
	}
	if err := checkSettingsOrigin.Check(r); err != nil {
		http.Error(w, "Use the panel to fetch a poster", 403)
		return
	}
	var in struct{ IMDb, Kind, Art string }
	if err := json.NewDecoder(http.MaxBytesReader(w, r.Body, 4096)).Decode(&in); err != nil ||
		!posterIMDb.MatchString(in.IMDb) || (in.Kind != "movie" && in.Kind != "series") {
		http.Error(w, "Choose a movie or TV show with an IMDb ID", 400)
		return
	}
	art := artworkSlot(in.Art)
	if !validArtworkSlot(art) {
		http.Error(w, "Choose a poster or a thumb", 400)
		return
	}
	data, err := s.omdbArtwork(r.Context(), in.IMDb, in.Kind)
	if err != nil {
		http.Error(w, err.Error(), 400)
		return
	}
	if art == "thumb" {
		data, err = omdbThumb(r.Context(), data)
		if err != nil {
			http.Error(w, err.Error(), 500)
			return
		}
	}
	if err := s.catalog.saveArtwork(r.Context(), in.IMDb, art, "", data); err != nil {
		http.Error(w, "Could not save the artwork", 500)
		return
	}
	w.WriteHeader(204)
}

func (s server) omdbArtwork(ctx context.Context, imdb, kind string) ([]byte, error) {
	data, err := s.catalog.omdbPosterByIMDb(imdb)
	if err != nil || len(data) > 0 {
		return data, err
	}
	results, err := omdb.Search(ctx, imdb, kind, s.preferences().omdbKey())
	if err != nil {
		return nil, err
	}
	entry := results[0]
	if entry.ImdbID != imdb || entry.Type != kind {
		return nil, fmt.Errorf("OMDb returned a different title")
	}
	if entry.Poster == "" || entry.Poster == "N/A" {
		return nil, fmt.Errorf("OMDb does not have an image for this title")
	}
	data = posterBytes(ctx, entry.Poster)
	if len(data) == 0 {
		return nil, fmt.Errorf("could not download the image from OMDb")
	}
	_, err = s.catalog.db.ExecContext(ctx, `INSERT INTO library_posters(imdb,poster) VALUES(?,?) ON CONFLICT DO NOTHING`, imdb, data)
	return data, err
}

func omdbThumb(ctx context.Context, data []byte) ([]byte, error) {
	ctx, cancel := context.WithTimeout(ctx, 10*time.Second)
	defer cancel()
	cmd := exec.CommandContext(ctx, "ffmpeg", "-v", "error", "-nostdin",
		"-max_pixels", "25000000", "-i", "pipe:0", "-frames:v", "1",
		"-vf", "crop=w='min(iw,ih*16/9)':h='min(ih,iw*9/16)':exact=1,scale=640:360,setsar=1",
		"-c:v", "mjpeg", "-q:v", "3", "-f", "image2pipe", "pipe:1")
	cmd.Stdin = bytes.NewReader(data)
	out, err := cmd.Output()
	if err != nil || imageExtension(out) != ".jpg" {
		return nil, fmt.Errorf("could not crop the OMDb image to a wide thumb")
	}
	return out, nil
}
