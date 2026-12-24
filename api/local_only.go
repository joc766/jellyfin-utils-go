package main

import (
	"context"
	"net/http"
	"path"
	"strings"
	"time"
)

type missingVideos struct {
	Raw, Compressed int
}

func (s server) localOnlyTitles(w http.ResponseWriter, r *http.Request) {
	kind := r.URL.Query().Get("kind")
	if kind != "movie" && kind != "tv" {
		http.Error(w, "Choose a library type", 400)
		return
	}
	result, err := s.missingLocalVideos(r.Context(), kind)
	if err != nil {
		http.Error(w, err.Error(), 502)
		return
	}
	respond(w, result)
}

func (s server) missingLocalVideos(ctx context.Context, kind string) (map[string]missingVideos, error) {
	result := map[string]missingVideos{}
	local, err := s.localLibraryTitles(kind, false)
	if err != nil || len(local) == 0 {
		return result, err
	}
	mergeLibraryTitles(local)
	p, err := s.remoteLocation("")
	if err != nil {
		return nil, err
	}
	ctx, cancel := context.WithTimeout(ctx, 15*time.Second)
	defer cancel()
	files, err := p.libraryInventory(ctx, kind)
	if err != nil {
		return nil, err
	}
	return s.compareLibrary(ctx, kind, p, files, local)
}

func (p transferPlan) libraryInventory(ctx context.Context, kind string) ([]transferFile, error) {
	// Read both trees in one SSH request. Folder records preserve the normal
	// title matching rules even for artwork-only or empty directories.
	out, err := p.ssh(ctx, nil, remotePathCheck+`
[ -d "$1" ] && [ -r "$1" ] && [ -x "$1" ] || { echo 'Jellyfin library base is unavailable' >&2; exit 1; }
for tree in raw compressed; do
  dir=$1/$tree/$2
  check_path "$dir" "$1"
  [ -d "$dir" ] || continue
  for folder in "$dir"/*; do
    [ -d "$folder" ] && [ ! -L "$folder" ] || continue
    prefix=$tree/${folder##*/}
    printf '%s/\0%s\0%s\0%s\0' "$prefix" 0 '' ''
  done
  find "$dir" -mindepth 1 -name '.*' -prune -o -type f -printf "$tree/"'%P\0%s\0%T@:%i\0`+remoteBackupStamp+`\0'
done
`, p.Destination, kind)
	if err != nil {
		return nil, err
	}
	return parseRemoteFiles(out)
}

func (s server) compareLibrary(ctx context.Context, kind string, p transferPlan, files []transferFile, local map[string]libraryTitle) (map[string]missingVideos, error) {
	result := map[string]missingVideos{}
	remote := map[string]libraryTitle{}
	byFolder := map[string][]transferFile{}
	for _, file := range files {
		tree, rest, _ := strings.Cut(file.Name, "/")
		folder, name, ok := strings.Cut(rest, "/")
		if !ok {
			continue
		}
		if name == "" {
			addLibraryFolder(remote, tree, kind, folder, "", "", false, false, nil)
		} else {
			file.Name = name
			key := path.Join(tree, kind, folder)
			byFolder[key] = append(byFolder[key], file)
		}
	}
	mergeLibraryTitles(remote)
	for name, entry := range local {
		match := matchingLibraryTitle(remote, name)
		var missing missingVideos
		for _, pair := range []struct {
			tree, local, remote string
			count               *int
		}{
			{"raw", entry.RawFolder, match.RawFolder, &missing.Raw},
			{"compressed", entry.CompressedFolder, match.CompressedFolder, &missing.Compressed},
		} {
			if pair.local == "" {
				continue
			}
			localDir := path.Join(pair.tree, kind, pair.local)
			remoteName := pair.remote
			if remoteName == "" {
				remoteName = name
			}
			remoteDir := path.Join(pair.tree, kind, remoteName)
			dir, err := s.path(localDir)
			if err != nil {
				return nil, err
			}
			inventory, err := s.collectTransferFiles(transferPlan{}, dir)
			if err != nil {
				return nil, err
			}
			count, err := s.countMissingVideos(ctx, p, localDir, remoteDir, inventory.Files, byFolder[remoteDir])
			if err != nil {
				return nil, err
			}
			*pair.count = count
		}
		if missing.Raw+missing.Compressed > 0 {
			result[name] = missing
		}
	}
	return result, nil
}

func matchingLibraryTitle(titles map[string]libraryTitle, name string) libraryTitle {
	if title, ok := titles[name]; ok {
		return title
	}
	var match libraryTitle
	for _, title := range titles {
		if title.RawFolder == name || title.CompressedFolder == name {
			return title
		}
	}
	for _, title := range titles {
		if sameTitle(title.Folder, name) {
			if match.Folder != "" {
				return libraryTitle{}
			}
			match = title
		}
	}
	return match
}

func (s server) countMissingVideos(ctx context.Context, p transferPlan, localDir, remoteDir string, local, remote []transferFile) (int, error) {
	onJellyfin := make(map[string]transferFile, len(remote))
	for _, file := range remote {
		onJellyfin[file.Name] = file
	}
	remaining := map[string]bool{}
	localNames := map[string]bool{}
	for _, file := range local {
		localNames[file.Name] = true
		if _, ok := onJellyfin[file.Name]; !ok && !file.ReadOnly && videoFile(file.Name) {
			remaining[file.Name] = true
		}
	}
	if len(remaining) == 0 || len(remote) == 0 {
		return len(remaining), nil
	}
	checks, err := s.catalog.copyChecks(ctx, p, path.Join(p.Destination, remoteDir), localDir)
	if err != nil {
		return 0, err
	}
	for _, check := range checks {
		file, exists := onJellyfin[check.RemoteName]
		if !remaining[check.LocalName] || !exists || localNames[check.RemoteName] || !check.Verified ||
			check.RemoteStamp != file.backupStamp {
			continue
		}
		entry, err := s.localCopyEntry(path.Join(localDir, check.LocalName))
		if err == nil && entry.Type == "f" && entry.Revision == check.LocalStamp {
			delete(remaining, check.LocalName)
			delete(onJellyfin, check.RemoteName)
		}
	}
	return len(remaining), nil
}
