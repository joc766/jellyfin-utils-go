package jobs

import (
	"bufio"
	"context"
	"errors"
	"io"
	"strings"
	"testing"
	"time"

	"github.com/joc766/jellyfin-utils-go/ffmpeg"
	"github.com/joc766/jellyfin-utils-go/makemkv"
)

func TestExecuteStopsChildrenOnCancel(t *testing.T) {
	ctx, cancel := context.WithCancel(t.Context())
	defer cancel()
	done := make(chan error, 1)
	go func() {
		done <- Execute(ctx, "sh", []string{"-c", "sleep 10 & echo ready; wait"}, func(stdout io.Reader) error {
			reader := bufio.NewReader(stdout)
			if _, err := reader.ReadString('\n'); err != nil {
				return err
			}
			cancel()
			// The sleeping child inherits stdout. EOF must arrive without
			// waiting for the child to finish its sleep.
			_, err := io.Copy(io.Discard, reader)
			return err
		})
	}()
	select {
	case err := <-done:
		if !errors.Is(err, context.Canceled) {
			t.Fatalf("Execute returned %v, want context.Canceled", err)
		}
	case <-time.After(3 * time.Second):
		t.Fatal("a child kept the progress pipe open after cancellation")
	}
}

func TestTiming(t *testing.T) {
	start := time.Now()
	job := task{state: State{Status: "running"}, started: start, phaseStart: start}
	job.progress(start.Add(10*time.Second), ffmpeg.ProgressState{Percent: 25}, &makemkv.Progress{})
	if got := job.snapshot(start.Add(15 * time.Second)); got.ElapsedSeconds != 15 || got.RemainingSeconds != 25 {
		t.Fatal(got)
	}
	job.progress(start.Add(20*time.Second), ffmpeg.ProgressState{}, &makemkv.Progress{})
	if got := job.snapshot(start.Add(21 * time.Second)); got.RemainingSeconds != 0 || got.ElapsedSeconds != 21 {
		t.Fatal(got)
	}
	job.progress(start.Add(25*time.Second), ffmpeg.ProgressState{Percent: 50}, &makemkv.Progress{})
	if got := job.snapshot(start.Add(25 * time.Second)); got.RemainingSeconds != 5 {
		t.Fatal(got)
	}
	job.progress(start.Add(30*time.Second), ffmpeg.ProgressState{Percent: 60, Duration: 100, OutTimeSeconds: 60, Speed: "2.0"}, nil)
	if got := job.snapshot(start.Add(30 * time.Second)); got.RemainingSeconds != 20 {
		t.Fatal(got)
	}
}

func TestEncodePassTiming(t *testing.T) {
	start := time.Now()
	job := task{state: State{Status: "running"}, started: start, phaseStart: start}
	for _, step := range []struct {
		second, pass       int
		percent, remaining float64
	}{
		{0, 1, 0, 0}, {10, 1, 25, 10}, {20, 1, 50, 0}, {21, 2, 50, 0}, {51, 2, 75, 30},
	} {
		now := start.Add(time.Duration(step.second) * time.Second)
		job.progress(now, ffmpeg.ProgressState{EncodePass: step.pass, Percent: step.percent}, nil)
		if got := job.snapshot(now); got.RemainingSeconds != step.remaining || got.ElapsedSeconds != float64(step.second) {
			t.Fatalf("%+v: %+v", step, got)
		}
	}
}

func TestPauseResumeAndDiscard(t *testing.T) {
	q := New()
	defer q.Shutdown()
	ctx, cancel := context.WithTimeout(t.Context(), 5*time.Second)
	defer cancel()
	runs := make(chan struct{}, 2)
	discards := 0
	spec := Spec{
		Label: "upload", Targets: []string{"remote/file"},
		Run: func(ctx context.Context, emit func(ffmpeg.ProgressState, *makemkv.Progress)) error {
			emit(ffmpeg.ProgressState{Percent: 25}, nil)
			runs <- struct{}{}
			<-ctx.Done()
			return ctx.Err()
		},
		Discard: func(context.Context) error {
			discards++
			if discards == 1 {
				return errors.New("remote unavailable")
			}
			return nil
		},
	}
	ids, err := q.AddBatch([]Spec{spec})
	if err != nil {
		t.Fatal(err)
	}
	id := ids[0]
	states := q.Subscribe(ctx, id)
	waitStatus := func(status string) State {
		t.Helper()
		for state := range states {
			if state.Status == status {
				return state
			}
		}
		t.Fatalf("job #%d did not reach %s", id, status)
		return State{}
	}
	waitStatus("running")
	if !q.Pause(id) {
		t.Fatal("pause rejected")
	}
	if state := waitStatus("paused"); state.Finished {
		t.Fatal(state)
	}
	if _, err := q.AddBatch([]Spec{spec}); err == nil {
		t.Fatal("paused job lost its destination reservation")
	}
	next, err := q.Add("other work", func(context.Context, func(ffmpeg.ProgressState, *makemkv.Progress)) error { return nil })
	if err != nil {
		t.Fatal(err)
	}
	for state := range q.Subscribe(ctx, next) {
		if state.Status == "completed" {
			break
		}
	}
	if err := q.Resume(id); err != nil {
		t.Fatal(err)
	}
	for range 2 {
		select {
		case <-runs:
		case <-ctx.Done():
			t.Fatal("same job did not resume")
		}
	}
	if !q.Cancel(id) {
		t.Fatal("cancel rejected")
	}
	if state := waitStatus("paused"); !strings.Contains(state.ErrMsg, "remote unavailable") {
		t.Fatal(state)
	}
	if !q.Cancel(id) {
		t.Fatal("cancel retry rejected")
	}
	if state := waitStatus("cancelled"); !state.Finished || state.ErrMsg != "" {
		t.Fatal(state)
	}
}

func TestQueue(t *testing.T) {
	q := New()
	defer q.Shutdown()
	ctx, cancel := context.WithTimeout(t.Context(), 3*time.Second)
	defer cancel()
	ready := make(chan struct{})
	id, err := q.Add("first", func(ctx context.Context, emit func(ffmpeg.ProgressState, *makemkv.Progress)) error {
		emit(ffmpeg.ProgressState{Percent: 40}, nil)
		close(ready)
		<-ctx.Done()
		return ctx.Err()
	})
	if err != nil {
		t.Fatal(err)
	}
	select {
	case <-ready:
	case <-ctx.Done():
		t.Fatal("did not start")
	}
	slow := q.Subscribe(ctx, id)
	second, _ := q.Add("second", func(context.Context, func(ffmpeg.ProgressState, *makemkv.Progress)) error {
		t.Error("cancelled job ran")
		return nil
	})
	third, _ := q.Add("third", func(context.Context, func(ffmpeg.ProgressState, *makemkv.Progress)) error {
		return errors.New("broken")
	})
	if !q.Cancel(second) || !q.Cancel(id) {
		t.Fatal("cancel failed")
	}
	var final State
	for s := range q.Subscribe(ctx, third) {
		final = s
	}
	if !final.Failed || final.ErrMsg != "broken" || !final.Finished {
		t.Fatal(final)
	}
	if s := <-slow; s.Status != "cancelled" || s.Percent != 40 {
		t.Fatal(s)
	}
	if s := <-q.Subscribe(ctx, second); s.Status != "cancelled" {
		t.Fatal(s)
	}
	if s := <-q.Subscribe(ctx, third); s.Status != "failed" {
		t.Fatal(s)
	}
	q.Shutdown()
	if _, err := q.Add("late", nil); err == nil {
		t.Fatal("accepted after shutdown")
	}
}

func TestSerialJobsAndFileProtection(t *testing.T) {
	q := New()
	defer q.Shutdown()
	first := make(chan struct{})
	release := make(chan struct{})
	second := make(chan struct{})
	run := func(ctx context.Context, emit func(ffmpeg.ProgressState, *makemkv.Progress)) error {
		close(first)
		select {
		case <-release:
			return nil
		case <-ctx.Done():
			return ctx.Err()
		}
	}
	if _, err := q.AddFiles("rip", run, "", []string{"Title 02.mkv"}); err != nil {
		t.Fatal(err)
	}
	<-first
	if _, err := q.AddFiles("duplicate", run, "", []string{"Title 02.mkv"}); err == nil {
		t.Fatal("accepted duplicate target")
	}
	id, err := q.AddFiles("encode", func(context.Context, func(ffmpeg.ProgressState, *makemkv.Progress)) error {
		close(second)
		return nil
	}, "Title 01.mkv", nil)
	if err != nil {
		t.Fatal(err)
	}
	if q.List()[1].Status != "queued" {
		t.Fatal("second task not queued")
	}
	if err = q.WithUnusedFile("Title 01.mkv", func() error { t.Fatal("queued input changed"); return nil }); err == nil {
		t.Fatal("accepted deletion")
	}
	if err = q.WithUnusedFile("Title 00.mkv", func() error { return nil }); err != nil {
		t.Fatal(err)
	}
	select {
	case <-second:
		t.Fatal("jobs overlapped")
	default:
	}
	close(release)
	ctx, cancel := context.WithTimeout(t.Context(), 3*time.Second)
	defer cancel()
	var last State
	for s := range q.Subscribe(ctx, id) {
		last = s
	}
	if last.Status != "completed" {
		t.Fatal(last)
	}
	if err = q.WithUnusedFile("Title 01.mkv", func() error { return nil }); err != nil {
		t.Fatal(err)
	}
}
