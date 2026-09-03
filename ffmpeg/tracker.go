package ffmpeg

import (
	"bufio"
	"context"
	"io"
	"sync"
	"time"
)

type ProgressTracker struct {
	mu          sync.Mutex
	State       *ProgressState
	subscribers map[chan ProgressState]struct{}
}

func NewProgressTracker(duration float64) *ProgressTracker {
	return &ProgressTracker{
		mu: sync.Mutex{},
		State: &ProgressState{
			Duration: duration,
		},
		subscribers: make(map[chan ProgressState]struct{}),
	}
}

func (t *ProgressTracker) Subscribe(ctx context.Context) chan ProgressState {
	t.mu.Lock()
	ch := make(chan ProgressState)
	t.subscribers[ch] = struct{}{}
	t.mu.Unlock()

	go func() {
		<-ctx.Done()

		t.mu.Lock()
		defer t.mu.Unlock()

		delete(t.subscribers, ch)
		close(ch)
	}()

	return ch
}

func (t *ProgressTracker) Update() {
	t.mu.Lock()
	defer t.mu.Unlock()

	for ch := range t.subscribers {
		select {
		case ch <- *t.State:
		default:
			// replace the stale pending update
			select {
			case <-ch:
			default:
			}

			select {
			case ch <- *t.State:
			default:
			}
		}
	}
}

func (t *ProgressTracker) ScanProgress(ctx context.Context, r io.Reader) error {
	scanner := bufio.NewScanner(r)
	for scanner.Scan() {
		select {
		case <-ctx.Done():
			return ctx.Err()
		default:
			isUpdate, err := t.State.parseLine(scanner.Text())
			if err != nil {
				return err
			}
			if isUpdate {
				t.Update()
				time.Sleep(time.Millisecond * 50)
			}
		}
	}

	if err := scanner.Err(); err != nil {
		return err
	}

	return nil
}
