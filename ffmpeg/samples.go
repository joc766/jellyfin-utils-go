package ffmpeg

import (
	"context"
	"fmt"
	"os"
)

func SampleRendering() {
	ctx, cancel := context.WithCancel(context.Background())
	tracker := NewProgressTracker()
	updates := tracker.Subscribe(ctx)

	file, err := os.Open("/Users/jack/workspace/github.com/joc766/jellyfin-utils-go/ffmpeg/testdata.txt")
	if err != nil {
		fmt.Println("error opening file:", err)
		cancel()
		return
	}
	defer file.Close()

	go func() {
		ParseProgress(ctx, file, tracker.Update)
		cancel()
	}()

	render := BasicRender{}
	for state := range updates {
		render.Render(state)
	}

}
