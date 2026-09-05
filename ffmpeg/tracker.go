package ffmpeg

import (
	"bufio"
	"context"
	"io"
	"log"
	"sync"
	"time"
)

type ProgressTracker struct {
	mu          sync.Mutex
	Subscribers map[int]map[chan ProgressState]struct{}
}

func NewProgressTracker() *ProgressTracker {
	return &ProgressTracker{
		mu:          sync.Mutex{},
		Subscribers: make(map[int]map[chan ProgressState]struct{}),
	}
}

func (t *ProgressTracker) Add(pid int) {
	t.mu.Lock()
	t.Subscribers[pid] = make(map[chan ProgressState]struct{})
	t.mu.Unlock()
}

func (t *ProgressTracker) Remove(pid int) {
	t.mu.Lock()
	defer t.mu.Unlock()

	for ch := range t.Subscribers[pid] {
		close(ch)
	}
	delete(t.Subscribers, pid)
}

func (t *ProgressTracker) Subscribe(ctx context.Context, pid int) chan ProgressState {
	t.mu.Lock()
	defer t.mu.Unlock()
	// use buffered chan with cap 1 so that a recent state is always available even when reading is slow
	ch := make(chan ProgressState, 1)
	if t.Subscribers[pid] == nil {
		log.Println("Process not found:", pid)
		return nil
	}
	t.Subscribers[pid][ch] = struct{}{}

	go func() {
		<-ctx.Done()

		t.mu.Lock()
		defer t.mu.Unlock()

		if _, ok := t.Subscribers[pid][ch]; ok {
			delete(t.Subscribers[pid], ch)
			close(ch)
		}
	}()

	return ch
}

func (t *ProgressTracker) Update(pid int, state ProgressState) {
	t.mu.Lock()
	defer t.mu.Unlock()

	for ch := range t.Subscribers[pid] {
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

func ScanProgress(ctx context.Context, r io.Reader, duration float64) chan ProgressState {
	// this chan does not use a buffer since there should be a single reader happening in the routine running ffmpeg
	ch := make(chan ProgressState)
	go func() {
		defer close(ch)
		currState := ProgressState{}
		scanner := bufio.NewScanner(r)
	scanLoop:
		for scanner.Scan() {
			select {
			case <-ctx.Done():
				return
			default:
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
						ch <- currState
						break scanLoop
					}
					// send state over channel once "progress" line is parsed
					ch <- currState
					currState = ProgressState{}
					time.Sleep(time.Millisecond * 50)
				}
			}
		}
		if err := scanner.Err(); err != nil {
			log.Println("Scanner returned error:", err)
		}
	}()

	return ch
}
