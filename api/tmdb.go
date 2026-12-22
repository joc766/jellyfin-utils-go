package main

import (
	"context"
	"database/sql"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"time"
)

var tmdbImagePath = regexp.MustCompile(`^/[A-Za-z0-9_-]{1,100}\.(jpg|jpeg|png|webp)$`)
var tmdbV3Key = regexp.MustCompile(`^[A-Fa-f0-9]{32}$`)

var tmdbHTTP = &http.Client{Timeout: 8 * time.Second, CheckRedirect: func(*http.Request, []*http.Request) error {
	return http.ErrUseLastResponse
}}

type tmdbArtwork struct {
	Path          string `json:"file_path"`
	Width, Height int
	Votes         int    `json:"vote_count"`
	Language      string `json:"iso_639_1"`
}

func tmdbJSON(ctx context.Context, endpoint, key string, values url.Values, result any) error {
	if key == "" {
		return fmt.Errorf("Add your TMDb credential in Settings to browse artwork")
	}
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, "https://api.themoviedb.org/3/"+endpoint, nil)
	if err != nil {
		return fmt.Errorf("Invalid TMDb request")
	}
	if tmdbV3Key.MatchString(key) {
		values.Set("api_key", key)
	} else {
		req.Header.Set("Authorization", "Bearer "+key)
	}
	req.URL.RawQuery = values.Encode()
	resp, err := tmdbHTTP.Do(req)
	if err != nil {
		return fmt.Errorf("Could not reach TMDb")
	}
	defer resp.Body.Close()
	if resp.StatusCode == http.StatusUnauthorized || resp.StatusCode == http.StatusForbidden {
		return fmt.Errorf("TMDb rejected the credential; check Settings")
	}
	if resp.StatusCode != http.StatusOK {
		return fmt.Errorf("TMDb returned HTTP %d", resp.StatusCode)
	}
	if err := json.NewDecoder(io.LimitReader(resp.Body, 2<<20)).Decode(result); err != nil {
		return fmt.Errorf("Invalid response from TMDb")
	}
	return nil
}

func tmdbImages(ctx context.Context, imdb, kind, art, key string) ([]tmdbArtwork, error) {
	type match struct{ ID int }
	var find struct {
		Movies []match `json:"movie_results"`
		TV     []match `json:"tv_results"`
	}
	if err := tmdbJSON(ctx, "find/"+imdb, key, url.Values{"external_source": {"imdb_id"}}, &find); err != nil {
		return nil, err
	}
	results := find.Movies
	if kind == "tv" {
		results = find.TV
	}
	if len(results) == 0 || results[0].ID <= 0 {
		return nil, fmt.Errorf("TMDb has no match for this IMDb ID")
	}
	var images struct{ Backdrops, Posters []tmdbArtwork }
	if err := tmdbJSON(ctx, kind+"/"+strconv.Itoa(results[0].ID)+"/images", key, url.Values{}, &images); err != nil {
		return nil, err
	}
	available := images.Backdrops
	if art == "poster" {
		available = images.Posters
	}
	out := make([]tmdbArtwork, 0, len(available))
	for _, image := range available {
		if tmdbImagePath.MatchString(image.Path) {
			out = append(out, image)
		}
	}
	slices.SortStableFunc(out, func(a, b tmdbArtwork) int { return b.Votes - a.Votes })
	return out, nil
}

func tmdbImage(ctx context.Context, size, name string) ([]byte, error) {
	if !tmdbImagePath.MatchString(name) {
		return nil, fmt.Errorf("Invalid TMDb image path")
	}
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, "https://image.tmdb.org/t/p/"+size+name, nil)
	if err != nil {
		return nil, err
	}
	resp, err := tmdbHTTP.Do(req)
	if err != nil {
		return nil, fmt.Errorf("Could not reach TMDb artwork")
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		return nil, fmt.Errorf("TMDb artwork returned HTTP %d", resp.StatusCode)
	}
	const limit = 4 << 20
	data, err := io.ReadAll(io.LimitReader(resp.Body, limit+1))
	if err != nil || len(data) > limit {
		return nil, fmt.Errorf("Could not read TMDb artwork")
	}
	switch http.DetectContentType(data) {
	case "image/jpeg", "image/png", "image/webp":
		return data, nil
	}
	return nil, fmt.Errorf("TMDb did not return a supported image")
}

func (s server) tmdbGallery(w http.ResponseWriter, r *http.Request) {
	imdb, kind := r.URL.Query().Get("imdb"), r.URL.Query().Get("kind")
	art := r.URL.Query().Get("art")
	if !posterIMDb.MatchString(imdb) || (kind != "movie" && kind != "tv") || !validArtworkSlot(art) {
		http.Error(w, "Choose a title with an IMDb ID", 400)
		return
	}
	var selection struct{ Path string }
	if r.Method == http.MethodPost {
		if err := checkSettingsOrigin.Check(r); err != nil {
			http.Error(w, "Use the panel to choose artwork", 403)
			return
		}
		if err := json.NewDecoder(http.MaxBytesReader(w, r.Body, 4096)).Decode(&selection); err != nil || !tmdbImagePath.MatchString(selection.Path) {
			http.Error(w, "Choose an image from the gallery", 400)
			return
		}
	}
	ctx, cancel := context.WithTimeout(r.Context(), 22*time.Second)
	defer cancel()
	images, err := tmdbImages(ctx, imdb, kind, art, s.preferences().tmdbKey())
	if err != nil {
		http.Error(w, err.Error(), 400)
		return
	}
	if r.Method != http.MethodPost {
		respond(w, images)
		return
	}
	if !slices.ContainsFunc(images, func(image tmdbArtwork) bool { return image.Path == selection.Path }) {
		http.Error(w, "That image does not belong to this title", 400)
		return
	}
	data, err := tmdbImage(ctx, "w780", selection.Path)
	if err != nil {
		http.Error(w, err.Error(), 502)
		return
	}
	if err := s.catalog.saveArtwork(ctx, imdb, art, selection.Path, data); err != nil {
		http.Error(w, "Could not save the artwork", 500)
		return
	}
	w.WriteHeader(204)
}

func (s server) tmdbThumbnail(w http.ResponseWriter, r *http.Request) {
	if s.preferences().tmdbKey() == "" {
		http.NotFound(w, r)
		return
	}
	size := "w300"
	if r.URL.Query().Get("art") == "poster" {
		size = "w342"
	}
	data, err := tmdbImage(r.Context(), size, r.URL.Query().Get("path"))
	if err != nil {
		http.NotFound(w, r)
		return
	}
	serveLibraryArtwork(w, r, data)
}

func (s server) tmdbSelection(w http.ResponseWriter, r *http.Request) {
	imdb := r.URL.Query().Get("imdb")
	if !posterIMDb.MatchString(imdb) {
		http.NotFound(w, r)
		return
	}
	var poster, thumb string
	var hasPoster, hasThumb bool
	err := s.catalog.db.QueryRow(`SELECT
		coalesce((SELECT image_path FROM library_artwork WHERE imdb=?1 AND kind='poster'),''),
		coalesce((SELECT image_path FROM library_artwork WHERE imdb=?1 AND kind='thumb'),''),
		EXISTS(SELECT 1 FROM library_artwork WHERE imdb=?1 AND kind='poster'
			UNION ALL SELECT 1 FROM library_posters WHERE imdb=?1
			UNION ALL SELECT 1 FROM movies WHERE json_extract(data,'$.IMDb')=?1 AND length(poster)>0),
		EXISTS(SELECT 1 FROM library_artwork WHERE imdb=?1 AND kind='thumb')`,
		imdb).Scan(&poster, &thumb, &hasPoster, &hasThumb)
	if err != nil {
		http.Error(w, "Could not read the saved artwork", 500)
		return
	}
	w.Header().Set("Cache-Control", "no-store")
	respond(w, map[string]any{"Poster": poster, "Thumb": thumb, "HasPoster": hasPoster, "HasThumb": hasThumb})
}

func (s server) tmdbSavedArtwork(w http.ResponseWriter, r *http.Request) {
	imdb := r.URL.Query().Get("imdb")
	if !posterIMDb.MatchString(imdb) {
		http.NotFound(w, r)
		return
	}
	var data []byte
	if err := s.catalog.db.QueryRow("SELECT image FROM library_artwork WHERE imdb=? AND kind=? AND image_path=?",
		imdb, r.URL.Query().Get("art"), r.URL.Query().Get("path")).Scan(&data); err != nil {
		http.NotFound(w, r)
		return
	}
	serveLibraryArtwork(w, r, data)
}

func (s server) cachedBackdrop(folder string) ([]byte, error) {
	match := titleIMDb.FindStringSubmatch(folder)
	if match == nil {
		return nil, nil
	}
	return s.catalog.savedArtwork(strings.ToLower(match[1]), "backdrop")
}

func validArtworkSlot(art string) bool {
	return art == "poster" || art == "thumb"
}

func artworkSlot(art string) string {
	if art == "" {
		return "poster"
	}
	return art
}

func (c *catalog) saveArtwork(ctx context.Context, imdb, art, imagePath string, data []byte) error {
	_, err := c.db.ExecContext(ctx, `INSERT INTO library_artwork(imdb,kind,image_path,image) VALUES(?,?,?,?)
		ON CONFLICT(imdb,kind) DO UPDATE SET image_path=excluded.image_path,image=excluded.image`, imdb, art, imagePath, data)
	return err
}

func (c *catalog) savedArtwork(imdb, art string) ([]byte, error) {
	var data []byte
	err := c.db.QueryRow("SELECT image FROM library_artwork WHERE imdb=? AND kind=?", imdb, art).Scan(&data)
	if err == sql.ErrNoRows {
		return nil, nil
	}
	return data, err
}

func (c *catalog) selectedPosters() (map[string]string, error) {
	rows, err := c.db.Query("SELECT imdb,image_path FROM library_artwork WHERE kind='poster'")
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	result := map[string]string{}
	for rows.Next() {
		var id, image string
		if err := rows.Scan(&id, &image); err != nil {
			return nil, err
		}
		result[id] = image
	}
	return result, rows.Err()
}
