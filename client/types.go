package client

import (
	"github.com/joc766/jellyfin-utils-go/jobs"
	"github.com/joc766/jellyfin-utils-go/makemkv"
)

// Submission is returned for every queue-producing v1 operation.
type Submission struct {
	JobIDs []int `json:"jobIds"`
}

// ScanResult counts videos by file revision. Failures are keyed by library path.
type ScanResult struct {
	Found    int               `json:"found"`
	Cached   int               `json:"cached"`
	Probed   int               `json:"probed"`
	Failures map[string]string `json:"failures"`
}

type Plan struct {
	Label      string            `json:"label"`
	Command    []string          `json:"command"`
	Commands   [][]string        `json:"commands,omitempty"`
	Targets    []string          `json:"targets,omitempty"`
	Existing   []string          `json:"existing,omitempty"`
	Incomplete []string          `json:"incomplete,omitempty"`
	Revisions  map[string]string `json:"revisions,omitempty"`
}

type Job struct {
	ID                     int               `json:"id"`
	Label                  string            `json:"label"`
	Status                 string            `json:"status"`
	Finished               bool              `json:"finished"`
	Failed                 bool              `json:"failed"`
	Error                  string            `json:"error,omitempty"`
	Percent                float64           `json:"percent"`
	PositionSeconds        float64           `json:"positionSeconds,omitempty"`
	DurationSeconds        float64           `json:"durationSeconds,omitempty"`
	ElapsedSeconds         float64           `json:"elapsedSeconds"`
	RemainingSeconds       float64           `json:"remainingSeconds,omitempty"`
	QueuedAt               int64             `json:"queuedAt"`
	EndedAt                int64             `json:"endedAt,omitempty"`
	Bytes                  int64             `json:"bytes,omitempty"`
	Speed                  string            `json:"speed,omitempty"`
	EncodePass             int               `json:"encodePass,omitempty"`
	TransferBytesPerSecond float64           `json:"transferBytesPerSecond,omitempty"`
	TransferTotalBytes     int64             `json:"transferTotalBytes,omitempty"`
	TransferPhase          string            `json:"transferPhase,omitempty"`
	CanPause               bool              `json:"canPause"`
	CleaningUp             bool              `json:"cleaningUp,omitempty"`
	Media                  *jobs.Media       `json:"media,omitempty"`
	MakeMKV                *makemkv.Progress `json:"makeMKV,omitempty"`
}

type JobPage struct {
	Jobs         []Job `json:"jobs"`
	NextBeforeID int   `json:"nextBeforeId,omitempty"`
}
