package omdb

import (
	"fmt"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
)

func TestSearch(t *testing.T) {
	s := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		q := r.URL.Query()
		if q.Get("apikey") != "local+key" {
			t.Error("key not encoded")
		}
		switch {
		case q.Get("s") == "A & B" && q.Get("type") == "movie":
			fmt.Fprint(w, `{"Response":"True","Search":[{"Title":"A: B/C","Year":"2000","imdbID":"tt0123456","Type":"movie"}]}`)
		case q.Get("i") == "tt1375666":
			fmt.Fprint(w, `{"Title":"Inception","Year":"2010","imdbID":"tt1375666","Type":"movie","Response":"True"}`)
		default:
			http.Error(w, "local+key", 401)
		}
	}))
	defer s.Close()
	for query, want := range map[string]string{"A & B": "A- B-C (2000) [imdbid-tt0123456]", "tt1375666": "Inception (2010) [imdbid-tt1375666]"} {
		got, err := search(t.Context(), query, "movie", "local+key", s.URL)
		if err != nil || len(got) != 1 || got[0].FormatFullTitle() != want {
			t.Fatal(got, err)
		}
	}
	for _, q := range []string{"unknown", "tt1375666"} {
		_, err := search(t.Context(), q, "series", "local+key", s.URL)
		if err == nil || strings.Contains(err.Error(), "local+key") {
			t.Fatal(err)
		}
	}
}

func TestFormatFullTitle(t *testing.T) {
	m := OmdbData{Title: "Example", Year: "2020–2023", Type: "series", ImdbID: "tt0123456"}
	if got := m.FormatFullTitle(); got != "Example (2020–2023) [imdbid-tt0123456]" {
		t.Fatal(got)
	}
}
