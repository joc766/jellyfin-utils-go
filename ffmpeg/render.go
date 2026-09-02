package ffmpeg

import "fmt"

type BasicRender struct{}

func (r *BasicRender) Render(state ProgressState) {
	fmt.Printf("\r\033[K%v", state)
}
