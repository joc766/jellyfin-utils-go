package main

import (
	"context"
	"crypto/sha256"
	"encoding/json"
	"fmt"
	"io"
	"log"
	"net/http"
	"os"
	"path"
	"path/filepath"
	"strings"
	"time"

	"github.com/joc766/jellyfin-utils-go/ffmpeg"
	"github.com/joc766/jellyfin-utils-go/jobs"
	"github.com/joc766/jellyfin-utils-go/makemkv"
)

func (p transferPlan) rsyncPath(filename string) string {
	host := p.Host
	if p.User != "" {
		host = p.User + "@" + host
	}
	return host + ":" + filename
}

func runRsync(ctx context.Context, source, dest string, size, resumed int64, emit func(ffmpeg.ProgressState, *makemkv.Progress)) error {
	return jobs.Execute(ctx, "rsync", []string{
		"--secluded-args", "--append-verify", "--partial", "--info=progress2", "--times", "--chmod=F664",
		"-e", sshTransport, "--", source, dest,
	}, func(stdout io.Reader) error { return scanRsyncProgress(stdout, size, resumed, emit) })
}

func (s server) downloadSpec(job transferJob) jobs.Spec {
	rel := job.Download
	p := job.Plan
	data, _ := json.Marshal(job)
	key := sha256.Sum256(data)
	stageRel := path.Join(p.Tree, fmt.Sprintf(".media-manager-download.%x", key))
	name := path.Base(rel)
	browsePath := rel
	if job.RemoteInput != "" {
		browsePath = job.RemoteInput
	}
	media := &jobs.Media{Folder: folderFor(rel), Input: p.Host + ":" + p.Destination, Output: rel, Kind: "download", BrowsePath: path.Dir(browsePath)}
	return jobs.Spec{
		Label: "Download · " + job.Folder + " · " + name,
		Media: media, ResumeData: data, Targets: []string{filepath.Join(s.root, rel)}, Input: "ssh://" + p.Host + ":" + p.Destination,
		Run: func(ctx context.Context, emit func(ffmpeg.ProgressState, *makemkv.Progress)) error {
			if s.catalog != nil {
				defer s.catalog.titleFolders.invalidate()
			}
			return s.receiveFile(ctx, job, stageRel, emit)
		},
		Discard: func(ctx context.Context) error {
			stage, err := s.path(stageRel)
			if err != nil {
				return err
			}
			if err := os.Remove(filepath.Join(stage, "file")); err != nil && !os.IsNotExist(err) {
				return err
			}
			if err := os.Remove(stage); err != nil && !os.IsNotExist(err) {
				return err
			}
			return nil
		},
	}
}

func (s server) receiveFile(ctx context.Context, job transferJob, stageRel string, emit func(ffmpeg.ProgressState, *makemkv.Progress)) error {
	p, file, rel := job.Plan, job.File, job.Download
	emit(transferProgress("checking", 0, file.Bytes, 0), nil)
	dest, err := s.path(rel)
	if err != nil {
		return err
	}
	if err := checkDownloadDestination(dest); err != nil {
		return err
	}
	remoteRel := job.RemoteInput
	if remoteRel == "" {
		remoteRel = rel
	}
	base := strings.TrimSuffix(p.Destination, "/"+remoteRel)
	current, err := p.remoteFile(ctx, base)
	if err != nil {
		return err
	}
	if current.Revision != file.Revision {
		return fmt.Errorf("remote source changed; refresh the library and retry")
	}
	stage, err := s.path(stageRel)
	if err != nil {
		return err
	}
	if err := os.MkdirAll(filepath.Dir(stage), 0755); err != nil {
		return err
	}
	if err := os.Mkdir(stage, 0700); err != nil && !os.IsExist(err) {
		return err
	}
	if info, err := os.Lstat(stage); err != nil || !info.IsDir() || info.Mode().Perm() != 0700 {
		return fmt.Errorf("download staging directory is not private")
	}
	partial := filepath.Join(stage, "file")
	var resumed int64
	if info, err := os.Lstat(partial); err == nil {
		if !info.Mode().IsRegular() {
			return fmt.Errorf("download staging file is not regular")
		}
		resumed = info.Size()
	} else if !os.IsNotExist(err) {
		return err
	}
	phase := "starting"
	if resumed > 0 {
		phase = "resuming"
	}
	emit(transferProgress(phase, min(resumed, file.Bytes), file.Bytes, 0), nil)
	if err := runRsync(ctx, p.rsyncPath(p.Destination), partial, file.Bytes, resumed, emit); err != nil {
		return err
	}

	emit(transferProgress("verifying", file.Bytes, file.Bytes, 0), nil)
	hash, n, err := localChecksum(ctx, partial, file.Bytes)
	if err != nil {
		return err
	}
	out, err := p.ssh(ctx, nil, remotePathCheck+`
check_path "$1" "$2"
test -f "$1"
sha256sum < "$1"
`, p.Destination, base)
	if err != nil {
		return err
	}
	current, err = p.remoteFile(ctx, base)
	if err != nil {
		return err
	}
	if current.Revision != file.Revision {
		return fmt.Errorf("remote source changed during the download")
	}
	if expected, _, _ := strings.Cut(out, " "); n != file.Bytes || hash != expected {
		if err := os.Remove(partial); err != nil {
			return err
		}
		return fmt.Errorf("download checksum did not match; queue the download again")
	}
	emit(transferProgress("publishing", file.Bytes, file.Bytes, 0), nil)
	if err := ctx.Err(); err != nil {
		return err
	}
	dest, err = s.path(rel)
	if err != nil {
		return err
	}
	if err := os.MkdirAll(filepath.Dir(dest), 0755); err != nil {
		return err
	}
	if err := moveNew(partial, dest); err != nil {
		return err
	}
	if err := os.Remove(stage); err != nil {
		log.Printf("could not remove empty download staging directory: %v", err)
	}
	if version, _, err := s.fileVersion(rel); err == nil && version != "" {
		details, err := s.catalog.fileDetails(remoteKey(p, p.Destination), file.Revision)
		if err == nil {
			err = s.catalog.saveFileDetails("local:"+rel, version, details.Probe, details.Encoding)
		}
		if err != nil {
			log.Printf("could not record downloaded media details: %v", err)
		}
	}
	return nil
}

func localChecksum(ctx context.Context, filename string, size int64) (string, int64, error) {
	input, err := os.Open(filename)
	if err != nil {
		return "", 0, err
	}
	defer input.Close()
	stop := context.AfterFunc(ctx, func() { input.Close() })
	defer stop()
	digest := sha256.New()
	n, err := io.Copy(digest, io.LimitReader(input, size+1))
	return fmt.Sprintf("%x", digest.Sum(nil)), n, err
}

func checkDownloadDestination(dest string) error {
	_, err := os.Lstat(dest)
	if err == nil {
		return fmt.Errorf("a local file already exists at this path")
	}
	if !os.IsNotExist(err) {
		return err
	}
	return nil
}

func (s server) queueDownload(w http.ResponseWriter, r *http.Request) {
	if err := checkSettingsOrigin.Check(r); err != nil {
		http.Error(w, "Use the panel to queue a download", 403)
		return
	}
	var in struct{ Path, LocalPath, Revision string }
	if err := json.NewDecoder(http.MaxBytesReader(w, r.Body, 8192)).Decode(&in); err != nil ||
		!validLibraryPath(in.Path, 4) || (!videoFile(in.Path) && !isCover(path.Base(in.Path)) && !isThumb(path.Base(in.Path)) && !isBackdrop(path.Base(in.Path))) || in.Revision == "" {
		http.Error(w, "Choose a remote media file", 400)
		return
	}
	if in.LocalPath == "" {
		in.LocalPath = in.Path
	}
	remoteParts, localParts := strings.SplitN(in.Path, "/", 4), strings.SplitN(in.LocalPath, "/", 4)
	if !validLibraryPath(in.LocalPath, 4) || remoteParts[0] != localParts[0] || remoteParts[1] != localParts[1] ||
		!sameTitle(remoteParts[2], localParts[2]) || remoteParts[3] != localParts[3] {
		http.Error(w, "Choose the matching local destination", 400)
		return
	}
	dest, err := s.path(in.LocalPath)
	if err == nil {
		err = checkDownloadDestination(dest)
	}
	if err != nil {
		http.Error(w, err.Error(), 409)
		return
	}
	p, err := s.remoteLocation(in.Path)
	if err != nil {
		http.Error(w, err.Error(), 400)
		return
	}
	ctx, cancel := context.WithTimeout(r.Context(), 15*time.Second)
	defer cancel()
	file, err := p.remoteFile(ctx, strings.TrimSuffix(p.Destination, "/"+in.Path))
	if err != nil || file.Revision != in.Revision || file.Bytes <= 0 {
		http.Error(w, "Remote file unavailable or changed. Refresh the folder and try again.", 409)
		return
	}
	parts := strings.Split(in.Path, "/")
	p.Tree, p.Library = parts[0], parts[1]
	job := transferJob{Folder: parts[2], Plan: p, File: file, Download: in.LocalPath}
	if in.Path != in.LocalPath {
		job.RemoteInput = in.Path
	}
	ids, err := s.queue.AddBatch([]jobs.Spec{s.downloadSpec(job)})
	if err != nil {
		http.Error(w, err.Error(), 409)
		return
	}
	respondSubmission(w, ids, map[string]int{"taskID": ids[0]})
}
