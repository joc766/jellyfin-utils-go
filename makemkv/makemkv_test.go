package makemkv

import (
	"os"
	"slices"
	"strings"
	"testing"
)

func TestRecordedProgress(t *testing.T) {
	for action, full := range map[string]string{"info": "full-info-prog-output.txt", "rip": "full-mkv-prog-output.txt", "drives": "drive-info-test.txt"} {
		t.Run(action, func(t *testing.T) {
			path := "testdata/" + action + ".txt"
			if dir := os.Getenv("PYTHON_TESTDATA"); dir != "" {
				path = dir + "/" + full
			}
			f, err := os.Open(path)
			if err != nil {
				t.Fatal(err)
			}
			defer f.Close()
			var last Progress
			n := 0
			err = ScanProgress(f, func(p Progress) { last = p; n++ })
			if err != nil || n < 5 || last.Max != 65536 {
				t.Fatalf("scan %d: %v %+v", n, err, last)
			}
			switch action {
			case "info":
				if len(last.Titles) != 5 || last.Titles[0].Duration != "3:20:37" || last.Disc != "The Brutalist" || last.Titles[0].Size != "41.7 GB" || last.Titles[0].Chapters != "16" {
					t.Fatalf("%+v", last)
				}
			case "drives":
				if len(last.Drives) != 1 || last.Drives[0] == "" || last.DiscLabels[0] != "THE_BRUTALIST" {
					t.Fatalf("%+v", last)
				}
			case "rip":
				if last.Total != last.Max || last.Current != last.Max || last.TotalName != "Saving all titles to MKV files" {
					t.Fatalf("%+v", last)
				}
			}
		})
	}
}

func TestPhaseResets(t *testing.T) {
	var last Progress
	err := ScanProgress(strings.NewReader("PRGT:1,0,\"Open, scan\"\nPRGV:3,4,5\nPRGC:2,0,\"Saving\"\nPRGV:x,1,2\nPRGV:0,0,0\nMSG:no\n"), func(s Progress) { last = s })
	if err != nil || last.TotalName != "Open, scan" || last.Current != 0 || last.Total != 4 || last.Max != 5 {
		t.Fatalf("%+v %v", last, err)
	}
}

func TestCommands(t *testing.T) {
	zero := 0
	for _, tt := range []struct {
		opts         Options
		source, want string
	}{
		{Options{Action: "drives"}, "", "info -r --cache=16 --progress=-stdout disc:9999"},
		{Options{Action: "info", Drive: 1}, "", "info -r --cache=16 --progress=-stdout disc:1"},
		{Options{Action: "rip", Title: &zero}, "dvd", "mkv -r --cache=512 disc:0 0 target --progress=-stdout --messages=-stderr"},
		{Options{Action: "rip"}, "bd", "mkv -r --cache=1024 disc:0 all target --progress=-stdout --messages=-stderr"},
	} {
		args, err := tt.opts.Args(tt.source, "target")
		if err != nil || !slices.Equal(args, strings.Fields(tt.want)) {
			t.Errorf("%v %v", args, err)
		}
	}
}
