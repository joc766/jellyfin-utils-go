package main

import (
	"context"
	"errors"
	"fmt"
	"io"
	"log"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"time"

	"github.com/joc766/jellyfin-utils-go/ffmpeg"
	"github.com/joc766/jellyfin-utils-go/jobs"
	"github.com/joc766/jellyfin-utils-go/makemkv"
)

type request struct {
	Tool, Input, Output string
	VersionTag          string
	Numbered            bool
	ReuseDisc           bool
	ScanID              int
	ReplaceRevisions    map[string]string
	InputRevision       string
	Titles              []*int
	Replace             []string
	ffmpeg.Options
	MakeOptions
	versioned bool
}

var errStalePlan = errors.New("preview again before submitting")

type MakeOptions = makemkv.Options

type plan struct {
	specs      []jobs.Spec
	Targets    []string          `json:",omitempty"`
	Existing   []string          `json:",omitempty"`
	Incomplete []string          `json:",omitempty"`
	Revisions  map[string]string `json:",omitempty"`
	Label      string
	Command    []string
	Commands   [][]string `json:",omitempty"`
}

func (s server) plan(ctx context.Context, r request, preview bool) (plan, error) {
	if r.Numbered && (r.Tool != "makemkv" || r.Action != "rip" || r.Titles == nil && r.Title == nil) {
		return plan{}, fmt.Errorf("numbered files require explicit rip title IDs")
	}
	if r.Titles != nil && (r.Tool != "makemkv" || r.Action != "rip" || r.Title != nil || len(r.Titles) == 0) {
		return plan{}, fmt.Errorf("use titles only for a rip with a nonempty selection and no single title")
	}
	switch r.Tool {
	case "ffmpeg":
		return s.encode(ctx, r, preview)
	case "makemkv":
		return s.disc(r, preview)
	default:
		return plan{}, fmt.Errorf("tool must be ffmpeg or makemkv")
	}
}

func (s server) encode(ctx context.Context, r request, preview bool) (plan, error) {
	var p plan
	baseOutput := r.Output
	r.VersionTag = strings.TrimSpace(r.VersionTag)
	if r.VersionTag != "" {
		ext := filepath.Ext(baseOutput)
		if !validVersionTag(r.VersionTag) || !validLibraryPath(baseOutput, 4) ||
			!strings.HasPrefix(baseOutput, "compressed/") {
			return p, fmt.Errorf("enter a short version tag without filename separators for a compressed library file")
		}
		r.Output = strings.TrimSuffix(baseOutput, ext) + " - " + r.VersionTag + ext
		if len(filepath.Base(r.Output)) > 255 {
			return p, fmt.Errorf("the tagged filename is too long")
		}
	}
	in, err := s.input(r.Input)
	if err != nil {
		return p, err
	}
	out, err := s.path(r.Output)
	if err != nil {
		return p, err
	}
	if !strings.EqualFold(filepath.Ext(out), ".mp4") || strings.EqualFold(in, out) {
		return p, fmt.Errorf("choose a separate .mp4 output")
	}
	sourceInfo, err := os.Stat(in)
	if err != nil || r.InputRevision != "" && revision(sourceInfo) != r.InputRevision {
		return p, fmt.Errorf("source changed; inspect its audio tracks again")
	}
	targetInfo, err := existingTitle(out)
	if err != nil {
		return p, err
	}
	if r.versioned {
		p.Targets = []string{out}
		if targetInfo != nil {
			p.Existing = []string{out}
			p.Revisions = map[string]string{out: revision(targetInfo)}
		}
		if !preview {
			confirmed := r.ReplaceRevisions[r.Output]
			if targetInfo != nil && (!r.Overwrite || confirmed != revision(targetInfo)) ||
				targetInfo == nil && confirmed != "" {
				return p, fmt.Errorf("output no longer matches the confirmed replacement: %w", errStalePlan)
			}
		}
	}
	if targetInfo != nil {
		if os.SameFile(sourceInfo, targetInfo) {
			return p, fmt.Errorf("unsafe destination")
		}
		if !r.Overwrite && !r.versioned {
			return p, fmt.Errorf("output already exists")
		}
	}
	media, err := ffmpeg.Probe(ctx, in)
	if err != nil {
		return p, err
	}
	if r.Audio == "surround" && r.InputRevision != "" && r.Track >= 0 && r.Track < len(media.Audio) && media.Audio[r.Track].Channels < 6 {
		return p, fmt.Errorf("choose a source with at least 6 channels for 5.1 AAC")
	}
	if r.Audio == "copy" && r.Track >= 0 && r.Track < len(media.Audio) {
		if err := ffmpeg.CheckAudioCopy(ctx, in, r.Track); err != nil {
			return p, fmt.Errorf("could not copy track %d (%s) into MP4; choose an AAC output or another track: %w",
				r.Track+1, media.Audio[r.Track].Codec, err)
		}
	}
	// A queued encode must not start a crop-detection pass while another
	// job owns the worker. Only explicit command previews analyze now.
	build := func(ctx context.Context, dest string, detect bool) ([][]string, error) {
		var crop string
		if detect && r.DetectCrop {
			var err error
			crop, err = ffmpeg.DetectCrop(ctx, in, media.Duration)
			if err != nil {
				return nil, err
			}
		}
		return r.Options.EncodePasses(in, dest, media, crop)
	}
	passes, err := build(ctx, out, preview)
	if err != nil {
		return p, err
	}
	p.Label = "Encode · " + r.Output
	for _, args := range passes {
		p.Commands = append(p.Commands, append([]string{"ffmpeg"}, args...))
	}
	p.Command = p.Commands[0]
	if len(passes) == 1 {
		p.Commands = nil
	}
	link := &jobs.Media{Folder: folderFor(r.Input), Input: r.Input, Output: r.Output, Source: r.Source, Options: &r.Options, VersionTag: r.VersionTag}
	checkFiles := func() error {
		if _, err := s.input(r.Input); err != nil {
			return err
		}
		if err := checkTitleTarget(in, sourceInfo); err != nil {
			return err
		}
		if _, err := s.path(r.Output); err != nil {
			return err
		}
		return checkTitleTarget(out, targetInfo)
	}
	run := func(ctx context.Context, emit func(ffmpeg.ProgressState, *makemkv.Progress)) error {
		if err := checkFiles(); err != nil {
			return err
		}
		dir := filepath.Dir(out)
		if err := os.MkdirAll(dir, 0755); err != nil {
			return err
		}
		stage, err := os.MkdirTemp(dir, ".encoding-*")
		if err != nil {
			return err
		}
		defer os.RemoveAll(stage)
		tmp := filepath.Join(stage, "video.mp4")
		passes, err := build(ctx, tmp, true)
		if err != nil {
			return err
		}
		for i, args := range passes {
			if ctx.Err() != nil {
				return ctx.Err()
			}
			progress := func(state ffmpeg.ProgressState) {
				if len(passes) == 2 {
					state.EncodePass = i + 1
					state.Percent = min(99.9, 50*float64(i)+max(0, state.Percent)/2)
				}
				emit(state, nil)
			}
			if len(passes) == 2 {
				progress(ffmpeg.ProgressState{Duration: media.Duration})
			}
			err = jobs.ExecuteIn(ctx, stage, "ffmpeg", args, func(stdout io.Reader) error {
				return ffmpeg.ScanProgress(stdout, media.Duration, progress)
			})
			if err != nil {
				if len(passes) == 2 {
					return fmt.Errorf("pass %d of 2: %w", i+1, err)
				}
				return err
			}
			if err := checkFiles(); err != nil {
				return err
			}
		}
		if ctx.Err() != nil {
			return ctx.Err()
		}
		if targetInfo == nil {
			if err := moveNew(tmp, out); err != nil {
				return err
			}
		} else if err := os.Rename(tmp, out); err != nil {
			return err
		}
		s.recordOutput(link)
		if s.catalog != nil {
			probeCtx, cancel := context.WithTimeout(ctx, 8*time.Second)
			defer cancel()
			if version, _, err := s.fileVersion(r.Output); err == nil && version != "" {
				probe, _ := detailedProbe(probeCtx, out)
				if current, _, err := s.fileVersion(r.Output); err == nil && current == version {
					if err := s.catalog.saveDetails("local:"+r.Output, version, probe, link.Options, &r.Input); err != nil {
						log.Printf("could not record encode details: %v", err)
					}
					if r.VersionTag != "" {
						parts := strings.SplitN(baseOutput, "/", 4)
						tag := inferTag(parts[1], parts[2], parts[3])
						tag.Version = r.VersionTag
						if err := saveMediaTag(s.catalog.db, "local:"+r.Output, version, tag); err != nil {
							log.Printf("could not record version tag: %v", err)
						}
					}
				}
			}
		}
		return nil
	}
	p.specs = []jobs.Spec{{Label: p.Label, Input: in, Protect: []string{out}, Run: run, Media: link}}
	return p, nil
}

func (s server) disc(r request, preview bool) (plan, error) {
	var p plan
	var out string
	var err error
	var scan *makemkv.Progress
	var tvDisc bool
	var discInfo os.FileInfo
	if r.Action == "rip" {
		if r.Replay && r.Output == "" {
			r.Output = "raw/example"
		}
		out, err = s.path(r.Output)
		if err != nil {
			return p, err
		}
		if r.Numbered && !r.Replay {
			tvDisc = strings.HasPrefix(strings.ToLower(r.Output), "raw/tv/")
			if tvDisc {
				discInfo, err = s.validateDisc(r.Output, out, r.ReuseDisc)
				if err != nil {
					return p, err
				}
			} else if r.ReuseDisc {
				return p, fmt.Errorf("Use existing folder is only available for TV discs")
			}
			if r.ScanID != 0 && s.catalog != nil {
				found, err := s.catalog.latestScan()
				if err != nil || found == nil || found.Media == nil || found.ID != r.ScanID || found.MakeMKV == nil {
					return p, fmt.Errorf("scan changed or unavailable; scan the disc again")
				}
				if folderFor(r.Output) != "" && strings.Count(r.Output, "/") != 2 {
					return p, fmt.Errorf("choose the movie folder without a disc number")
				}
				scan = found.MakeMKV
			}
		}
	}
	ids := r.Titles
	if ids == nil {
		ids = []*int{r.Title}
	}
	seen := map[int]bool{}
	// Native MakeMKV filenames require a fresh folder. Whichever title
	// runs first creates it, even after cancellation or queue reordering.
	createFolder := sync.OnceValue(func() error {
		if err := os.MkdirAll(filepath.Dir(out), 0755); err != nil {
			return err
		}
		if err := os.Mkdir(out, 0755); err != nil {
			return err
		}
		var err error
		discInfo, err = os.Lstat(out)
		return err
	})
	confirmFile := func(path string, info os.FileInfo) error {
		if p.Revisions == nil {
			p.Revisions = map[string]string{}
		}
		p.Revisions[path] = revision(info)
		key := s.replacementPath(r.versioned, path)
		if !preview && (r.versioned || tvDisc || r.ReplaceRevisions != nil) && r.ReplaceRevisions[key] != revision(info) {
			return fmt.Errorf("%s changed; preview and confirm replacement again: %w", key, errStalePlan)
		}
		return nil
	}
	p.Label = fmt.Sprintf("MakeMKV · %s · disc:%d", r.Action, r.Drive)
	if r.Replay {
		p.Label = "Replay · " + p.Label
	}
	for _, id := range ids {
		if r.Titles != nil && (id == nil || seen[*id]) {
			return plan{}, fmt.Errorf("expected unique numeric title IDs")
		}
		if id != nil {
			seen[*id] = true
		}
		opts := r.MakeOptions
		opts.Title = id
		dest := out
		var target string
		var original os.FileInfo
		var cleanup []partialRip
		spec := jobs.Spec{Label: p.Label}
		if !r.Replay {
			spec.Protect = []string{opticalDrives}
			if r.Action == "info" {
				spec.Media = &jobs.Media{Kind: "scan"}
			}
		}
		if r.Action == "rip" {
			if id != nil {
				spec.Label += fmt.Sprintf(" · title %d", *id)
			}
			spec.Label += " · " + r.Output
		}
		if r.Numbered {
			name := fmt.Sprintf("Title %02d", *id)
			dest = filepath.Join(out, "."+name)
			target = filepath.Join(out, name+".mkv")
			p.Targets = append(p.Targets, target)
			if !r.Replay {
				partials, err := incompleteRips(out, name)
				if err != nil {
					return plan{}, err
				}
				for _, file := range partials {
					p.Incomplete = append(p.Incomplete, file.path)
					if !preview && !slices.Contains(r.Replace, s.replacementPath(r.versioned, file.path)) {
						return plan{}, fmt.Errorf("incomplete rip %s; preview and confirm removal before retrying: %w", file.path, errStalePlan)
					}
					if err := confirmFile(file.path, file.info); err != nil {
						return plan{}, err
					}
				}
				cleanup = partials
				original, err = existingTitle(target)
				if err != nil {
					return plan{}, err
				}
				if original != nil {
					p.Existing = append(p.Existing, target)
					if !preview && !slices.Contains(r.Replace, s.replacementPath(r.versioned, target)) {
						return plan{}, fmt.Errorf("%s already exists on disk; preview and confirm replacement: %w", target, errStalePlan)
					}
					if err := confirmFile(target, original); err != nil {
						return plan{}, err
					}
				}
				spec.Targets = []string{target}
				spec.Media = &jobs.Media{Folder: folderFor(r.Output), Output: filepath.Join(r.Output, name+".mkv"), Source: r.Source}
				if tvDisc {
					spec.DiscDir = out
					spec.Media.BrowsePath = filepath.Dir(r.Output)
				}
				if scan != nil {
					title, ok := scan.Titles[*id]
					if !ok {
						return plan{}, fmt.Errorf("title %d is missing from this scan", *id)
					}
					spec.Media.ScanID, spec.Media.RipDuration = r.ScanID, title.Duration
				}
			}
		}
		args, err := opts.Args(r.Source, dest)
		if err != nil {
			return plan{}, err
		}
		cmd := append([]string{"makemkvcon"}, args...)
		p.Commands = append(p.Commands, cmd)
		spec.Run = func(ctx context.Context, emit func(ffmpeg.ProgressState, *makemkv.Progress)) error {
			if ctx.Err() != nil {
				return ctx.Err()
			}
			update := func(v makemkv.Progress) {
				v.TitleID = id
				v.Position, v.Count = 1, 1
				emit(ffmpeg.ProgressState{Percent: 100 * float64(v.Total) / float64(v.Max)}, &v)
			}
			if r.Replay {
				return makemkv.Replay(ctx, r.Action, update)
			}
			if !s.live {
				return fmt.Errorf("live MakeMKV disabled")
			}
			if out != "" {
				if _, err := s.path(r.Output); err != nil {
					return err
				}
				if r.Numbered {
					if err := checkTitleTarget(target, original); err != nil {
						return err
					}
					if tvDisc {
						if !r.ReuseDisc {
							if err := createFolder(); err != nil {
								return fmt.Errorf("cannot create new TV disc folder: %w", err)
							}
						}
						if current, err := os.Lstat(out); err != nil || !current.IsDir() || !os.SameFile(discInfo, current) {
							return fmt.Errorf("disc folder changed since queueing")
						}
					} else if err := os.MkdirAll(out, 0755); err != nil {
						return err
					}
					if ctx.Err() != nil {
						return ctx.Err()
					}
					for _, file := range cleanup {
						if err := s.queue.WithUnusedFile(file.path, file.remove); err != nil {
							return fmt.Errorf("cannot clear incomplete rip %s: %w", file.path, err)
						}
					}
					stage, err := prepareStage(dest)
					if err != nil {
						return err
					}
					defer func() {
						if ctx.Err() != nil {
							if err := discardCancelledRip(dest, stage); err != nil {
								log.Printf("Could not clean up cancelled rip %s: %v", dest, err)
							}
						}
					}()
				} else if err := createFolder(); err != nil {
					return err
				}
			}
			err := jobs.Execute(ctx, cmd[0], cmd[1:], func(stdout io.Reader) error { return makemkv.ScanProgress(stdout, update) })
			if err != nil {
				return explainMakeMKVError(err)
			}
			if r.Numbered {
				if ctx.Err() != nil {
					return ctx.Err()
				}
				if _, err := s.path(r.Output); err != nil {
					return err
				}
				if err := publishTitle(dest, target, original); err != nil {
					return err
				}
				s.recordOutput(spec.Media)
			}
			return nil
		}
		p.specs = append(p.specs, spec)
	}
	if r.versioned && !preview && len(r.ReplaceRevisions) != len(p.Revisions) {
		return plan{}, fmt.Errorf("the replacement list changed: %w", errStalePlan)
	}
	p.Command = p.Commands[0]
	if len(p.specs) == 1 {
		p.Commands = nil
		p.Label = p.specs[0].Label
	}
	return p, nil
}

func (s server) replacementPath(versioned bool, name string) string {
	if versioned {
		if relative, err := filepath.Rel(s.root, name); err == nil {
			return filepath.ToSlash(relative)
		}
	}
	return name
}

func existingTitle(target string) (os.FileInfo, error) {
	info, err := os.Lstat(target)
	if errors.Is(err, os.ErrNotExist) {
		return nil, nil
	}
	if err != nil {
		return nil, err
	}
	if !info.Mode().IsRegular() {
		return nil, fmt.Errorf("refusing to replace non-regular file: %s", target)
	}
	return info, nil
}

func checkTitleTarget(target string, original os.FileInfo) error {
	current, err := existingTitle(target)
	if err != nil {
		return err
	}
	if current == nil && original == nil {
		return nil
	}
	if current == nil || original == nil || !os.SameFile(original, current) ||
		original.Size() != current.Size() || !original.ModTime().Equal(current.ModTime()) {
		return fmt.Errorf("%s changed since queueing; inspect it before retrying", target)
	}
	return nil
}

func explainMakeMKVError(err error) error {
	var exitErr *exec.ExitError
	if errors.As(err, &exitErr) && exitErr.ExitCode() == 253 {
		return fmt.Errorf("%w\nExit status 253 usually means the MakeMKV key has expired. Update the registration key in MakeMKV, then retry", err)
	}
	return err
}
