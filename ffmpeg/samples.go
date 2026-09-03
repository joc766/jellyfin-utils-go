package ffmpeg

import (
	"context"
	"fmt"
	"log"
	"os/exec"
	"strconv"
	"strings"
	"sync"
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

	ctx, cancel := context.WithCancel(context.Background())

	// TODO: replace command with ffmpeg
	dummyCommand := exec.CommandContext(ctx, "/Users/jack/workspace/github.com/joc766/jellyfin-utils-go/ffmpeg/process.sh")
	stdout, err := dummyCommand.StdoutPipe()
	if err != nil {
		fmt.Println("error connecting to stdout", err)
		cancel()
		return
	}

	var wg sync.WaitGroup

	tracker := NewProgressTracker(duration)
	updates := tracker.Subscribe(ctx)

	wg.Go(func() {
		defer cancel()
		if err := tracker.ScanProgress(ctx, stdout); err != nil {
			log.Println("Error during scanning:", err)
		}
	})

	if err := dummyCommand.Start(); err != nil {
		fmt.Println("error starting process:", err)
		return
	}

	render := BasicRender{}
	for state := range updates {
		render.Render(state)
	}

	if err := dummyCommand.Wait(); err != nil {
		log.Fatalf("command finished with error: %v", err)
	}

	wg.Wait()

}
