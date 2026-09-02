package ffmpeg

import (
	"context"
	"sync"
)

type ProgressTracker struct {
	mu          sync.Mutex
	State       ProgressState
	subscribers map[chan ProgressState]struct{}
}

func NewProgressTracker() *ProgressTracker {
	return &ProgressTracker{
		mu:          sync.Mutex{},
		State:       ProgressState{},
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

func (t *ProgressTracker) Update(state ProgressState) {
	t.mu.Lock()
	defer t.mu.Unlock()

	t.State = state

	for ch := range t.subscribers {
		select {
		case ch <- t.State:
		default:
			// replace the stale pending update
			select {
			case <-ch:
			default:
			}

			select {
			case ch <- t.State:
			default:
			}
		}
	}
}
