package main

import (
	"context"
	"encoding/json"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"

	"github.com/joc766/jellyfin-utils-go/ffmpeg"
	"github.com/joc766/jellyfin-utils-go/makemkv"
)

func qualityPair(t *testing.T, s server, raw, output string) vmafRequest {
	t.Helper()
	in := vmafRequest{Raw: raw, Output: output}
	in.RawRevision, _, _ = s.fileVersion(raw)
	in.OutputRevision, _, _ = s.fileVersion(output)
	if in.RawRevision == "" || in.OutputRevision == "" {
		t.Fatal("missing input")
	}
	return in
}

func runQuality(t *testing.T, s server, in vmafRequest) vmafResult {
	t.Helper()
	h := s.routes()
	data, err := json.Marshal(in)
	if err != nil {
		t.Fatal(err)
	}
	var response struct{ ID int }
	if err := json.Unmarshal([]byte(call(t, h, "POST", "/vmaf", string(data), 200)), &response); err != nil {
		t.Fatal(err)
	}
	waitForJob(t, h, response.ID)
	scores, err := s.vmafScores(filepath.Dir(in.Output))
	if err != nil || len(scores[in.Output]) != 1 {
		t.Fatalf("scores: %v, %v", scores, err)
	}
	return scores[in.Output][0]
}

// Optional reference check against an existing pair, using an isolated catalog.
func TestVMAFReference(t *testing.T) {
	root := os.Getenv("PANEL_VMAF_ROOT")
	if root == "" {
		t.Skip("set PANEL_VMAF_ROOT, PANEL_VMAF_RAW and PANEL_VMAF_OUTPUT for an existing local pair")
	}
	s := catalogServer(t, root, filepath.Join(t.TempDir(), "library.sqlite"))
	in := qualityPair(t, s, os.Getenv("PANEL_VMAF_RAW"), os.Getenv("PANEL_VMAF_OUTPUT"))
	t.Logf("%+v", runQuality(t, s, in))
}

func TestVMAFReservations(t *testing.T) {
	s := catalogServer(t, t.TempDir(), filepath.Join(t.TempDir(), "library.sqlite"))
	raw, output := "raw/movie/Film/video.mkv", "compressed/movie/Film/video.mp4"
	writeTestMedia(t, s.root, raw, "reference")
	writeTestMedia(t, s.root, output, "encode")
	in := qualityPair(t, s, raw, output)
	h := s.routes()
	block, err := s.queue.Add("hold", func(ctx context.Context, _ func(ffmpeg.ProgressState, *makemkv.Progress)) error {
		<-ctx.Done()
		return ctx.Err()
	})
	if err != nil {
		t.Fatal(err)
	}
	data, _ := json.Marshal(in)
	call(t, h, "POST", "/vmaf", string(data), 200)
	call(t, h, "POST", "/vmaf", string(data), 409)
	for _, name := range []string{raw, output} {
		if release, err := s.queue.ReserveFile(filepath.Join(s.root, name)); err == nil {
			release()
			t.Fatalf("unprotected %s", name)
		}
	}
	if !s.queue.Cancel(block + 1) {
		t.Fatal("cancel failed")
	}
	call(t, h, "POST", "/vmaf", string(data), 200)
	if err := os.WriteFile(filepath.Join(s.root, output), []byte("changed"), 0644); err != nil {
		t.Fatal(err)
	}
	s.queue.Cancel(block)
	final := call(t, h, "GET", fmt.Sprintf("/progress?taskID=%d", block+2), "", 200)
	if !strings.Contains(final, "files changed while waiting") {
		t.Fatal(final)
	}
	if scores, err := s.vmafScores(filepath.Dir(output)); err != nil || len(scores) != 0 {
		t.Fatal(scores, err)
	}
	in.Output = "compressed/movie/Other/video.mp4"
	if _, err := s.vmafSpec(in); err == nil || !strings.Contains(err.Error(), "same title") {
		t.Fatal(err)
	}
}

func TestVMAFQueueAndInventory(t *testing.T) {
	filters, err := exec.Command("ffmpeg", "-hide_banner", "-filters").Output()
	if err != nil || !strings.Contains(string(filters), " libvmaf ") {
		t.Skip("ffmpeg with libvmaf required")
	}
	t.Setenv("JELLYFIN_HOST", "")
	root, db := t.TempDir(), filepath.Join(t.TempDir(), "library.sqlite")
	raw := "raw/movie/" + exampleFolder + "/" + exampleFolder + ".mkv"
	output := "compressed/movie/" + exampleFolder + "/" + exampleFolder + ".mp4"
	for _, name := range []string{raw, output} {
		if err := os.MkdirAll(filepath.Join(root, filepath.Dir(name)), 0755); err != nil {
			t.Fatal(err)
		}
	}
	cmd := exec.CommandContext(t.Context(), "ffmpeg", "-nostdin", "-v", "error", "-f", "lavfi", "-i", "testsrc2=s=1280x720:d=1.5:r=24000/1001",
		"-c:v", "libx264", "-preset", "ultrafast", filepath.Join(root, raw),
		"-vf", "scale=640:360", "-c:v", "libx264", "-preset", "ultrafast", filepath.Join(root, output))
	if out, err := cmd.CombinedOutput(); err != nil {
		t.Fatalf("%s: %v", out, err)
	}
	t.Run("queue", func(t *testing.T) {
		s := catalogServer(t, root, db)
		in := qualityPair(t, s, raw, output)
		score := runQuality(t, s, in)
		if score.Frames != 36 || !score.Full || score.Width != 1280 || score.Score <= 0 || score.Score > 100 || score.Raw != raw {
			t.Fatalf("unexpected result %+v", score)
		}
		if job := s.queue.List()[0]; job.Media.Kind != "vmaf" || job.Media.Options != nil || job.Percent != 100 {
			t.Fatal(job)
		}
	})
	t.Run("restart", func(t *testing.T) {
		s := catalogServer(t, root, db)
		h := s.routes()
		check := func(want bool) {
			t.Helper()
			titles := call(t, h, "GET", "/library/titles?side=local&kind=movie", "", 200)
			preview := call(t, h, "POST", "/movies/transfer/preview", `{"folder":"`+exampleFolder+`","tree":"compressed","library":"movie"}`, 200)
			for _, body := range []string{titles, preview} {
				if strings.Contains(body, `"VMAF"`) != want {
					t.Fatal(body)
				}
			}
		}
		check(true)
		in := qualityPair(t, s, raw, output)
		if err := os.WriteFile(filepath.Join(root, raw), []byte("replacement"), 0644); err != nil {
			t.Fatal(err)
		}
		check(false)
		if _, err := s.vmafSpec(in); err == nil {
			t.Fatal("accepted stale reference")
		}
	})
}
