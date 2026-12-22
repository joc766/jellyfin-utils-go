package ffmpeg

import (
	"fmt"
	"strings"
	"testing"
)

func TestPlanVMAF(t *testing.T) {
	raw := Media{Video: Stream{Width: 1920, Height: 1080, FieldOrder: "progressive", SAR: "1:1", Rate: "24000/1001"}, Duration: 7300}
	for _, tc := range []struct {
		length          float64
		full            bool
		start, duration float64
	}{
		{7300, false, 600, 120}, {720, false, 600, 120}, {400, false, 140, 120},
		{90, false, 0, 90}, {7300, true, 0, 7300},
	} {
		source := raw
		source.Duration = tc.length
		plan, err := PlanVMAF(source, source, tc.full)
		if err != nil || plan.Start != tc.start || plan.Duration != tc.duration || plan.Full != (tc.duration == tc.length) {
			t.Fatalf("case %+v: %+v %v", tc, plan, err)
		}
		args := strings.Join(plan.Args("original.mkv", "encoded.mp4"), " ")
		if strings.Index(args, "encoded.mp4") > strings.Index(args, "original.mkv") ||
			strings.Contains(args, "-ss ") == plan.Full || !strings.Contains(args, "[dist][ref]libvmaf=") {
			t.Fatal(args)
		}
	}
	for name, change := range map[string]func(*Media){
		"interlaced": func(m *Media) { m.Video.FieldOrder = "tt" },
		"anamorphic": func(m *Media) { m.Video.SAR = "32:27" },
		"cadence":    func(m *Media) { m.Video.Rate = "24/1" },
		"crop":       func(m *Media) { m.Video.Height = 800 },
		"HDR":        func(m *Media) { m.Video.Transfer = "smpte2084" },
		"edit":       func(m *Media) { m.Duration-- },
	} {
		dist := raw
		change(&dist)
		if _, err := PlanVMAF(raw, dist, false); err == nil {
			t.Errorf("accepted %s", name)
		}
	}
	dvd := raw
	dvd.Video.Width, dvd.Video.Height = 720, 480
	if _, err := PlanVMAF(dvd, dvd, false); err == nil {
		t.Fatal("accepted DVD")
	}
}

func TestVMAFReport(t *testing.T) {
	plan := VMAFTest{Rate: "24/1", Duration: 1}
	report := "Frame,other,vmaf,\n"
	for i := 0; i < 24; i++ {
		report += fmt.Sprintf("%d,1,%d,\n", i, i+70)
	}
	avg, n, err := plan.Mean(strings.NewReader(report))
	if avg != 81.5 || n != 24 || err != nil {
		t.Fatal(avg, n, err)
	}
	for _, bad := range []string{"", "Frame,vmaf\n0,99\n", strings.Replace(report, "70", "NaN", 1),
		strings.Replace(report, "0,1,70", "1,1,70", 1), report + "24,1\n"} {
		if _, _, err := plan.Mean(strings.NewReader(bad)); err == nil {
			t.Fatal("accepted invalid report")
		}
	}
}
