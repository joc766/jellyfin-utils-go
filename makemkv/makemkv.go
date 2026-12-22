// Package makemkv handles robot-mode output and command construction.
package makemkv

import (
	"bufio"
	"context"
	"embed"
	"encoding/csv"
	"fmt"
	"io"
	"strconv"
	"strings"
	"time"
)

//go:embed testdata/*.txt
var recordings embed.FS

type Options struct {
	Action string
	Drive  int
	Title  *int // nil means all titles; zero is a valid title.
	Replay bool
}

func (o Options) Args(source, output string) ([]string, error) {
	if o.Drive < 0 || o.Drive > 15 {
		return nil, fmt.Errorf("invalid drive")
	}
	drive := "disc:" + strconv.Itoa(o.Drive)
	switch o.Action {
	case "drives", "info":
		if o.Action == "drives" {
			drive = "disc:9999"
		}
		return []string{"info", "-r", "--cache=16", "--progress=-stdout", drive}, nil
	case "rip":
		cache := "1024"
		if source == "dvd" {
			cache = "512"
		} else if source != "bd" {
			return nil, fmt.Errorf("source must be dvd or bd")
		}
		if output == "" {
			return nil, fmt.Errorf("rip requires a new output directory")
		}
		title := "all"
		if o.Title != nil {
			if *o.Title < 0 {
				return nil, fmt.Errorf("invalid title")
			}
			title = strconv.Itoa(*o.Title)
		}
		return []string{"mkv", "-r", "--cache=" + cache, drive, title, output, "--progress=-stdout", "--messages=-stderr"}, nil
	default:
		return nil, fmt.Errorf("unknown MakeMKV action")
	}
}

type Title struct{ Name, Duration, Size, Chapters string }
type Progress struct {
	TotalName, CurrentName string
	Current, Total, Max    int
	Disc, DiscType         string
	Drives                 map[int]string
	DiscLabels             map[int]string
	Titles                 map[int]Title
	TitleID                *int `json:",omitempty"`
	Position, Count        int
}

func (p *Progress) parse(line string) bool {
	key, data, ok := strings.Cut(line, ":")
	if !ok {
		return false
	}
	switch key {
	case "PRGT", "PRGC", "PRGV", "DRV", "CINFO", "TINFO":
	default:
		return false
	}
	fields, err := csv.NewReader(strings.NewReader(data)).Read()
	if err != nil || len(fields) < 3 {
		return false
	}
	id, err := strconv.Atoi(fields[0])
	code, e := strconv.Atoi(fields[1])
	if err != nil || e != nil || id < 0 || code < 0 {
		return false
	}
	switch key {
	case "PRGT", "PRGC", "PRGV":
		if len(fields) != 3 {
			return false
		}
		switch key {
		case "PRGT":
			p.TotalName, p.Total = fields[2], 0
		case "PRGC":
			p.CurrentName, p.Current = fields[2], 0
		case "PRGV":
			maximum, err := strconv.Atoi(fields[2])
			if err != nil || maximum <= 0 || id > maximum || code > maximum {
				return false
			}
			p.Current, p.Total, p.Max = id, code, maximum
		}
	case "DRV":
		if len(fields) < 6 || fields[4] == "" {
			return false
		}
		p.Drives[id] = strings.TrimSpace(fields[4] + " " + fields[5])
		p.DiscLabels[id] = strings.TrimSpace(fields[5])
	case "CINFO":
		switch id {
		case 1:
			p.DiscType = fields[2]
		case 2:
			p.Disc = fields[2]
		default:
			return false
		}
	case "TINFO":
		if len(fields) < 4 {
			return false
		}
		t := p.Titles[id]
		switch code {
		case 8:
			t.Chapters = fields[3]
		case 9:
			t.Duration = fields[3]
		case 10:
			t.Size = fields[3]
		case 27:
			t.Name = fields[3]
		default:
			return false
		}
		p.Titles[id] = t
	}
	return true
}

func ScanProgress(r io.Reader, emit func(Progress)) error {
	p := Progress{Max: 65536, Drives: map[int]string{}, DiscLabels: map[int]string{}, Titles: map[int]Title{}}
	scanner := bufio.NewScanner(r)
	scanner.Buffer(nil, 1024*1024)
	for scanner.Scan() {
		if p.parse(scanner.Text()) {
			// Publish metadata only at EOF so previous snapshots stay immutable.
			s := p
			s.Drives, s.DiscLabels, s.Titles = nil, nil, nil
			emit(s)
		}
	}
	if err := scanner.Err(); err != nil {
		return err
	}
	emit(p)
	return nil
}

func Replay(ctx context.Context, action string, emit func(Progress)) error {
	f, err := recordings.Open("testdata/" + action + ".txt")
	if err != nil {
		return err
	}
	defer f.Close()
	tick := time.NewTicker(65 * time.Millisecond)
	defer tick.Stop()
	err = ScanProgress(f, func(p Progress) {
		select {
		case <-ctx.Done():
		case <-tick.C:
			emit(p)
		}
	})
	if err != nil {
		return err
	}
	return ctx.Err()
}
