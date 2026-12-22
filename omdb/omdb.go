// Package omdb looks up movie and series metadata for Jellyfin folders.
package omdb

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"regexp"
	"strings"
	"time"
)

var imdbID = regexp.MustCompile(`(?i)^tt[0-9]{5,12}$`)
var unsafe = regexp.MustCompile(`[\\/:*?"<>|\x00-\x1f]`)

type OmdbData struct {
	Title, Year, Type                string
	Runtime, Director, Genre, Poster string
	ImdbID                           string `json:"imdbID"`
}

func (o OmdbData) FormatFullTitle() string {
	title := strings.TrimLeft(strings.TrimSpace(unsafe.ReplaceAllString(o.Title, "-")), ".")
	return fmt.Sprintf("%s (%s) [imdbid-%s]", title, unsafe.ReplaceAllString(o.Year, "-"), o.ImdbID)
}

func GetTitle(id, key string) (OmdbData, error) {
	if !imdbID.MatchString(id) {
		return OmdbData{}, fmt.Errorf("invalid IMDb ID")
	}
	matches, err := Search(context.Background(), id, "", key)
	if err != nil {
		return OmdbData{}, err
	}
	return matches[0], nil
}

func Search(ctx context.Context, query, kind, key string) ([]OmdbData, error) {
	return search(ctx, query, kind, key, "https://www.omdbapi.com/")
}

func search(ctx context.Context, query, kind, key, endpoint string) ([]OmdbData, error) {
	query = strings.TrimSpace(query)
	if query == "" || len(query) > 250 {
		return nil, fmt.Errorf("enter a title or IMDb ID")
	}
	if key == "" {
		return nil, fmt.Errorf("enter an OMDb API key")
	}
	if kind != "" && kind != "movie" && kind != "series" {
		return nil, fmt.Errorf("choose movie or series")
	}
	values := url.Values{"apikey": {key}}
	byID := imdbID.MatchString(query)
	if byID {
		values.Set("i", strings.ToLower(query))
	} else {
		values.Set("s", query)
		if kind != "" {
			values.Set("type", kind)
		}
	}
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, endpoint+"?"+values.Encode(), nil)
	if err != nil {
		return nil, fmt.Errorf("invalid OMDb request")
	}
	client := http.Client{Timeout: 12 * time.Second, CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse }}
	resp, err := client.Do(req)
	// Transport errors can contain the full request URL, including the key.
	if err != nil {
		return nil, fmt.Errorf("could not reach OMDb")
	}
	defer resp.Body.Close()
	var result struct {
		OmdbData
		Search          []OmdbData
		Response, Error string
	}
	err = json.NewDecoder(io.LimitReader(resp.Body, 1<<20)).Decode(&result)
	if resp.StatusCode == 401 || strings.Contains(strings.ToLower(result.Error), "api key") {
		return nil, fmt.Errorf("OMDb rejected the API key")
	}
	if resp.StatusCode != 200 {
		return nil, fmt.Errorf("OMDb returned HTTP %d", resp.StatusCode)
	}
	if err != nil {
		return nil, fmt.Errorf("invalid OMDb response")
	}
	if result.Response == "False" {
		switch result.Error {
		case "Too many results.":
			return nil, fmt.Errorf("too many results; try a more specific title or IMDb ID")
		case "Request limit reached!":
			return nil, fmt.Errorf("OMDb request limit reached")
		default:
			return nil, fmt.Errorf("no match; check the title or IMDb ID")
		}
	}
	if byID {
		result.Search = []OmdbData{result.OmdbData}
	}
	var matches []OmdbData
	for _, m := range result.Search {
		if m.Title != "" && m.Year != "" && imdbID.MatchString(m.ImdbID) && (kind == "" || m.Type == kind) {
			matches = append(matches, m)
		}
	}
	if len(matches) == 0 {
		return nil, fmt.Errorf("no matching title; check the library and IMDb ID")
	}
	return matches, nil
}
