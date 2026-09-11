package ffmpeg

import (
	"context"
	"log"
	"os"
	"os/exec"
	"strconv"
	"strings"
	"time"
)

func GetDuration(path string) (float64, error) {
	_, err := os.Stat(path)
	if err != nil {
		return 0.0, err
	}
	ctx, cancel := context.WithTimeout(context.Background(), time.Second*10)
	defer cancel()
	ffprobCMD := exec.CommandContext(ctx, "ffprobe", "-v", "error", "-show_entries", "format=duration", "-of", "default=noprint_wrappers=1:nokey=1", path)
	output, err := ffprobCMD.Output()
	if err != nil {
		log.Println("Ffprobe returned with non-zero exit code:", err)
		return 0.0, err
	}
	duration, err := strconv.ParseFloat(strings.TrimSuffix(string(output), "\n"), 64)
	if err != nil {
		log.Println("error parsing duration float:", err)
		return 0.0, err
	}
	return duration, nil
}

func SampleCmd(path string) (CommandSpec, error) {
	cmd := "ffmpeg"
	args := []string{"-v", "error",
		"-n",
		"-nostdin",
		"-progress", "pipe:1",
		"-nostats",
		"-i", path,
		"-map_metadata", "0",
		"-map_chapters", "0",
		"-sn",
		"-map", "0:v:0",
		"-map", "0:a:0",
		"-map", "0:a:0",
		"-c:v", "libx264",
		"-preset", "slow",
		"-crf", "18",
		"-pix_fmt", "yuv420p",
		"-profile:v", "high",
		"-level", "4.1",
		"-c:a:0", "libfdk_aac",
		"-ac:a:0", "2",
		"-ar:a:0", "48000",
		"-b:a:0", "256k",
		"-c:a:1", "libfdk_aac",
		"-b:a:1", "512k",
		"-ac:a:1", "6",
		"-filter:a:0", "acompressor=threshold=-20dB:ratio=3,loudnorm=I=-18:TP=-1.5:LRA=10",
		"-disposition:a:1", "0",
		"-metadata:s:a:1", "title=Surround 5.1",
		"-disposition:a:0", "default",
		"-metadata:s:a:0", "title=Stereo AAC",
		"-movflags", "+faststart",
		"-f", "null", "-",
	}
	return CommandSpec{
		name: cmd,
		args: args,
		path: path,
	}, nil
}

// func SampleRendering() {
// 	path2 := "/Volumes/SanDisk/raw/tv/The White Lotus (2021–) [imdbid-tt13406094]/Season 03/The White Lotus S03E01.mkv"
// 	duration, err := GetDuration(path2)
// 	if err != nil {
// 		log.Fatal("Error during ffprobe:", err)
// 	}
//
// 	ctx, cancel := context.WithCancel(context.Background())
// 	defer cancel()
//
// 	// TODO: replace command with ffmpeg
// 	dummyCommand := exec.CommandContext(ctx, "/Users/jack/workspace/github.com/joc766/jellyfin-utils-go/ffmpeg/process.sh")
// 	stdout, err := dummyCommand.StdoutPipe()
// 	if err != nil {
// 		log.Fatal(err)
// 	}
//
// 	// in reality, this sample rendering doesn't even need a tracker. The tracker
// 	// tracker would be created in the /start endpoint
//
// 	// perhaps at API startup and would instead have subscribers as a map with keys for each process/request ID
// 	// a /start endpoint would then add a new request/process to tracker.subscribers
// 	// tracker := NewProgressTracker(duration)
// 	// subscriberCh is what would be created in the /progress endpoint
// 	// for now, we don't actually read from the subscriberCh since
// 	//subscriberCh := tracker.Subscribe(ctx)
//
// 	if err := dummyCommand.Start(); err != nil {
// 		log.Fatal(err)
// 	}
//
// 	updateStateCh := ScanProgress(ctx, stdout, duration)
//
// 	render := BasicRender{}
// 	for state := range updateStateCh {
// 		render.Render(state)
// 	}
//
// 	if err := dummyCommand.Wait(); err != nil {
// 		log.Fatalf("command finished with error: %v", err)
// 	}
//
// }
