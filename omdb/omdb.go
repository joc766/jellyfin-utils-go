// Package omdb provides tools to derive movie and tv show names from the OMDB API
package omdb

import (
	"encoding/json"
	"fmt"
	"net/http"
	"time"
)

const host = "omdbapi.com"

type OmdbData struct {
	Title  string `json:"Title"`
	Year   string `json:"Year"`
	ImdbID string `json:"imdbID"`
}

func GetTitle(imdbID string, apiKey string) (OmdbData, error) {
	client := &http.Client{
		Timeout: time.Second * 30,
	}
	url := fmt.Sprintf("https://%s?i=%s&apikey=%s", host, imdbID, apiKey)
	resp, err := client.Get(url)
	if err != nil {
		return OmdbData{}, err
	}

	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		return OmdbData{}, fmt.Errorf("request failed, status code: %v", resp.StatusCode)
	}

	var data OmdbData
	decoder := json.NewDecoder(resp.Body)
	if err := decoder.Decode(&data); err != nil {
		return OmdbData{}, err
	}

	return data, nil
}

func (o OmdbData) FormatFullTitle() string {
	return fmt.Sprintf("%s (%s) [imdbid-%s]", o.Title, o.Year, o.ImdbID)
}
