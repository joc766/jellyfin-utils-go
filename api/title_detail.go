package main

import (
	"context"
	"log"
	"net/http"
	"os"
	"path"
	"slices"
	"strconv"
	"strings"
	"sync"
	"time"
)

type titleInventory struct {
	Tree           string         `json:"tree"`
	LocalFolder    string         `json:"localFolder"`
	RemoteFolder   string         `json:"remoteFolder"`
	LocalPresent   bool           `json:"localPresent"`
	RemotePresent  bool           `json:"remotePresent"`
	Cleanup        *folderCleanup `json:"cleanup,omitempty"`
	Fingerprint    string         `json:"fingerprint,omitempty"`
	CheckingCopies bool           `json:"checkingCopies,omitempty"`
	LocalError     string         `json:"localError,omitempty"`
	RemoteError    string         `json:"remoteError,omitempty"`
}

type titleSource struct {
	Kind   string  `json:"kind"`
	Path   string  `json:"path,omitempty"`
	FileID string  `json:"fileId,omitempty"`
	Choice *string `json:"choice,omitempty"`
}

type titleFileCopy struct {
	Path string `json:"path"`
	transferFile
}

type titleFile struct {
	ID     string         `json:"id"`
	Tree   string         `json:"tree"`
	Name   string         `json:"name"`
	Local  *titleFileCopy `json:"local,omitempty"`
	Remote *titleFileCopy `json:"remote,omitempty"`
	Check  *uploadMatch   `json:"check,omitempty"`
	Source *titleSource   `json:"source,omitempty"`
}

type titleDetails struct {
	Kind        string           `json:"kind"`
	Folder      string           `json:"folder"`
	Inventories []titleInventory `json:"inventories"`
	Files       []titleFile      `json:"files"`
}

func (s server) titleDetail(w http.ResponseWriter, r *http.Request) {
	if s.catalog == nil {
		http.Error(w, "No library catalog", http.StatusServiceUnavailable)
		return
	}
	query := r.URL.Query()
	kind, folder := query.Get("kind"), query.Get("folder")
	if !validLibraryPath("raw/"+kind+"/"+folder, 3) || strings.Contains(kind+folder, "/") {
		http.Error(w, "Choose a movie or TV title folder", http.StatusBadRequest)
		return
	}
	ctx, cancel := context.WithTimeout(r.Context(), 15*time.Second)
	defer cancel()
	started := time.Now()
	requestID, _ := strconv.ParseUint(r.Header.Get("X-Request-ID"), 10, 64)
	var lookupElapsed, catalogElapsed time.Duration
	var inventoryElapsed [2]time.Duration
	outcome := "failed"
	defer func() {
		log.Printf("title comparison request=%d elapsed=%s folders=%s raw=%s compressed=%s catalog=%s outcome=%s",
			requestID, time.Since(started), lookupElapsed, inventoryElapsed[0], inventoryElapsed[1], catalogElapsed, outcome)
	}()
	fresh := query.Get("freshFolders") == "true"
	var local, remote libraryTitle
	var localErr, remoteErr error
	var cachedRemote bool
	var lookup sync.WaitGroup
	lookup.Go(func() {
		titles, cached, err := s.localTitleFolders(ctx, kind, false, fresh)
		local = matchingLibraryTitle(titles, folder)
		if cached && (local.Folder == "" || s.titleFolderMissing(kind, local)) {
			titles, _, err = s.localTitleFolders(ctx, kind, false, true)
			local = matchingLibraryTitle(titles, folder)
		}
		localErr = err
	})
	lookup.Go(func() {
		titles, cached, err := s.remoteTitleFolders(ctx, kind, fresh)
		remote = matchingLibraryTitle(titles, folder)
		cachedRemote = cached
		if cached && remote.Folder == "" {
			titles, _, err = s.remoteTitleFolders(ctx, kind, true)
			remote = matchingLibraryTitle(titles, folder)
			cachedRemote = false
		}
		remoteErr = err
	})
	lookup.Wait()
	lookupElapsed = time.Since(started)
	details := titleDetails{Kind: kind, Folder: folder, Files: []titleFile{}, Inventories: []titleInventory{
		chooseTitleInventory("raw", folder, local.RawFolder, remote.RawFolder),
		chooseTitleInventory("compressed", folder, local.CompressedFolder, remote.CompressedFolder),
	}}
	ignored := s.ignoredFiles()
	busy := s.titleHasActiveJob(kind, []string{folder, local.RawFolder, local.CompressedFolder})
	for i := range details.Inventories {
		inventory := &details.Inventories[i]
		localFolder := local.RawFolder
		if inventory.Tree == "compressed" {
			localFolder = local.CompressedFolder
		}
		cleanup := s.localFolderCleanup(kind, inventory.Tree, localFolder, ignored)
		if cleanup.Status == cleanupEmpty && busy {
			cleanup.Status = cleanupBusy
		}
		inventory.Cleanup = &cleanup
	}

	// One slow side must not erase the other. Preview both trees independently.
	var previews [2]transferPreview
	var inventoryErrors [2]error
	var pending sync.WaitGroup
	previewTree := func(i int, inventory titleInventory) {
		pending.Go(func() {
			started := time.Now()
			defer func() { inventoryElapsed[i] += time.Since(started) }()
			p, localInventoryErr, remoteLookupErr := s.transferInventory(inventory.LocalFolder, inventory.RemoteFolder, inventory.Tree, kind)
			if localErr != nil {
				localInventoryErr = localErr
			}
			if remoteErr != nil {
				remoteLookupErr = remoteErr
			}
			previews[i], inventoryErrors[i] = s.previewTransfer(ctx, p, inventory.LocalFolder, inventory.RemoteFolder, localInventoryErr, remoteLookupErr, query.Get("compareCopies") == "true")
		})
	}
	for i, inventory := range details.Inventories {
		previewTree(i, inventory)
	}
	pending.Wait()
	// An empty listing for a previously present folder may be an external rename.
	if cachedRemote && slices.ContainsFunc(details.Inventories, func(inventory titleInventory) bool {
		i := 0
		if inventory.Tree == "compressed" {
			i = 1
		}
		return inventory.RemotePresent && previews[i].RemoteError == "" && len(previews[i].Existing) == 0
	}) {
		started := time.Now()
		titles, _, err := s.remoteTitleFolders(ctx, kind, true)
		lookupElapsed += time.Since(started)
		remoteErr = err
		remote = matchingLibraryTitle(titles, folder)
		for i, previous := range details.Inventories {
			localFolder, remoteFolder := local.RawFolder, remote.RawFolder
			if previous.Tree == "compressed" {
				localFolder, remoteFolder = local.CompressedFolder, remote.CompressedFolder
			}
			next := chooseTitleInventory(previous.Tree, folder, localFolder, remoteFolder)
			next.Cleanup = previous.Cleanup
			details.Inventories[i] = next
			if err != nil || next.RemoteFolder != previous.RemoteFolder {
				previewTree(i, next)
			}
		}
		pending.Wait()
	}
	catalogStarted := time.Now()
	outcome = "ok"
	for i, preview := range previews {
		if err := inventoryErrors[i]; err != nil {
			outcome = "failed"
			log.Printf("preview title details: %v", err)
			http.Error(w, "Could not read title details", http.StatusInternalServerError)
			return
		}
		inventory := &details.Inventories[i]
		inventory.LocalError, inventory.RemoteError = preview.LocalError, preview.RemoteError
		if inventory.LocalError != "" || inventory.RemoteError != "" {
			outcome = "partial"
		}
		inventory.CheckingCopies = slices.ContainsFunc(preview.Renamed, func(check uploadMatch) bool { return check.Checking })
		if preview.LocalError == "" && preview.RemoteError == "" {
			inventory.Fingerprint = preview.Fingerprint
		}
		details.Files = append(details.Files, pairTitleFiles(*inventory, kind, preview)...)
	}
	compressedFolder := details.Inventories[1].LocalFolder
	recorded, err := s.catalog.recordedSources(kind, compressedFolder, previews[1].Files, previews[0].Encoded)
	catalogElapsed = time.Since(catalogStarted)
	if err != nil {
		outcome = "failed"
		log.Printf("read title encode lineage: %v", err)
		http.Error(w, "Could not load encode sources", http.StatusInternalServerError)
		return
	}
	details.linkSources(recorded, previews[1].RawSources)
	respond(w, details)
}

func (s server) titleFolderMissing(kind string, title libraryTitle) bool {
	for tree, folder := range map[string]string{"raw": title.RawFolder, "compressed": title.CompressedFolder} {
		if folder != "" {
			dir, err := s.path(path.Join(tree, kind, folder))
			if err == nil {
				_, err = os.Stat(dir)
			}
			if os.IsNotExist(err) {
				return true
			}
		}
	}
	return false
}

func chooseTitleInventory(tree, fallback, local, remote string) titleInventory {
	inventory := titleInventory{Tree: tree, LocalPresent: local != "", RemotePresent: remote != ""}
	if local == "" {
		local = fallback
	}
	if remote == "" {
		remote = fallback
	}
	inventory.LocalFolder, inventory.RemoteFolder = local, remote
	return inventory
}

func pairTitleFiles(inventory titleInventory, kind string, preview transferPreview) []titleFile {
	remote := map[string]*titleFileCopy{}
	for _, file := range preview.Existing {
		remote[file.Name] = &titleFileCopy{path.Join(inventory.Tree, kind, inventory.RemoteFolder, file.Name), file}
	}
	exact := map[string]bool{}
	for _, file := range preview.Files {
		if !file.cachedArtwork() {
			exact[file.Name] = true
		}
	}
	checks := map[string][]uploadMatch{}
	for _, check := range preview.Renamed {
		checks[check.LocalName] = append(checks[check.LocalName], check)
	}
	files := make([]titleFile, 0, len(exact)+len(remote))
	for _, file := range preview.Files {
		if file.cachedArtwork() {
			continue
		}
		row := titleFile{ID: inventory.Tree + "/" + file.Name, Tree: inventory.Tree, Name: file.Name,
			Local: &titleFileCopy{path.Join(inventory.Tree, kind, inventory.LocalFolder, file.Name), file}}
		remoteName := file.Name
		for _, check := range checks[file.Name] {
			exactMatch := remote[file.Name] != nil && check.RemoteName == file.Name
			verifiedRename := remote[file.Name] == nil && check.Verified && !exact[check.RemoteName] && remote[check.RemoteName] != nil
			if exactMatch || verifiedRename {
				remoteName, row.Check = check.RemoteName, &check
				break
			}
		}
		row.Remote = remote[remoteName]
		delete(remote, remoteName)
		files = append(files, row)
	}
	for name, file := range remote {
		files = append(files, titleFile{ID: inventory.Tree + "/" + name, Tree: inventory.Tree, Name: name, Remote: file})
	}
	slices.SortFunc(files, func(a, b titleFile) int { return strings.Compare(a.Name, b.Name) })
	return files
}

func (f titleFile) copy() *titleFileCopy {
	if f.Local != nil {
		return f.Local
	}
	return f.Remote
}

func (f titleFile) sourceKey() string {
	if tag := f.copy().Tag; tag != nil && (tag.Role == "episode" || tag.Role == "feature") {
		return tag.Role + "/" + tag.Label
	}
	return ""
}

func titleStem(name string) string {
	return strings.ToLower(strings.TrimSuffix(name, path.Ext(name)))
}

func (d *titleDetails) linkSources(recorded, selected map[string]string) {
	byPath := map[string]*titleFile{}
	byStem, byRole := map[string]*titleFile{}, map[string]*titleFile{}
	unique := func(index map[string]*titleFile, key string, file *titleFile) {
		if key == "" {
			return
		}
		if _, exists := index[key]; exists {
			index[key] = nil
		} else {
			index[key] = file
		}
	}
	for i := range d.Files {
		file := &d.Files[i]
		if file.Tree != "raw" || !videoFile(file.Name) || numberedPath.MatchString(file.copy().Path) ||
			(file.Local != nil && file.Local.ReadOnly) {
			continue
		}
		if file.Local != nil {
			byPath[file.Local.Path] = file
		}
		unique(byStem, titleStem(file.Name), file)
		unique(byRole, file.sourceKey(), file)
	}
	for i := range d.Files {
		file := &d.Files[i]
		if file.Tree != "compressed" || !videoFile(file.Name) {
			continue
		}
		source := &titleSource{Kind: "none"}
		var match *titleFile
		if raw := recorded[file.copy().Path]; file.Local != nil && raw != "" {
			source.Kind, source.Path, match = "recorded", raw, byPath[raw]
		} else if raw, ok := selected[file.copy().Path]; file.Local != nil && ok {
			source.Kind, source.Path, source.Choice, match = "selected", raw, &raw, byPath[raw]
		} else {
			match = byStem[titleStem(file.Name)]
			if match == nil {
				match = byRole[file.sourceKey()]
			}
			if match != nil {
				source.Kind, source.Path = "assumed", match.copy().Path
			}
		}
		if match != nil {
			source.FileID = match.ID
		}
		file.Source = source
	}
}

// Older versions recorded lineage in the movie workspace, the raw record, or
// job history. Only use an old job if the current output still has its encode
// details. New encodes pin the source directly to each output revision.
func (c *catalog) recordedSources(kind, folder string, files []transferFile, rawRecords map[string]string) (map[string]string, error) {
	root := path.Join("compressed", kind, folder) + "/"
	revisions := make(map[string]string, len(files))
	for _, file := range files {
		revisions[root+file.Name] = file.Revision
	}
	recorded := map[string]string{}
	if kind == "movie" && movieFolder.MatchString(folder) {
		movie, err := c.load(folder)
		if err != nil {
			return nil, err
		}
		for _, file := range movie.Files {
			if file.Options != nil && file.EncodedTo != "" && revisions[file.Output] == file.EncodedTo {
				recorded[file.Output] = file.Raw
			}
		}
	}
	rows, err := c.db.Query(`SELECT substr(location,7), revision, coalesce(raw_source,'')
		FROM file_details WHERE instr(location,?)=1 AND encoding IS NOT NULL`, "local:"+root)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	legacy := map[string]bool{}
	for rows.Next() {
		var output, revision, raw string
		if err := rows.Scan(&output, &revision, &raw); err != nil {
			return nil, err
		}
		if revisions[output] != revision {
			continue
		}
		if raw != "" {
			recorded[output] = raw
		} else if recorded[output] == "" {
			legacy[output] = true
		}
	}
	if err := rows.Err(); err != nil {
		return nil, err
	}
	rows.Close()
	for raw, output := range rawRecords {
		if legacy[output] {
			recorded[output] = raw
			delete(legacy, output)
		}
	}
	if len(legacy) == 0 {
		return recorded, nil
	}
	states, err := c.history(`WHERE ended>0 AND json_extract(state,'$.Status')='completed'
		AND json_extract(state,'$.Media.Options') IS NOT NULL
		AND instr(json_extract(state,'$.Media.Output'),?)=1 ORDER BY id DESC`, root)
	if err != nil {
		return nil, err
	}
	for _, job := range states {
		if legacy[job.Media.Output] {
			recorded[job.Media.Output] = job.Media.Input
			delete(legacy, job.Media.Output)
		}
	}
	return recorded, nil
}
