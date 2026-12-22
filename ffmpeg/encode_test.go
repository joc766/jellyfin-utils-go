package ffmpeg

import (
	"slices"
	"strings"
	"testing"
)

func TestSelectedAudioValidation(t *testing.T) {
	media := Media{Audio: []Stream{{Channels: 2}, {Channels: 6}}}
	for _, tracks := range [][]int{nil, {0, 0}, {2}, {-1}} {
		if _, err := (Options{Source: "bd", Audio: "selected", Tracks: tracks}).Args("in.mkv", "out.mp4", media, ""); err == nil {
			t.Fatalf("accepted invalid track selection %v", tracks)
		}
	}
}

func TestTwoPassCommands(t *testing.T) {
	m := Media{Video: Stream{Width: 1920, Height: 1080, Rate: "24000/1001", SAR: "1:1", FieldOrder: "progressive"}, Audio: []Stream{{Channels: 2}, {Channels: 6}}}
	o := Options{Source: "bd", RateControl: "two-pass", VideoKbps: 10250, Preset: "slow", Tune: "film", Height: 720, Level41: true, Audio: "copy", Track: 1}
	passes, err := o.EncodePasses("source.mkv", "video.mp4", m, "crop=1920:800:0:140")
	if err != nil || len(passes) != 2 {
		t.Fatalf("passes: %v, %v", passes, err)
	}
	first, second := passes[0], passes[1]
	i := slices.Index(first, "-pass")
	if i < 0 || i != slices.Index(second, "-pass") || !slices.Equal(first[:i], second[:i]) {
		t.Fatal(passes)
	}
	if !slices.Equal(first[i:], []string{"-pass", "1", "-an", "-f", "null", "-"}) || second[i+1] != "2" {
		t.Fatal(passes)
	}
	for _, arg := range []string{"-b:v", "10250k", "-passlogfile", "x264", "-level:v", "slow", "film", "crop=1920:800:0:140,scale=round(720*dar/2)*2:720:flags=lanczos,setsar=1"} {
		if !slices.Contains(first[:i], arg) {
			t.Errorf("missing %q in %v", arg, first)
		}
	}
	for _, arg := range []string{"0:a:1", "-c:a:0", "copy", "video.mp4", "+faststart"} {
		if slices.Contains(first, arg) || !slices.Contains(second, arg) {
			t.Errorf("expected %q only in pass 2: %v", arg, passes)
		}
	}
	if slices.Contains(first, "-crf") || slices.Contains(second, "-crf") {
		t.Fatal(passes)
	}
	crf := 19
	for _, opt := range []Options{
		{RateControl: "two-pass"}, {RateControl: "two-pass", VideoKbps: 99},
		{RateControl: "two-pass", VideoKbps: 100001}, {RateControl: "two-pass", VideoKbps: 50001, Level41: true},
		{RateControl: "two-pass", VideoKbps: 10000, CRF: &crf}, {RateControl: "crf", VideoKbps: 10000},
		{RateControl: "unknown"}, {VideoKbps: 10000},
	} {
		opt.Source = "bd"
		if _, err := opt.EncodePasses("in", "out", m, ""); err == nil {
			t.Errorf("accepted %+v", opt)
		}
	}
}

func TestProfiles(t *testing.T) {
	m := Media{Video: Stream{FieldOrder: "tt"}, Audio: []Stream{{Channels: 6}}}
	dvd, err := (Options{Source: "dvd"}).Args("in.mkv", "out.mp4", m, "crop=720:460:0:10")
	if err != nil {
		t.Fatal(err)
	}
	for _, v := range []string{"20", "slow", "libx264", "high", "yuv420p", "+genpts", "make_zero", "yadif=send_frame:auto:all,crop=720:460:0:10,scale=round(ih*dar/2)*2:ih:flags=lanczos,setsar=1", "512k"} {
		if !slices.Contains(dvd, v) {
			t.Errorf("missing %q in %v", v, dvd)
		}
	}
	m.Video.FieldOrder = "progressive"
	bd, err := (Options{Source: "bd", Tune: "animation", Height: 720, Audio: "copy"}).Args("in.mkv", "out.mp4", m, "")
	if err != nil {
		t.Fatal(err)
	}
	for _, v := range []string{"18", "animation", "copy", "scale=round(720*dar/2)*2:720:flags=lanczos,setsar=1"} {
		if !slices.Contains(bd, v) {
			t.Errorf("missing %q in %v", v, bd)
		}
	}
}

func TestSquarePixelFilters(t *testing.T) {
	for _, tc := range []struct {
		name, sar, crop string
		height          int
		want            string
	}{
		{name: "native", sar: "1:1"},
		{name: "explicit native", sar: "1:1", height: 1080},
		{name: "crop only", sar: "1:1", crop: "crop=1920:800:0:140", height: 800, want: "crop=1920:800:0:140"},
		{name: "resize", sar: "1:1", height: 720, want: "scale=round(720*dar/2)*2:720:flags=lanczos,setsar=1"},
		{name: "anamorphic", sar: "4:3", want: "scale=round(ih*dar/2)*2:ih:flags=lanczos,setsar=1"},
		{name: "unknown SAR", want: "scale=round(ih*dar/2)*2:ih:flags=lanczos,setsar=1"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			m := Media{Video: Stream{Width: 1920, Height: 1080, FieldOrder: "progressive", SAR: tc.sar}}
			args, err := (Options{Source: "bd", Height: tc.height}).Args("in.mkv", "out.mp4", m, tc.crop)
			if err != nil {
				t.Fatal(err)
			}
			i := slices.Index(args, "-vf")
			if tc.want == "" && i != -1 || tc.want != "" && (i == -1 || args[i+1] != tc.want) {
				t.Fatalf("wanted filter %q, got %v", tc.want, args)
			}
		})
	}
}

func TestLevel41(t *testing.T) {
	v := Stream{Width: 1920, Height: 1080, Rate: "60000/1001", SAR: "1:1"}
	if checkLevel41(v, 0, "") == nil {
		t.Fatal("accepted 1080p60")
	}
	if err := checkLevel41(v, 720, "crop=1920:1080:0:0"); err != nil {
		t.Fatal(err)
	}
	v.Rate = "24000/1001"
	if err := checkLevel41(v, 0, ""); err != nil {
		t.Fatal(err)
	}
}

func TestInvalidOptions(t *testing.T) {
	crf := 52
	for _, opts := range []Options{{}, {Source: "dvd", Preset: "test"}, {Source: "dvd", Tune: "film -y"}, {Source: "bd", Height: 721}, {Source: "dvd", CRF: &crf}, {Source: "dvd", Deinterlace: "maybe"}, {Source: "bd", Audio: "copy"}} {
		if _, err := opts.Args("in", "out", Media{}, ""); err == nil {
			t.Errorf("accepted %+v", opts)
		}
	}
}

func TestProgressWithoutDuration(t *testing.T) {
	var got ProgressState
	err := ScanProgress(strings.NewReader("out_time_us=6229333\nspeed=12x\ntotal_size=524456\nprogress=end\n"), 0, func(s ProgressState) { got = s })
	if err != nil || got.Finished || got.Percent != 0 || got.Speed != "12.0" || got.TotalSize != 524456 || got.OutTimeSeconds != 6.229333 {
		t.Fatalf("%+v, %v", got, err)
	}
}
