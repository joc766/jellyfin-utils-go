package ffmpeg

import (
	"context"
	"log"
	"os"
	"os/exec"
	"strconv"
	"strings"
	"sync"
)

func getDuration(path string) (float64, error) {
	_, err := os.Stat(path)
	if err != nil {
		return 0.0, err
	}
	ffprobCMD := exec.Command("ffprobe", "-v", "error", "-show_entries", "format=duration", "-of", "default=noprint_wrappers=1:nokey=1", path)
	output, err := ffprobCMD.Output()
	if err != nil {
		log.Println("Ffprobe returned with non-zero exit code:", err)
		return 0.0, err
	}
	duration, err := strconv.ParseFloat(strings.TrimSuffix(string(output), "\n"), 64)
	if err != nil {
		log.Fatal("error parsing duration float:", err)
		return 0.0, err
	}
	return duration, nil
}

func SampleRendering() {
	path2 := "/Volumes/SanDisk/raw/tv/The White Lotus (2021–) [imdbid-tt13406094]/Season 03/The White Lotus S03E01.mkv"
	duration, err := getDuration(path2)
	if err != nil {
		log.Fatal("Error during ffprobe:", err)
	}

	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()

	// TODO: replace command with ffmpeg
	dummyCommand := exec.CommandContext(ctx, "/Users/jack/workspace/github.com/joc766/jellyfin-utils-go/ffmpeg/process.sh")
	stdout, err := dummyCommand.StdoutPipe()
	if err != nil {
		log.Fatal(err)
	}

	var wg sync.WaitGroup

	// in reality, this sample rendering doesn't even need a tracker. The tracker
	// tracker would be created in the /start endpoint

	// perhaps at API startup and would instead have subscribers as a map with keys for each process/request ID
	// a /start endpoint would then add a new request/process to tracker.subscribers
	// tracker := NewProgressTracker(duration)
	// subscriberCh is what would be created in the /progress endpoint
	// for now, we don't actually read from the subscriberCh since
	//subscriberCh := tracker.Subscribe(ctx)

	if err := dummyCommand.Start(); err != nil {
		log.Fatal(err)
	}

	updateStateCh := ScanProgress(ctx, stdout, duration)

	render := BasicRender{}
	for state := range updateStateCh {
		render.Render(state)
	}

	if err := dummyCommand.Wait(); err != nil {
		log.Fatalf("command finished with error: %v", err)
	}

	wg.Wait()

}
