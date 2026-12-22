package main

import (
	"context"
	"net/http/httptest"
	"os"
	"os/exec"
	"path/filepath"
	"testing"
	"time"

	"github.com/joc766/jellyfin-utils-go/ffmpeg"
	"github.com/joc766/jellyfin-utils-go/jobs"
	"github.com/joc766/jellyfin-utils-go/makemkv"
)

func TestDesktopQueueControls(t *testing.T) {
	if os.Getenv("PANEL_TEST_RUNE") != "1" {
		t.Skip("set PANEL_TEST_RUNE=1 to run the Rust client against an isolated queue")
	}
	s := catalogServer(t, t.TempDir(), filepath.Join(t.TempDir(), "library.sqlite"))
	hold := func(ctx context.Context, _ func(ffmpeg.ProgressState, *makemkv.Progress)) error {
		<-ctx.Done()
		return ctx.Err()
	}
	if _, err := s.queue.AddBatch([]jobs.Spec{
		{Label: "Rune fixture: blocker", Run: hold},
		{Label: "Rune fixture: transfer", Run: hold, Discard: func(context.Context) error { return nil }},
		{Label: "Rune fixture: waiting", Run: hold},
	}); err != nil {
		t.Fatal(err)
	}
	fixture := httptest.NewServer(s.routes())
	defer fixture.Close()
	ctx, cancel := context.WithTimeout(t.Context(), 60*time.Second)
	defer cancel()
	cmd := exec.CommandContext(ctx, "cargo", "test", "--locked", "--manifest-path", "../desktop/Cargo.toml",
		"-p", "media-client", "--test", "contract", "isolated_queue_controls", "--", "--ignored", "--exact")
	cmd.Env = append(os.Environ(), "MEDIA_MANAGER_QUEUE_FIXTURE_URL="+fixture.URL)
	if out, err := cmd.CombinedOutput(); err != nil {
		t.Fatalf("Rust queue client: %v\n%s", err, out)
	}
}
