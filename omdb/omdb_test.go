package omdb_test

import (
	"testing"

	"github.com/joc766/jellyfin-utils-go/omdb"
)

const apiKey = "dea1906d"

func TestGetTitle(t *testing.T) {
	tests := []struct {
		name string // description of this test case
		// Named input parameters for target function.
		imdbID  string
		want    omdb.OmdbData
		wantErr bool
	}{
		{
			name:   "Test #1",
			imdbID: "tt1375666",
			want: omdb.OmdbData{
				Title:  "Inception",
				Year:   "2010",
				ImdbID: "tt1375666",
			},
			wantErr: false,
		},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			got, gotErr := omdb.GetTitle(tt.imdbID, apiKey)
			if gotErr != nil {
				if !tt.wantErr {
					t.Errorf("GetTitle() failed: %v", gotErr)
				}
				return
			}
			if tt.wantErr {
				t.Fatal("GetTitle() succeeded unexpectedly")
			}
			if got != tt.want {
				t.Errorf("GetTitle() = %v, want %v", got, tt.want)
			}
		})
	}
}

func TestOmdbData_FormatFullTitle(t *testing.T) {
	tests := []struct {
		name string // description of this test case
		// Named input parameters for receiver constructor.
		imdbID string
		apiKey string
		want   string
	}{
		{
			name:   "Test #1",
			imdbID: "tt1375666",
			apiKey: apiKey,
			want:   "Inception (2010) [imdbid-tt1375666]",
		},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			o, err := omdb.GetTitle(tt.imdbID, tt.apiKey)
			if err != nil {
				t.Fatalf("could not construct receiver type: %v", err)
			}
			got := o.FormatFullTitle()
			if got != tt.want {
				t.Errorf("FormatFullTitle() = %v, want %v", got, tt.want)
			}
		})
	}
}
