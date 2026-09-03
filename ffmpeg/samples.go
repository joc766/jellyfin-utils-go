package ffmpeg

import (
	"context"
	"fmt"
	"log"
	"os"
	"os/exec"
	"strconv"
	"strings"
)

func SampleRendering() {

	path2 := "/Volumes/SanDisk/raw/tv/The White Lotus (2021–) [imdbid-tt13406094]/Season 03/The White Lotus S03E01.mkv"
	ffprobCMD := exec.Command("ffprobe", "-v", "error", "-show_entries", "format=duration", "-of", "default=noprint_wrappers=1:nokey=1", path2)
	fmt.Print("Getting duration via ffprobe...")
	output, err := ffprobCMD.Output()
	if err != nil {
		log.Fatal("Ffprobe returned with non-zero exit code:", err)
		return
	}
	duration, err := strconv.ParseFloat(strings.TrimSuffix(string(output), "\n"), 64)
	if err != nil {
		log.Fatal("error parsing duration float:", err)
		return
	}
	fmt.Print("\r\033[K")

	path := "/Users/jack/workspace/github.com/joc766/jellyfin-utils-go/ffmpeg/testdata.txt"
	file, err := os.Open(path)
	if err != nil {
		fmt.Println("error opening file:", err)
		return
	}
	defer file.Close()

	ctx, cancel := context.WithCancel(context.Background())
	tracker := NewProgressTracker(duration)
	updates := tracker.Subscribe(ctx)

	go func() {
		tracker.ScanProgress(ctx, file)
		cancel()
	}()

	render := BasicRender{}
	for state := range updates {
		render.Render(state)
	}

}
