package ffmpeg

import (
	"encoding/csv"
	"fmt"
	"io"
	"math"
	"slices"
	"strconv"
)

const VMAFLog = "scores.csv"

type VMAFTest struct {
	Model, Rate     string
	Width, Height   int
	Start, Duration float64
	Full            bool
}

// Match the Blu-ray script's time window and pixel format. Preserve the
// source cadence and score at the raw resolution, including for downscales.
func PlanVMAF(raw, encoded Media, full bool) (VMAFTest, error) {
	var test VMAFTest
	a, b := raw.Video, encoded.Video
	if !(a.Height == 720 && a.Width == 1280 || a.Height == 1080 && a.Width == 1920) {
		return test, fmt.Errorf("VMAF requires a 720p or 1080p Blu-ray reference")
	}
	for _, v := range []Stream{a, b} {
		if v.FieldOrder != "progressive" || v.SAR != "1:1" || v.Transfer == "smpte2084" || v.Transfer == "arib-std-b67" {
			return test, fmt.Errorf("VMAF requires progressive SDR video with square pixels")
		}
	}
	fps := ratio(a.Rate, "/")
	if fps < 23 || fps > 61 || math.Abs(fps-ratio(b.Rate, "/")) > 0.001 {
		return test, fmt.Errorf("cannot align video frame rates for VMAF")
	}
	if b.Height <= 0 || b.Width <= 0 || math.Abs(float64(a.Width)*float64(b.Height)/float64(a.Height)-float64(b.Width)) > 1 {
		return test, fmt.Errorf("different framing or crop; cannot compare these videos")
	}
	if min(raw.Duration, encoded.Duration) < 1 || math.Abs(raw.Duration-encoded.Duration) > 0.5 {
		return test, fmt.Errorf("cannot align title durations for VMAF")
	}
	test = VMAFTest{Model: "vmaf_v0.6.1", Rate: a.Rate, Width: a.Width, Height: a.Height, Duration: min(raw.Duration, encoded.Duration), Full: full}
	if !full {
		if test.Duration <= 120 {
			test.Full = true
		} else {
			test.Start = 600
			if test.Duration < 720 {
				test.Start = math.Floor((test.Duration - 120) / 2)
			}
			test.Duration = 120
		}
	}
	return test, nil
}

func (t VMAFTest) Args(raw, encoded string) []string {
	args := []string{"-nostdin", "-v", "error", "-xerror", "-progress", "pipe:1", "-nostats"}
	for _, input := range []string{encoded, raw} {
		if !t.Full {
			args = append(args, "-ss", strconv.Itoa(int(t.Start)))
		}
		args = append(args, "-protocol_whitelist", "file", "-i", input)
	}
	normalize := "setpts=PTS-STARTPTS,fps=" + t.Rate + ",format=yuv420p"
	if !t.Full {
		// Trim before rebasing timestamps, as in the original script. Input
		// -t can extend the last frame to the endpoint at fractional rates.
		normalize = fmt.Sprintf("trim=start=0:end=%.0f,", t.Duration) + normalize
	}
	graph := fmt.Sprintf("[0:v:0]%s,scale=%d:%d:flags=bicubic[dist];[1:v:0]%s[ref];"+
		"[dist][ref]libvmaf=model=version=%s:n_threads=4:shortest=1:repeatlast=0:log_fmt=csv:log_path=%s[score]",
		normalize, t.Width, t.Height, normalize, t.Model, VMAFLog)
	return append(args, "-filter_complex", graph, "-map", "[score]", "-an", "-sn", "-f", "null", "-")
}

// Read one frame at a time; a full film can have hundreds of thousands.
func (t VMAFTest) Mean(r io.Reader) (float64, int, error) {
	reader := csv.NewReader(r)
	reader.ReuseRecord = true
	header, err := reader.Read()
	index := slices.Index(header, "vmaf")
	if err != nil || index < 1 {
		return 0, 0, fmt.Errorf("missing VMAF score column")
	}
	var total float64
	n := 0
	for {
		record, err := reader.Read()
		if err == io.EOF {
			break
		}
		if err != nil || record[0] != strconv.Itoa(n) {
			return 0, 0, fmt.Errorf("incomplete VMAF report at frame %d", n)
		}
		value, err := strconv.ParseFloat(record[index], 64)
		if err != nil || math.IsNaN(value) || value < 0 || value > 100 {
			return 0, 0, fmt.Errorf("invalid VMAF score at frame %d", n)
		}
		total += value
		n++
	}
	fps := ratio(t.Rate, "/")
	// Container duration includes audio padding; sample windows are exact.
	tolerance := 2.0
	if t.Full {
		tolerance = math.Ceil(fps * 0.5)
	}
	if n == 0 || math.Abs(float64(n)-t.Duration*fps) > tolerance {
		return 0, 0, fmt.Errorf("VMAF frame count does not match the requested interval (%d frames)", n)
	}
	return total / float64(n), n, nil
}
