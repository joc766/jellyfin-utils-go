package ffmpeg

import (
	"bufio"
	"context"
	"fmt"
	"io"
	"log"
	"maps"
	"slices"
	"sync"
	//"time"
)

// TODO: we're not even using a queue for this right now! Must use a FIFO queue.
type ProgressTracker struct {
	mu          sync.Mutex
	subscribers map[int]map[chan ProgressState]struct{}
}

func NewProgressTracker() *ProgressTracker {
	return &ProgressTracker{
		mu:          sync.Mutex{},
		subscribers: make(map[int]map[chan ProgressState]struct{}),
	}
}

func (t *ProgressTracker) Add(pid int) error {
	t.mu.Lock()
	if _, ok := t.subscribers[pid]; ok {
		return fmt.Errorf("PID %d already exists", pid)
	}
	t.subscribers[pid] = make(map[chan ProgressState]struct{})
	t.mu.Unlock()
	return nil
}

func (t *ProgressTracker) Remove(pid int) {
	t.mu.Lock()
	defer t.mu.Unlock()

	for ch := range t.subscribers[pid] {
		close(ch)
	}
	delete(t.subscribers, pid)
}

func (t *ProgressTracker) Subscribe(ctx context.Context, pid int) chan ProgressState {
	t.mu.Lock()
	defer t.mu.Unlock()
	// use buffered chan with cap 1 so that a recent state is always available even when reading is slow
	ch := make(chan ProgressState, 1)
	if t.subscribers[pid] == nil {
		log.Println("Process not found:", pid)
		return nil
	}
	t.subscribers[pid][ch] = struct{}{}

	go func() {
		<-ctx.Done()

		t.mu.Lock()
		defer t.mu.Unlock()

		if _, ok := t.subscribers[pid][ch]; ok {
			delete(t.subscribers[pid], ch)
			close(ch)
		}
	}()

	return ch
}

func (t *ProgressTracker) Update(pid int, state ProgressState) {
	t.mu.Lock()
	defer t.mu.Unlock()

	for ch := range t.subscribers[pid] {
		select {
		case ch <- state:
		default:
			// replace the stale pending update
			select {
			case <-ch:
			default:
			}

			select {
			case ch <- state:
			default:
			}
		}
	}
}

func (t *ProgressTracker) GetPids() []int {
	t.mu.Lock()
	defer t.mu.Unlock()
	return slices.Collect(maps.Keys(t.subscribers))
}

func ScanProgress(ctx context.Context, r io.Reader, duration float64) chan ProgressState {
	// this chan does not use a buffer since there should be a single reader happening in the routine running ffmpeg
	ch := make(chan ProgressState)
	go func() {
		defer close(ch)
		currState := ProgressState{}
		scanner := bufio.NewScanner(r)
		for scanner.Scan() {
			if ctx.Err() != nil {
				return
			}
			var details any
			var err error
			for _, pattern := range patterns {
				if groups := pattern.re.FindStringSubmatch(scanner.Text()); groups != nil {
					details, err = pattern.parse(groups)
					if err != nil {
						log.Println("Error during parsing")
					}
				}
			}

			switch d := details.(type) {
			case SpeedDetails:
				currState.Speed = d.Speed
			case OutTimeDetails:
				currState.OutTime = d.OutTime
				currState.OutTimeSeconds = d.OutTimeSeconds
				currState.Percent = d.OutTimeSeconds / duration * 100
			case SizeDetails:
				currState.TotalSize = d.TotalSize
			case FinishedDetails:
				currState.Finished = d.Finished
				if currState.Finished {
					currState.Percent = 100.0
				}
				select {
				case <-ctx.Done():
					return
				case ch <- currState:
				}
				currState = ProgressState{}
				//time.Sleep(time.Millisecond * 50)
			}
		}
		if err := scanner.Err(); err != nil {
			log.Println("Scanner returned error:", err)
		}
	}()

	return ch
}
