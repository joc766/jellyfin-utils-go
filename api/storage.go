package main

import (
	"context"
	"errors"
	"fmt"
	"math"
	"net/http"
	"strconv"
	"strings"
	"syscall"
	"time"
)

type storageStats struct {
	Total, Available uint64
}

func localStorage(root string) (storageStats, error) {
	var stat syscall.Statfs_t
	if err := syscall.Statfs(root, &stat); err != nil || stat.Blocks == 0 {
		return storageStats{}, fmt.Errorf("media storage unavailable")
	}
	block := uint64(stat.Bsize)
	return storageStats{Total: uint64(stat.Blocks) * block, Available: uint64(stat.Bavail) * block}, nil
}

// parseRemoteStorage reads GNU stat's "%b %a %S" filesystem output.
func parseRemoteStorage(out string) (storageStats, error) {
	fields := strings.Fields(out)
	if len(fields) != 3 {
		return storageStats{}, fmt.Errorf("unexpected remote storage statistics")
	}
	blocks, blocksErr := strconv.ParseUint(fields[0], 10, 64)
	available, availableErr := strconv.ParseUint(fields[1], 10, 64)
	size, sizeErr := strconv.ParseUint(fields[2], 10, 64)
	if err := errors.Join(blocksErr, availableErr, sizeErr); err != nil ||
		blocks == 0 || size == 0 || available > blocks || blocks > math.MaxUint64/size {
		return storageStats{}, fmt.Errorf("invalid remote storage statistics")
	}
	return storageStats{Total: blocks * size, Available: available * size}, nil
}

func (p transferPlan) remoteStorage(ctx context.Context) (storageStats, error) {
	out, err := p.ssh(ctx, nil, `set -eu
if [ -L "$1" ] || ! [ -d "$1" ]; then
  echo 'The configured Jellyfin library path is not an accessible directory.' >&2; exit 1
fi
stat -f -c '%b %a %S' -- "$1"
`, p.Destination)
	if err != nil {
		return storageStats{}, err
	}
	return parseRemoteStorage(out)
}

func (s server) storage(w http.ResponseWriter, r *http.Request) {
	if r.URL.Query().Get("side") == "remote" {
		s.remoteStorageStats(w, r)
		return
	}
	stats, err := localStorage(s.root)
	if err != nil {
		http.Error(w, "Media storage unavailable", http.StatusServiceUnavailable)
		return
	}
	respond(w, map[string]uint64{"total": stats.Total, "available": stats.Available})
}

func (s server) remoteStorageStats(w http.ResponseWriter, r *http.Request) {
	if s.preferences() == nil {
		http.Error(w, "Jellyfin storage is not configured", http.StatusServiceUnavailable)
		return
	}
	p, err := s.remoteLocation("")
	if err != nil {
		http.Error(w, "Set the Jellyfin destination in Settings", http.StatusServiceUnavailable)
		return
	}
	ctx, cancel := context.WithTimeout(r.Context(), 10*time.Second)
	defer cancel()
	stats, err := p.remoteStorage(ctx)
	if err != nil {
		http.Error(w, "Jellyfin storage unavailable", http.StatusServiceUnavailable)
		return
	}
	respond(w, map[string]uint64{"total": stats.Total, "available": stats.Available})
}
