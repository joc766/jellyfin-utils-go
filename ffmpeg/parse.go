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
	"time"
)

type ProgressState struct {
	Finished       bool
	OutTime        int
	OutTimeSeconds float64
	TotalSize      int64
	Speed          string
}

var outTimePattern = regexp.MustCompile(`^out_time_us=(\d+)$`)
var speedPattern = regexp.MustCompile(`^speed=\s*(\d+\.\d+)x$`)
var sizePattern = regexp.MustCompile(`^total_size=(\d+)$`)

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

func parseOutTime(line string) (bool, int) {
	if timeMatch := outTimePattern.FindStringSubmatch(line); timeMatch != nil {
		outTime, err := strconv.Atoi(timeMatch[1])
		if err != nil {
			log.Println("Error parsing outTime:", err)
			return false, 0
		}
		return true, outTime
	}
	return false, 0
}

func parseSpeed(line string) (bool, string) {
	if speedMatch := speedPattern.FindStringSubmatch(line); speedMatch != nil {
		speed := fmt.Sprintf("%v", speedMatch[1])
		formattedSpeed, err := formatSigDigits(speed, 3)
		if err != nil {
			log.Println("Some error")
			return false, ""
		}
		return true, fmt.Sprintf("%sx", formattedSpeed)
	}
	return false, ""
}

func parseSize(line string) (bool, int64) {
	if sizeMatch := sizePattern.FindStringSubmatch(line); sizeMatch != nil {
		size, err := strconv.ParseInt(sizeMatch[1], 10, 64)
		if err != nil {
			log.Println("error casting total_size to int:")
			return false, 0
		}
		return true, size
	}
	return false, 0

}

func (p *ProgressState) handleLine(line string) bool {
	if match, outTime := parseOutTime(line); match {
		p.OutTime = outTime
		p.OutTimeSeconds = float64(outTime) / float64(1_000_000)
		return true
	} else if match, speed := parseSpeed(line); match {
		p.Speed = speed
		return true
	} else if match, size := parseSize(line); match {
		p.TotalSize = size
		return true
	}

	return false
}

func ParseProgress(ctx context.Context, r io.Reader, onProgress func(ProgressState)) {
	state := ProgressState{}
	scanner := bufio.NewScanner(r)
	for scanner.Scan() {
		select {
		case <-ctx.Done():
			return
		default:
			if state.handleLine(scanner.Text()) {
				if onProgress != nil {
					onProgress(state)
				}
			}
			time.Sleep(10 * time.Millisecond)
		}
	}
	state.Finished = true
	onProgress(state)

	if err := scanner.Err(); err != nil {
		log.Println("error during scanning:", err)
	}
}
