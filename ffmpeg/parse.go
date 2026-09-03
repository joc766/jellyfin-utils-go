// Package ffmpeg defines utilities to invoke and parse progress from ffmpeg
package ffmpeg

import (
	"fmt"
	"regexp"
	"strconv"
	"strings"
)

type ProgressState struct {
	Finished       bool
	OutTime        int
	OutTimeSeconds float64
	Percent        float64
	Duration       float64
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
	outTimeSeconds := float64(outTime) / float64(1_000_000)
	return OutTimeDetails{OutTime: outTime, OutTimeSeconds: outTimeSeconds}, err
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

func parseProgress(groups []string) (any, error) {
	switch groups[1] {
	case "continue":
		return FinishedDetails{Finished: false}, nil
	case "finished":
		return FinishedDetails{Finished: true}, nil
	default:
		return FinishedDetails{Finished: false}, nil
	}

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
	{
		name:  "progress",
		re:    regexp.MustCompile(`^progress=(.+)$`),
		parse: parseProgress,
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

func (p *ProgressState) parseLine(line string) (bool, error) {
	var details any
	var err error
	for _, pattern := range patterns {
		if groups := pattern.re.FindStringSubmatch(line); groups != nil {
			details, err = pattern.parse(groups)
			if err != nil {
				return false, err
			}
		}
	}

	switch d := details.(type) {
	case SpeedDetails:
		p.Speed = d.Speed
		return true, nil
	case OutTimeDetails:
		p.OutTime = d.OutTime
		p.OutTimeSeconds = d.OutTimeSeconds
		p.Percent = p.OutTimeSeconds / p.Duration * 100
		if p.Percent > 100.0 {
			p.Percent = 100.0
		}
		return true, nil
	case SizeDetails:
		p.TotalSize = d.TotalSize
		return true, nil
	case FinishedDetails:
		p.Finished = d.Finished
		if p.Finished {
			p.Percent = 100.0
		}
		return true, nil
	default:
		return false, nil
	}
}
