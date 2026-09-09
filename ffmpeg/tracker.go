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
// TODO: use a service-owned map of cancel functions to run on server shutdown
type ProgressTracker struct {
	mu          sync.Mutex
	tasks       map[int]ProgressState
	subscribers map[int]map[chan ProgressState]struct{}
}

func NewProgressTracker() *ProgressTracker {
	return &ProgressTracker{
		mu:          sync.Mutex{},
		tasks:       make(map[int]ProgressState),
		subscribers: make(map[int]map[chan ProgressState]struct{}),
	}
}

func (t *ProgressTracker) Add(pid int) error {
	t.mu.Lock()
	defer t.mu.Unlock()
	if _, ok := t.tasks[pid]; ok {
		return fmt.Errorf("PID %d already exists", pid)
	}
	t.tasks[pid] = ProgressState{}
	t.subscribers[pid] = make(map[chan ProgressState]struct{})
	return nil
}

func (t *ProgressTracker) Remove(pid int) {
	// only delete subscribers entry, keep tasks for memory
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

	var latestState ProgressState
	var ok bool
	if latestState, ok = t.tasks[pid]; !ok {
		log.Println("Process not found:", pid)
		return nil
	}

	ch <- latestState

	if _, ok = t.subscribers[pid]; !ok {
		// immediately close if task has completed
		close(ch)
		return ch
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

	t.tasks[pid] = state

	if _, ok := t.subscribers[pid]; !ok {
		log.Println("Attempted to update finished task.")
		return
	}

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

// TODO: probably want to return list of all tasks and their finished status instead
func (t *ProgressTracker) GetActivePids() []int {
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
