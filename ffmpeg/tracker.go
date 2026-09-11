package ffmpeg

import (
	"bufio"
	"context"
	"fmt"
	"io"
	"log"
	"maps"
	"os/exec"
	"slices"
	"sync"
)

type TaskID = int

type ProgressTracker struct {
	mu        sync.Mutex
	ctx       context.Context
	cancel    context.CancelFunc
	wg        *sync.WaitGroup
	started   bool
	stopped   bool
	active    TaskID
	taskCount int
	queue     *TaskQueue
	completed map[TaskID]*Task
}

type TaskQueue struct {
	tasks []*Task
	byID  map[TaskID]*Task
	wake  chan any
}

type Task struct {
	ID          TaskID
	state       *ProgressState
	cmd         *exec.Cmd
	ctx         context.Context
	duration    float64
	cancel      context.CancelFunc
	subscribers map[chan ProgressState]struct{}
}

type CommandSpec struct {
	name string
	args []string
	path string
}

func NewTaskQueue() *TaskQueue {
	return &TaskQueue{
		tasks: make([]*Task, 0, 2),
		byID:  make(map[TaskID]*Task),
		wake:  make(chan any, 1),
	}
}

func NewProgressTracker() *ProgressTracker {
	appCtx, cancel := context.WithCancel(context.Background())
	var wg sync.WaitGroup
	return &ProgressTracker{
		mu:        sync.Mutex{},
		ctx:       appCtx,
		wg:        &wg,
		cancel:    cancel,
		queue:     NewTaskQueue(),
		completed: make(map[int]*Task),
	}
}

func (t *ProgressTracker) dequeue() *Task {
	for len(t.queue.tasks) > 0 {
		task := t.queue.tasks[0]
		t.queue.tasks = t.queue.tasks[1:]
		// check that the task has not been cancelled
		if _, ok := t.queue.byID[task.ID]; !ok {
			continue
		}
		return task
	}
	return nil
}

func (t *ProgressTracker) Run() error {
	t.mu.Lock()
	defer t.mu.Unlock()
	if t.started {
		return fmt.Errorf("server already been started")
	}
	if t.stopped {
		return fmt.Errorf("server has already been stopped")
	}
	t.started = true
	t.wg.Go(func() {
		for {
			t.mu.Lock()
			if t.stopped || t.ctx.Err() != nil {
				t.mu.Unlock()
				return
			}

			t.mu.Unlock()
			select {
			case <-t.ctx.Done():
				return
			case <-t.queue.wake:

			}
			for {
				t.mu.Lock()
				if t.ctx.Err() != nil || t.stopped {
					t.mu.Unlock()
					return
				}
				task := t.dequeue()
				if task == nil {
					t.mu.Unlock()
					break
				}
				t.mu.Unlock()
				err := t.process(task.ID)
				t.mu.Lock()
				if err != nil {
					log.Printf("Error processing taskID %v: %v", task.ID, err)
					if _, ok := t.queue.byID[task.ID]; !ok {
						t.mu.Unlock()
						continue
					}
				}
				t.mu.Unlock()
				t.Remove(task.ID)
			}
		}
	})
	return nil
}

func (t *ProgressTracker) process(taskID TaskID) error {
	t.mu.Lock()
	task, ok := t.queue.byID[taskID]
	if !ok {
		t.mu.Unlock()
		return fmt.Errorf("Task not found: %v", taskID)
	}

	t.active = task.ID

	if _, ok := t.queue.byID[task.ID]; !ok {
		t.mu.Unlock()
		return fmt.Errorf("Task not found: %v", task.ID)
	}

	defer task.cancel()

	stdout, err := task.cmd.StdoutPipe()
	if err != nil {
		t.mu.Unlock()
		return err
	}

	if err = task.cmd.Start(); err != nil {
		t.mu.Unlock()
		return err
	}

	updateStateCh := make(chan ProgressState)
	t.wg.Go(func() { ScanProgress(task.ctx, stdout, task.duration, updateStateCh) })
	t.mu.Unlock()

	var state ProgressState
	for state = range updateStateCh {
		t.update(state)
	}
	if err = task.cmd.Wait(); err != nil {
		state.Finished = true
		state.Failed = true
		state.ErrMsg = fmt.Sprintf("%v", err)
		t.update(state)
	}
	return nil
}

func (t *ProgressTracker) Add(spec CommandSpec) (TaskID, error) {
	t.mu.Lock()
	if t.stopped {
		t.mu.Unlock()
		return 0, fmt.Errorf("tracker is stopped")
	}
	queue := t.queue

	t.mu.Unlock()
	duration, err := GetDuration(spec.path)
	if err != nil {
		log.Printf("unable to get duration from path: %v", spec.path)
	}

	t.mu.Lock()
	if t.stopped {
		t.mu.Unlock()
		return 0, fmt.Errorf("server shutdown")
	}

	taskID := t.taskCount + 1
	t.taskCount += 1
	ctx, cancel := context.WithCancel(t.ctx)
	cmd := exec.CommandContext(ctx, spec.name, spec.args...)
	newTask := Task{
		ID:          taskID,
		state:       &ProgressState{},
		cmd:         cmd,
		ctx:         ctx,
		cancel:      cancel,
		duration:    duration,
		subscribers: make(map[chan ProgressState]struct{}),
	}
	queue.tasks = append(queue.tasks, &newTask)
	queue.byID[taskID] = &newTask

	t.mu.Unlock()
	select {
	case queue.wake <- struct{}{}:
	default:
	}

	return taskID, nil
}

func (t *ProgressTracker) Remove(taskID TaskID) {
	var task *Task
	var ok bool
	t.mu.Lock()
	defer t.mu.Unlock()
	if task, ok = t.queue.byID[taskID]; !ok {
		log.Printf("Task does not exist: %v", taskID)
		return
	}

	if task.cancel != nil {
		task.cancel()
	}

	for ch := range task.subscribers {
		close(ch)
		delete(task.subscribers, ch)
	}

	delete(t.queue.byID, taskID)
}

func (t *ProgressTracker) Shutdown() {
	t.mu.Lock()
	t.stopped = true
	t.mu.Unlock()
	t.cancel()
	t.wg.Wait()

	t.mu.Lock()
	for taskID, task := range t.queue.byID {
		for ch := range task.subscribers {
			close(ch)
			delete(task.subscribers, ch)
		}
		delete(t.queue.byID, taskID)
	}
	t.mu.Unlock()

}

func (t *ProgressTracker) Subscribe(ctx context.Context, taskID TaskID) chan ProgressState {
	t.mu.Lock()
	defer t.mu.Unlock()
	// use buffered chan with cap 1 so that a recent state is always available even when reading is slow
	ch := make(chan ProgressState, 1)

	var ok bool
	var task *Task
	if task, ok = t.queue.byID[taskID]; !ok {
		if task, ok = t.completed[taskID]; !ok {
			log.Println("Process not found:", taskID)
			return nil
		}
		ch <- *task.state
		close(ch)
		return ch
	}

	ch <- *task.state

	task.subscribers[ch] = struct{}{}

	go func() {
		select {
		case <-ctx.Done():
		case <-task.ctx.Done():
		}

		t.mu.Lock()
		defer t.mu.Unlock()

		if task, ok = t.queue.byID[taskID]; ok {
			if _, ok = task.subscribers[ch]; ok {
				delete(t.queue.byID[taskID].subscribers, ch)
				close(ch)
			}
		}
	}()

	return ch
}

func (t *ProgressTracker) update(state ProgressState) {
	t.mu.Lock()
	defer t.mu.Unlock()

	queue := t.queue

	if _, ok := queue.byID[t.active]; !ok {
		log.Printf("Task does not exist: %v", t.active)
		return
	}

	task := t.queue.byID[t.active]

	*task.state = state

	for ch := range task.subscribers {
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

func (t *ProgressTracker) GetTasks() []TaskID {
	t.mu.Lock()
	defer t.mu.Unlock()
	return slices.Collect(maps.Keys(t.queue.byID))
}

func ScanProgress(ctx context.Context, r io.Reader, duration float64, ch chan ProgressState) {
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
			ch <- currState
			if ctx.Err() != nil {
				log.Printf("%v", ctx.Err())
				return
			}
			currState = ProgressState{}
			//time.Sleep(time.Millisecond * 50)
		}
	}
	if err := scanner.Err(); err != nil {
		log.Println("Scanner returned error:", err)
	}
}
