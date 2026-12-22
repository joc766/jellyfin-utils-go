package main

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"os"
	"path"
	"path/filepath"
	"strings"
	"time"

	"github.com/joc766/jellyfin-utils-go/ffmpeg"
	"github.com/joc766/jellyfin-utils-go/jobs"
	"github.com/joc766/jellyfin-utils-go/makemkv"
)

type vmafRequest struct {
	Raw, Output, RawRevision, OutputRevision string
	Full                                     bool
}

type vmafResult struct {
	ffmpeg.VMAFTest
	Raw, Output string
	Score       float64
	Frames      int
	Tested      int64
}

func (s server) queueVMAF(w http.ResponseWriter, r *http.Request) {
	if err := checkSettingsOrigin.Check(r); err != nil {
		http.Error(w, "Use the panel to queue a VMAF test", 403)
		return
	}
	var in vmafRequest
	if err := json.NewDecoder(http.MaxBytesReader(w, r.Body, 16384)).Decode(&in); err != nil {
		http.Error(w, "Invalid VMAF request", 400)
		return
	}
	spec, err := s.vmafSpec(in)
	if err != nil {
		http.Error(w, err.Error(), 400)
		return
	}
	ids, err := s.queue.AddBatch([]jobs.Spec{spec})
	if err != nil {
		http.Error(w, err.Error(), 409)
		return
	}
	respondSubmission(w, ids, map[string]int{"ID": ids[0]})
}

func (s server) vmafSpec(in vmafRequest) (jobs.Spec, error) {
	var spec jobs.Spec
	if !validLibraryPath(in.Raw, 4) || !validLibraryPath(in.Output, 4) || !strings.HasPrefix(in.Raw, "raw/") || !strings.HasPrefix(in.Output, "compressed/") {
		return spec, fmt.Errorf("choose local raw and compressed videos")
	}
	a, b := strings.Split(in.Raw, "/"), strings.Split(in.Output, "/")
	if a[1] != b[1] || !sameTitle(a[2], b[2]) || numberedPath.MatchString(in.Raw) {
		return spec, fmt.Errorf("choose an organized reference from the same title")
	}
	raw, err := s.input(in.Raw)
	if err != nil {
		return spec, err
	}
	output, err := s.input(in.Output)
	if err != nil {
		return spec, err
	}
	rawStamp, err := s.localCopyEntry(in.Raw)
	if err != nil {
		return spec, err
	}
	outputStamp, err := s.localCopyEntry(in.Output)
	if err != nil {
		return spec, err
	}
	for name, rev := range map[string]string{in.Raw: in.RawRevision, in.Output: in.OutputRevision} {
		if current, size, err := s.fileVersion(name); err != nil || size <= 0 || rev != current {
			return spec, fmt.Errorf("file changed; refresh the title before testing")
		}
	}
	details, err := s.localDetails(in.Output, in.OutputRevision)
	if err != nil {
		return spec, err
	}
	if opt := details.Encoding; opt != nil && (opt.Source == "dvd" || opt.DetectCrop || opt.Deinterlace == "ivtc") {
		return spec, fmt.Errorf("VMAF requires an uncropped Blu-ray encode with matching cadence")
	}
	if a[1] == "tv" {
		ref := inferTag("tv", a[2], strings.Join(a[3:], "/"))
		dist := inferTag("tv", b[2], strings.Join(b[3:], "/"))
		if ref.Role == "episode" && dist.Role == "episode" && ref.Label != dist.Label {
			return spec, fmt.Errorf("choose a raw reference for %s", dist.Label)
		}
		if details.Encoding != nil {
			links, err := s.rawRecords(strings.Join(a[:3], "/"))
			if err != nil {
				return spec, err
			}
			for _, link := range links {
				if link.Output == in.Output && (link.Path != in.Raw || link.Revision != in.RawRevision) {
					return spec, fmt.Errorf("the raw file does not match the recorded encode reference")
				}
			}
		}
	}
	if folder := folderFor(in.Raw); folder != "" {
		m, err := s.catalog.load(folder)
		if err != nil {
			return spec, err
		}
		if f := m.Files[in.Raw]; f != nil && f.Source == "dvd" {
			return spec, fmt.Errorf("DVD references are not supported")
		}
		for _, f := range m.Files {
			if f.Output == in.Output && f.Options != nil && f.EncodedTo == in.OutputRevision && (f.Raw != in.Raw || f.EncodedFrom != in.RawRevision) {
				return spec, fmt.Errorf("the raw file does not match the recorded encode reference")
			}
		}
	}
	mode := "sample"
	if in.Full {
		mode = "full title"
	}
	spec = jobs.Spec{
		Label: "VMAF · " + mode + " · " + in.Output, Input: raw, Targets: []string{output},
		Media: &jobs.Media{Kind: "vmaf", Input: in.Raw, Output: in.Output, Folder: folderFor(in.Output), BrowsePath: strings.Join(b[:3], "/")},
	}
	unchanged := func() bool {
		current, e := s.localCopyEntry(in.Raw)
		encoded, e2 := s.localCopyEntry(in.Output)
		return e == nil && e2 == nil && current == rawStamp && encoded == outputStamp
	}
	spec.Run = func(ctx context.Context, emit func(ffmpeg.ProgressState, *makemkv.Progress)) error {
		if !unchanged() {
			return fmt.Errorf("files changed while waiting for VMAF")
		}
		ref, err := ffmpeg.Probe(ctx, raw)
		if err != nil {
			return err
		}
		dist, err := ffmpeg.Probe(ctx, output)
		if err != nil {
			return err
		}
		test, err := ffmpeg.PlanVMAF(ref, dist, in.Full)
		if err != nil {
			return err
		}
		dir, err := os.MkdirTemp("", "media-vmaf-*")
		if err != nil {
			return err
		}
		defer os.RemoveAll(dir)
		err = jobs.ExecuteIn(ctx, dir, "ffmpeg", test.Args(raw, output), func(stdout io.Reader) error {
			return ffmpeg.ScanProgress(stdout, test.Duration, func(p ffmpeg.ProgressState) {
				p.Percent = min(99.9, p.Percent)
				emit(p, nil)
			})
		})
		if err != nil {
			return err
		}
		file, err := os.Open(filepath.Join(dir, ffmpeg.VMAFLog))
		if err != nil {
			return err
		}
		defer file.Close()
		mean, frames, err := test.Mean(file)
		if err != nil {
			return err
		}
		if !unchanged() {
			return fmt.Errorf("files changed during VMAF; score discarded")
		}
		result := vmafResult{test, in.Raw, in.Output, mean, frames, time.Now().UnixMilli()}
		data, err := json.Marshal(result)
		if err != nil {
			return err
		}
		_, err = s.catalog.db.ExecContext(ctx, `INSERT OR REPLACE INTO vmaf_scores
			(output,full,raw,raw_stamp,output_stamp,result) VALUES(?,?,?,?,?,?)`,
			in.Output, test.Full, in.Raw, rawStamp.Revision, outputStamp.Revision, string(data))
		return err
	}
	return spec, nil
}

// Keep full and sample results separate. Prefer full for compact summaries.
func (s server) vmafScores(root string) (map[string][]vmafResult, error) {
	rows, err := s.catalog.db.Query(`SELECT output,raw,raw_stamp,output_stamp,result FROM vmaf_scores
		WHERE instr(output,?)=1 ORDER BY output,full DESC`, root+"/")
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	result := map[string][]vmafResult{}
	for rows.Next() {
		var output, raw, rawStamp, outputStamp string
		var data []byte
		if err := rows.Scan(&output, &raw, &rawStamp, &outputStamp, &data); err != nil {
			return nil, err
		}
		if f, e := s.localCopyEntry(raw); e != nil || f.Revision != rawStamp {
			continue
		}
		if f, e := s.localCopyEntry(output); e != nil || f.Revision != outputStamp {
			continue
		}
		var score vmafResult
		if err := json.Unmarshal(data, &score); err != nil {
			return nil, err
		}
		result[output] = append(result[output], score)
	}
	return result, rows.Err()
}

func (s server) titleScores(kind string) (map[string][]vmafResult, error) {
	root := path.Join("compressed", kind)
	scores, err := s.vmafScores(root)
	if err != nil {
		return nil, err
	}
	byFolder := map[string][]vmafResult{}
	for output, list := range scores {
		folder, _, _ := strings.Cut(strings.TrimPrefix(output, root+"/"), "/")
		byFolder[folder] = append(byFolder[folder], list[0])
	}
	return byFolder, nil
}
