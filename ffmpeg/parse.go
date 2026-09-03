// Package ffmpeg defines utilities to invoke and parse progress from ffmpeg
package ffmpeg

import (
	"bufio"
	"context"
	"fmt"
	"io"
	"log"
	"regexp"
	"strconv"
	"strings"
)

type ProgressState struct {
	Finished       bool
	OutTime        int
	OutTimeSeconds float64
	TotalSize      int64
	Speed          string
}

type OutTimeDetails struct {
	OutTime        int
	OutTimeSeconds float64
}

type SpeedDetails struct {
	Speed string
}

type SizeDetails struct {
	TotalSize int64
}

type FinishedDetails struct {
	Finished bool
}

type ParseFunc func([]string) (any, error)

type patternMatcher struct {
	name  string
	re    *regexp.Regexp
	parse ParseFunc
}

func parseOutTime(groups []string) (any, error) {
	outTime, err := strconv.Atoi(groups[1])
	if err != nil {
		return nil, fmt.Errorf("error parsing outTime: %v", err)
	}
	return OutTimeDetails{OutTime: outTime}, err
}

func parseSpeed(groups []string) (any, error) {
	formattedSpeed, err := formatSigDigits(groups[1], 3)
	if err != nil {
		return nil, fmt.Errorf("error formatting significant digits of speed: %v", err)
	}
	return SpeedDetails{Speed: formattedSpeed}, nil
}

func parseSize(groups []string) (any, error) {
	size, err := strconv.ParseInt(groups[1], 10, 64)
	if err != nil {
		return nil, fmt.Errorf("error casting total_size to int: %v", err)
	}
	return SizeDetails{TotalSize: size}, nil
}

var patterns []patternMatcher = []patternMatcher{
	{
		name:  "outtime",
		re:    regexp.MustCompile(`^out_time_us=(\d+)$`),
		parse: parseOutTime,
	},
	{
		name:  "speed",
		re:    regexp.MustCompile(`^speed=\s*(\d+\.\d+)x$`),
		parse: parseSpeed,
	},
	{
		name:  "size",
		re:    regexp.MustCompile(`^total_size=(\d+)$`),
		parse: parseSize,
	},
}

func formatSigDigits(val string, digits int) (string, error) {
	var padding int

	decimalIndex := strings.IndexByte(val, '.')
	if decimalIndex == -1 {
		if len(val) >= digits {
			return val, nil
		}
		padding = digits - len(val)
		return fmt.Sprintf("%s.%s", val, strings.Repeat("0", padding)), nil
	}

	if decimalIndex >= digits {
		return string(val[:decimalIndex]), nil
	}

	padding = digits - len(val) + 1
	if padding > 0 {
		return fmt.Sprintf("%s%s", val, strings.Repeat("0", padding)), nil
	}
	return string(val[:digits+1]), nil

}

func (p *ProgressState) parseLine(line string) bool {
	var details any
	var err error
	for _, pattern := range patterns {
		if groups := pattern.re.FindStringSubmatch(line); groups != nil {
			details, err = pattern.parse(groups)
			if err != nil {
				log.Fatal(err)
			}
		}
	}

	switch d := details.(type) {
	case SpeedDetails:
		p.Speed = d.Speed
		return true
	case OutTimeDetails:
		p.OutTime = d.OutTime
		p.OutTimeSeconds = d.OutTimeSeconds
		return true
	case SizeDetails:
		p.TotalSize = d.TotalSize
		return true
	default:
		return false
	}
}

func ParseProgress(ctx context.Context, r io.Reader, onProgress func(ProgressState)) {
	state := ProgressState{}
	scanner := bufio.NewScanner(r)
	for scanner.Scan() {
		select {
		case <-ctx.Done():
			return
		default:
			if state.parseLine(scanner.Text()) {
				if onProgress != nil {
					onProgress(state)
				}
			}
		}
	}

	if err := scanner.Err(); err != nil {
		log.Fatal("error during scanning:", err)
	}
}
