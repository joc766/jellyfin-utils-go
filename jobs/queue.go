// Package jobs serializes media operations independently of HTTP client lifetimes.
package jobs

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"log"
	"math"
	"os"
	"os/exec"
	"slices"
	"strconv"
	"strings"
	"sync"
	"syscall"
	"time"

	"github.com/joc766/jellyfin-utils-go/ffmpeg"
	"github.com/joc766/jellyfin-utils-go/makemkv"
)

type State struct {
	ffmpeg.ProgressState
	MakeMKV          *makemkv.Progress `json:",omitempty"`
	ID               int
	Label, Status    string
	ElapsedSeconds   float64
	RemainingSeconds float64 `json:",omitempty"`
	Media            *Media  `json:",omitempty"`
	QueuedAt         int64
	EndedAt          int64           `json:",omitempty"`
	CanPause         bool            `json:",omitempty"`
	CleaningUp       bool            `json:",omitempty"`
	ResumeData       json.RawMessage `json:"-"`
}

// Media holds relative paths, not execution closures or credentials.
type Media struct {
	ScanID                        int    `json:",omitempty"`
	RipDuration                   string `json:",omitempty"`
	BatchID                       string `json:",omitempty"`
	BatchName                     string `json:",omitempty"`
	Folder, Input, Output, Source string
	Kind                          string          `json:",omitempty"`
	BrowsePath                    string          `json:",omitempty"`
	Options                       *ffmpeg.Options `json:",omitempty"`
	VersionTag                    string          `json:",omitempty"`
}

type Run func(context.Context, func(ffmpeg.ProgressState, *makemkv.Progress)) error

type Spec struct {
	// A TV disc directory is shared within one batch. Unlike Targets it
	// doesn't lock completed titles against review while siblings rip.
	DiscDir    string
	Media      *Media
	Label      string
	Run        Run
	Input      string
	Targets    []string
	Protect    []string
	Discard    func(context.Context) error
	ResumeData json.RawMessage
}

type PausedJob struct {
	State State
	Spec  Spec
}

type task struct {
	discDir             string
	started, phaseStart time.Time
	estimatedEnd        time.Time
	input               string
	targets             []string
	protect             []string
	state               State
	ctx                 context.Context
	cancel              context.CancelFunc
	done                chan struct{}
	run                 Run
	discard             func(context.Context) error
	subs                map[chan State]struct{}
}

type Queue struct {
	save     func([]State) error
	mu       sync.Mutex
	tasks    map[int]*task
	reserved map[string]bool
	pending  []*task
	active   *task
	ready    *sync.Cond
	history  []int
	next     int
	stopped  bool
	wg       sync.WaitGroup
}

func New() *Queue {
	return NewWithHistory(0, nil, nil, nil)
}

// History is ordered oldest first. Only finished jobs are restored.
func NewWithHistory(next int, history []State, paused []PausedJob, save func([]State) error) *Queue {
	q := &Queue{tasks: map[int]*task{}, reserved: map[string]bool{}, next: next, save: save}
	for _, state := range history {
		if state.Finished {
			q.tasks[state.ID] = &task{state: state}
			q.history = append(q.history, state.ID)
		}
	}
	for _, job := range paused {
		q.tasks[job.State.ID] = newTask(job.State, job.Spec)
	}
	q.ready = sync.NewCond(&q.mu)
	q.wg.Go(q.work)
	return q
}

func newTask(state State, spec Spec) *task {
	ctx, cancel := context.WithCancel(context.Background())
	return &task{
		discDir: spec.DiscDir, input: spec.Input, targets: spec.Targets, protect: spec.Protect, state: state, ctx: ctx, cancel: cancel,
		done: make(chan struct{}), run: spec.Run, discard: spec.Discard, subs: map[chan State]struct{}{},
	}
}

func (q *Queue) Add(label string, run Run) (int, error) {
	return q.AddFiles(label, run, "", nil)
}

// AddFiles reserves numbered rip targets or an encode input until the job
// finishes. Multiple encodes may read the same source in sequence.
func (q *Queue) AddFiles(label string, run Run, input string, targets []string) (int, error) {
	ids, err := q.AddBatch([]Spec{{Label: label, Run: run, Input: input, Targets: targets}})
	if err != nil {
		return 0, err
	}
	return ids[0], nil
}

// AddBatch validates the entire selection before making any job runnable.
// The returned IDs match the requested order, even if jobs are later moved.
func (q *Queue) AddBatch(specs []Spec) ([]int, error) {
	q.mu.Lock()
	defer q.mu.Unlock()
	if q.stopped || len(specs) == 0 {
		return nil, fmt.Errorf("queue unavailable")
	}
	if len(specs) > 64-len(q.pending) {
		return nil, fmt.Errorf("selection needs %d queue slots; %d available", len(specs), 64-len(q.pending))
	}
	requested := make(map[string]bool)
	discs := make(map[string]bool)
	for _, spec := range specs {
		if spec.DiscDir != "" {
			discs[strings.ToLower(spec.DiscDir)] = true
		}
		if spec.Run == nil {
			return nil, fmt.Errorf("missing job command")
		}
		for _, file := range slices.Concat([]string{spec.Input}, spec.Targets, spec.Protect) {
			if q.isReserved(file) {
				return nil, fmt.Errorf("another file operation is in progress: %s", file)
			}
		}
		for _, target := range spec.Targets {
			key := strings.ToLower(target)
			if requested[key] {
				return nil, fmt.Errorf("duplicate destination: %s", target)
			}
			requested[key] = true
		}
	}
	for _, t := range q.tasks {
		if t.state.Finished {
			continue
		}
		if discs[strings.ToLower(t.discDir)] {
			return nil, fmt.Errorf("disc folder already queued in job #%d; choose another disc number", t.state.ID)
		}
		for _, reserved := range t.targets {
			if requested[strings.ToLower(reserved)] {
				return nil, fmt.Errorf("title already queued in job #%d: %s", t.state.ID, reserved)
			}
		}
	}
	ids := make([]int, len(specs))
	states := make([]State, len(specs))
	for i, spec := range specs {
		states[i] = State{ID: q.next + i + 1, Label: spec.Label, Status: "queued", Media: spec.Media,
			QueuedAt: time.Now().UnixMilli(), CanPause: spec.Discard != nil, ResumeData: spec.ResumeData}
	}
	if q.save != nil {
		if err := q.save(states); err != nil {
			return nil, fmt.Errorf("cannot record jobs: %w", err)
		}
	}
	for i, spec := range specs {
		q.next++
		t := newTask(states[i], spec)
		q.tasks[q.next] = t
		q.pending = append(q.pending, t)
		ids[i] = q.next
	}
	q.ready.Signal()
	return ids, nil
}

// Reorder changes only waiting jobs. Compare against the order displayed
// when the drag began so a stale client cannot undo another client's edit.
func (q *Queue) Reorder(before, after []int) error {
	q.mu.Lock()
	defer q.mu.Unlock()
	if q.stopped || len(before) != len(q.pending) {
		return fmt.Errorf("queue changed; refresh and try again")
	}
	waiting := make(map[int]*task, len(q.pending))
	for i, t := range q.pending {
		if before[i] != t.state.ID {
			return fmt.Errorf("queue changed; refresh and try again")
		}
		waiting[t.state.ID] = t
	}
	if len(after) != len(before) {
		return fmt.Errorf("include every waiting job exactly once")
	}
	next := make([]*task, len(after))
	for i, id := range after {
		t, ok := waiting[id]
		if !ok {
			return fmt.Errorf("invalid or duplicate waiting job #%d", id)
		}
		next[i] = t
		delete(waiting, id)
	}
	q.pending = next
	return nil
}

// WithUnusedFile prevents review actions from invalidating a queued or
// running job's input. Keep the check and the filesystem change together.
func (q *Queue) WithUnusedFile(path string, change func() error) error {
	q.mu.Lock()
	defer q.mu.Unlock()
	if err := q.checkUnused(path); err != nil {
		return err
	}
	return change()
}

// ReserveFile protects a path during a file operation.
func (q *Queue) ReserveFile(path string) (func(), error) {
	return q.ReservePaths(path)
}

// ReservePaths atomically protects files or whole directory trees without
// holding the queue lock during network or disk work.
func (q *Queue) ReservePaths(paths ...string) (func(), error) {
	q.mu.Lock()
	defer q.mu.Unlock()
	for _, path := range paths {
		if err := q.checkUnused(path); err != nil {
			return nil, err
		}
	}
	for _, path := range paths {
		q.reserved[strings.ToLower(path)] = true
	}
	return func() {
		q.mu.Lock()
		defer q.mu.Unlock()
		for _, path := range paths {
			delete(q.reserved, strings.ToLower(path))
		}
	}, nil
}

func pathsOverlap(a, b string) bool {
	return a != "" && b != "" && (a == b || strings.HasPrefix(a, b+"/") || strings.HasPrefix(b, a+"/"))
}

func (q *Queue) isReserved(path string) bool {
	path = strings.ToLower(path)
	for reserved := range q.reserved {
		if pathsOverlap(path, reserved) {
			return true
		}
	}
	return false
}

func (q *Queue) checkUnused(path string) error {
	if q.isReserved(path) {
		return fmt.Errorf("another file operation is in progress")
	}
	path = strings.ToLower(path)
	matches := func(value string) bool { return pathsOverlap(strings.ToLower(value), path) }
	for _, t := range q.tasks {
		if !t.state.Finished && (matches(t.input) || slices.ContainsFunc(t.targets, matches) || slices.ContainsFunc(t.protect, matches)) {
			return fmt.Errorf("file is in use by job #%d", t.state.ID)
		}
	}
	return nil
}

// Use the server's monotonic clock so reconnects and client clock differences
// don't change the elapsed time. MakeMKV can reset its total between phases.
func (t *task) progress(now time.Time, p ffmpeg.ProgressState, m *makemkv.Progress) {
	if p.EncodePass != t.state.EncodePass || p.Percent < t.state.Percent || (m != nil && t.state.MakeMKV != nil && m.TotalName != t.state.MakeMKV.TotalName) {
		t.phaseStart = now
		t.estimatedEnd = time.Time{}
	}
	if p.TransferTotalBytes > 0 {
		t.estimatedEnd = time.Time{}
		if p.TransferBytesPerSecond > 0 && p.TotalSize < p.TransferTotalBytes {
			seconds := float64(p.TransferTotalBytes-p.TotalSize) / p.TransferBytesPerSecond
			t.estimatedEnd = now.Add(time.Duration(seconds * float64(time.Second)))
		}
	} else if p.Percent > 0 && p.Percent < 100 && p.Percent != t.state.Percent {
		percent := p.Percent
		// x264 analysis and encoding run at different speeds. Estimate
		// only the active pass, while the progress bar covers both.
		if p.EncodePass > 0 {
			percent = 2*p.Percent - 100*float64(p.EncodePass-1)
		}
		var seconds float64
		if percent > 0 {
			seconds = now.Sub(t.phaseStart).Seconds() * (100 - percent) / percent
		}
		if speed, err := strconv.ParseFloat(p.Speed, 64); err == nil && speed > 0 && p.Duration > p.OutTimeSeconds {
			seconds = (p.Duration - p.OutTimeSeconds) / speed
		}
		t.estimatedEnd = now.Add(time.Duration(seconds * float64(time.Second)))
	}
	t.state.ProgressState, t.state.MakeMKV = p, m
}

func (t *task) snapshot(now time.Time) State {
	s := t.state
	if !t.started.IsZero() && !s.Finished {
		s.ElapsedSeconds += now.Sub(t.started).Seconds()
		if s.Status == "running" && s.Percent > 0 && s.Percent < 100 && t.estimatedEnd.After(now) {
			s.RemainingSeconds = math.Ceil(t.estimatedEnd.Sub(now).Seconds())
		}
	}
	return s
}

// publish holds the queue lock. Slow readers only need the newest snapshot.
func (t *task) publish() {
	state := t.snapshot(time.Now())
	for ch := range t.subs {
		select {
		case <-ch:
		default:
		}
		ch <- state
		if t.state.Finished {
			close(ch)
			delete(t.subs, ch)
		}
	}
}

func (t *task) stopClock() {
	if !t.started.IsZero() {
		t.state.ElapsedSeconds += time.Since(t.started).Seconds()
		t.started = time.Time{}
	}
}

func (q *Queue) finish(t *task, err error) {
	t.stopClock()
	t.state.ErrMsg = ""
	switch {
	case err == nil:
		t.state.Status = "completed"
		t.state.Percent = 100
	case t.ctx.Err() != nil:
		t.state.Status = "cancelled"
	default:
		t.state.Status = "failed"
		t.state.Failed = true
		t.state.ErrMsg = err.Error()
		log.Printf("task %d: %v", t.state.ID, err)
	}
	t.state.Finished = true
	t.state.CleaningUp = false
	t.state.ResumeData = nil
	t.state.EndedAt = time.Now().UnixMilli()
	q.record(t)
	t.publish()
	close(t.done)
	t.cancel()
	t.run = nil
	t.discard = nil
	t.targets = nil
	t.input = ""
	q.history = append(q.history, t.state.ID)
	if len(q.history) > 100 {
		delete(q.tasks, q.history[0])
		q.history = q.history[1:]
	}
}

func (q *Queue) record(t *task) {
	if q.save != nil {
		if err := q.save([]State{t.snapshot(time.Now())}); err != nil {
			log.Printf("saving job %d: %v", t.state.ID, err)
		}
	}
}

func (q *Queue) hold(t *task, message string) {
	t.stopClock()
	t.state.Status = "paused"
	t.state.CleaningUp = false
	t.state.ErrMsg = message
	t.state.TransferBytesPerSecond = 0
	q.record(t)
	t.publish()
}

func (q *Queue) work() {
	q.mu.Lock()
	defer q.mu.Unlock()
	for {
		for !q.stopped && len(q.pending) == 0 {
			q.ready.Wait()
		}
		if q.stopped {
			return
		}
		t := q.pending[0]
		q.pending = slices.Delete(q.pending, 0, 1)
		q.active = t
		t.started = time.Now()
		t.phaseStart = t.started
		t.state.Status = "running"
		t.publish()
		q.mu.Unlock()
		err := t.run(t.ctx, func(p ffmpeg.ProgressState, m *makemkv.Progress) {
			q.mu.Lock()
			defer q.mu.Unlock()
			if t.ctx.Err() != nil {
				return
			}
			t.progress(time.Now(), p, m)
			t.publish()
		})
		q.mu.Lock()
		switch {
		case err == nil:
			q.finish(t, nil)
		case t.state.Status == "pausing":
			q.hold(t, "")
		case t.state.Status == "cancelling" && t.discard != nil:
			q.cleanup(t)
		default:
			q.finish(t, err)
		}
		q.active = nil
	}
}

func (q *Queue) Subscribe(ctx context.Context, id int) <-chan State {
	q.mu.Lock()
	defer q.mu.Unlock()
	t := q.tasks[id]
	if t == nil {
		return nil
	}
	ch := make(chan State, 1)
	ch <- t.snapshot(time.Now())
	if t.state.Finished {
		close(ch)
		return ch
	}
	t.subs[ch] = struct{}{}
	go func() {
		select {
		case <-ctx.Done():
		// Cancelling the process must not disconnect clients before the
		// worker has reaped it and published its final state.
		case <-t.done:
			return
		}
		q.mu.Lock()
		defer q.mu.Unlock()
		if _, ok := t.subs[ch]; ok {
			delete(t.subs, ch)
			close(ch)
		}
	}()
	return ch
}

// Snapshot reads a job's current state, including live elapsed time.
func (q *Queue) Snapshot(id int) (State, bool) {
	q.mu.Lock()
	defer q.mu.Unlock()
	if t := q.tasks[id]; t != nil {
		return t.snapshot(time.Now()), true
	}
	return State{}, false
}

func (q *Queue) List() []State {
	q.mu.Lock()
	defer q.mu.Unlock()
	out := make([]State, 0, len(q.tasks))
	if q.active != nil {
		out = append(out, q.active.snapshot(time.Now()))
	}
	for _, t := range q.pending {
		out = append(out, t.state)
	}
	var held []State
	for _, t := range q.tasks {
		if t != q.active && (t.state.Status == "paused" || t.state.CleaningUp) {
			held = append(held, t.state)
		}
	}
	slices.SortFunc(held, func(a, b State) int { return a.ID - b.ID })
	out = append(out, held...)
	for i := len(q.history) - 1; i >= 0; i-- {
		out = append(out, q.tasks[q.history[i]].state)
	}
	return out
}

func (q *Queue) cancel(t *task) bool {
	if t == nil || t.state.Finished || t.state.Status == "cancelling" ||
		(t.discard != nil && !canInterrupt(t)) {
		return false
	}
	t.cancel()
	t.state.TransferBytesPerSecond = 0
	waiting := t.state.Status == "queued"
	if waiting {
		i := slices.Index(q.pending, t)
		q.pending = slices.Delete(q.pending, i, i+1)
	}
	if t != q.active && t.discard != nil {
		t.state.Status = "cancelling"
		t.state.CleaningUp = true
		q.record(t)
		t.publish()
		q.wg.Go(func() {
			q.mu.Lock()
			defer q.mu.Unlock()
			q.cleanup(t)
		})
	} else if waiting {
		q.finish(t, t.ctx.Err())
	} else {
		t.state.Status = "cancelling"
		if t.discard != nil {
			q.record(t)
		}
		t.publish()
	}
	return true
}

// cleanup is called with the queue lock held after the worker has stopped
// using the staging file. Keep the destination reserved during deletion.
func (q *Queue) cleanup(t *task) {
	q.mu.Unlock()
	ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	err := t.discard(ctx)
	cancel()
	q.mu.Lock()
	if err != nil {
		q.hold(t, fmt.Sprintf("Could not discard the partial transfer. Cancel again to retry cleanup: %v", err))
		return
	}
	q.finish(t, context.Canceled)
}

func canInterrupt(t *task) bool {
	return t.state.Status == "queued" || t.state.Status == "paused" ||
		(t.state.Status == "running" && t.state.TransferPhase != "publishing")
}

func (q *Queue) Pause(id int) bool {
	q.mu.Lock()
	defer q.mu.Unlock()
	t := q.tasks[id]
	if q.stopped || t == nil || t.discard == nil || !canInterrupt(t) || t.state.Status == "paused" {
		return false
	}
	q.pause(t)
	return true
}

func (q *Queue) pause(t *task) {
	t.cancel()
	t.state.TransferBytesPerSecond = 0
	if t.state.Status == "queued" {
		i := slices.Index(q.pending, t)
		q.pending = slices.Delete(q.pending, i, i+1)
		q.hold(t, "")
	} else {
		t.state.Status = "pausing"
		t.publish()
	}
}

func (q *Queue) Resume(id int) error {
	q.mu.Lock()
	defer q.mu.Unlock()
	t := q.tasks[id]
	if q.stopped || t == nil || t.state.Status != "paused" {
		return fmt.Errorf("job is not paused")
	}
	if len(q.pending) >= 64 {
		return fmt.Errorf("queue is full")
	}
	t.cancel()
	t.ctx, t.cancel = context.WithCancel(context.Background())
	t.state.Status = "queued"
	t.state.ErrMsg = ""
	t.state.TransferPhase = ""
	q.pending = append(q.pending, t)
	t.publish()
	q.ready.Signal()
	return nil
}

func (q *Queue) Cancel(id int) bool {
	q.mu.Lock()
	defer q.mu.Unlock()
	return !q.stopped && q.cancel(q.tasks[id])
}

func (q *Queue) Shutdown() {
	q.mu.Lock()
	if !q.stopped {
		q.stopped = true
		q.ready.Signal()
		if q.active != nil && q.active.discard != nil {
			if q.active.state.Status == "running" && canInterrupt(q.active) {
				q.pause(q.active)
			}
		} else {
			q.cancel(q.active)
		}
		for len(q.pending) > 0 {
			t := q.pending[0]
			if t.discard != nil {
				q.pause(t)
			} else {
				q.cancel(t)
			}
		}
	}
	q.mu.Unlock()
	q.wg.Wait()
}

// Keep a bounded diagnostic tail while os/exec drains stderr concurrently.
type tail []byte

func (b *tail) Write(p []byte) (int, error) {
	*b = append(*b, p...)
	if len(*b) > 4096 {
		*b = (*b)[len(*b)-4096:]
	}
	return len(p), nil
}

func Execute(ctx context.Context, name string, args []string, scan func(io.Reader) error) error {
	return ExecuteIn(ctx, "", name, args, scan)
}

// ExecuteIn confines relative output names (such as filter logs) to a job directory.
func ExecuteIn(ctx context.Context, dir, name string, args []string, scan func(io.Reader) error) error {
	cmd := exec.CommandContext(ctx, name, args...)
	cmd.Dir = dir
	// A worker such as rsync can fork children that keep its pipes open
	// after the original process exits. Stop them together.
	cmd.SysProcAttr = &syscall.SysProcAttr{Setpgid: true}
	cmd.Cancel = func() error {
		err := syscall.Kill(-cmd.Process.Pid, syscall.SIGKILL)
		if errors.Is(err, syscall.ESRCH) {
			return os.ErrProcessDone
		}
		return err
	}
	var stderr tail
	cmd.Stderr = &stderr
	out, err := cmd.StdoutPipe()
	if err != nil {
		return err
	}
	if err = cmd.Start(); err != nil {
		return err
	}
	scanErr := scan(out)
	if scanErr != nil {
		_ = cmd.Cancel()
	}
	err = cmd.Wait()
	if ctx.Err() != nil {
		return ctx.Err()
	}
	if scanErr != nil {
		return scanErr
	}
	if err != nil {
		if message := strings.TrimSpace(string(stderr)); message != "" {
			return fmt.Errorf("%s: %w: %s", name, err, message)
		}
		return fmt.Errorf("%s: %w", name, err)
	}
	return nil
}
