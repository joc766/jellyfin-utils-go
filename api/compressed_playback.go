package main

import (
	"context"
	"fmt"
	"io"
	"mime"
	"net/http"
	"os"
	"path"
	"strconv"
	"strings"
	"time"
)

func (s server) playCompressed(w http.ResponseWriter, r *http.Request) {
	query := r.URL.Query()
	rel, side, expected := query.Get("path"), query.Get("side"), query.Get("revision")
	if !validLibraryPath(rel, 4) || !strings.HasPrefix(rel, "compressed/") || !videoFile(rel) ||
		(side != "local" && side != "remote") {
		http.Error(w, "Choose a compressed video", http.StatusBadRequest)
		return
	}
	ext := strings.ToLower(path.Ext(rel))
	contentType := mime.TypeByExtension(ext)
	switch {
	case ext == ".mp4":
		contentType = "video/mp4"
	case ext == ".mkv":
		contentType = "video/x-matroska"
	case contentType == "":
		contentType = "application/octet-stream"
	}
	w.Header().Set("Cache-Control", "no-store")
	if side == "remote" {
		s.playRemoteCompressed(w, r, rel, expected, contentType)
		return
	}
	name, err := s.input(rel)
	if err != nil {
		http.Error(w, "Local video unavailable", http.StatusNotFound)
		return
	}
	file, err := os.Open(name)
	if err != nil {
		http.Error(w, "Local video unavailable", http.StatusNotFound)
		return
	}
	defer file.Close()
	info, err := file.Stat()
	if err != nil || !info.Mode().IsRegular() {
		http.Error(w, "Local video unavailable", http.StatusNotFound)
		return
	}
	if expected != "" && expected != revision(info) {
		http.Error(w, "File changed. Reopen the file details.", http.StatusConflict)
		return
	}
	w.Header().Set("Content-Type", contentType)
	http.ServeContent(w, r, path.Base(rel), info.ModTime(), file)
}

func (s server) playRemoteCompressed(w http.ResponseWriter, r *http.Request, rel, expected, contentType string) {
	p, err := s.remoteLocation(rel)
	if err != nil {
		http.Error(w, err.Error(), http.StatusServiceUnavailable)
		return
	}
	base := strings.TrimSuffix(p.Destination, "/"+rel)
	probeCtx, cancel := context.WithTimeout(r.Context(), 10*time.Second)
	file, err := p.remoteFile(probeCtx, base)
	cancel()
	if err != nil {
		http.Error(w, "Jellyfin video unavailable", http.StatusBadGateway)
		return
	}
	if expected != "" && expected != file.Revision {
		http.Error(w, "File changed. Reopen the file details.", http.StatusConflict)
		return
	}
	reader := &remoteVideo{ctx: r.Context(), plan: p, base: base, file: file}
	defer reader.close()
	w.Header().Set("Content-Type", contentType)
	http.ServeContent(w, r, file.Name, time.UnixMilli(file.Modified), reader)
}

// ServeContent works out the HTTP byte ranges. Open an SSH stream only when
// it actually reads, starting at the byte offset it requested.
type remoteVideo struct {
	ctx    context.Context
	plan   transferPlan
	base   string
	file   transferFile
	offset int64
	pipe   io.ReadCloser
	stop   func()
}

func (v *remoteVideo) Seek(offset int64, whence int) (int64, error) {
	switch whence {
	case io.SeekStart:
	case io.SeekCurrent:
		offset += v.offset
	case io.SeekEnd:
		offset += v.file.Bytes
	default:
		return 0, fmt.Errorf("invalid seek")
	}
	if offset < 0 || offset > v.file.Bytes {
		return 0, fmt.Errorf("seek outside video")
	}
	if offset != v.offset {
		v.close()
		v.offset = offset
	}
	return offset, nil
}

func (v *remoteVideo) Read(buf []byte) (int, error) {
	if v.offset >= v.file.Bytes {
		return 0, io.EOF
	}
	if v.pipe == nil {
		ctx, cancel := context.WithCancel(v.ctx)
		cmd := v.plan.sshCommand(ctx, remotePathCheck+`
check_path "$1" "$2"
test -f "$1"
test "$(find "$1" -maxdepth 0 -printf '%s:%T@:%i')" = "$3"
exec dd if="$1" bs=256K iflag=skip_bytes skip="$4" status=none
`, v.plan.Destination, v.base, v.file.Revision, strconv.FormatInt(v.offset, 10))
		pipe, err := cmd.StdoutPipe()
		if err != nil {
			cancel()
			return 0, err
		}
		if err := cmd.Start(); err != nil {
			cancel()
			pipe.Close()
			return 0, err
		}
		v.pipe = pipe
		v.stop = func() {
			cancel()
			pipe.Close()
			_ = cmd.Wait()
		}
	}
	n, err := v.pipe.Read(buf[:min(int64(len(buf)), v.file.Bytes-v.offset)])
	v.offset += int64(n)
	return n, err
}

func (v *remoteVideo) close() {
	if v.stop != nil {
		v.stop()
		v.stop, v.pipe = nil, nil
	}
}
