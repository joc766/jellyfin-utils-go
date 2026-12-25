package main

import (
	"bufio"
	"bytes"
	"context"
	"crypto/rand"
	"crypto/sha256"
	"encoding/json"
	"fmt"
	"io"
	"io/fs"
	"log"
	"net/http"
	"os"
	"os/exec"
	"path"
	"path/filepath"
	"regexp"
	"strconv"
	"strings"
	"time"

	"github.com/joc766/jellyfin-utils-go/ffmpeg"
	"github.com/joc766/jellyfin-utils-go/jobs"
	"github.com/joc766/jellyfin-utils-go/makemkv"
)

type transferFile struct {
	Name, Revision string
	Bytes          int64
	Modified       int64
	CachedPoster   bool
	CachedThumb    bool         `json:",omitempty"`
	CachedBackdrop bool         `json:",omitempty"`
	ReadOnly       bool         `json:",omitempty"`
	Tag            *mediaTag    `json:",omitempty"`
	VMAF           []vmafResult `json:",omitempty"`
	backupStamp    string
}

func (f transferFile) cachedArtwork() bool {
	return f.CachedPoster || f.CachedThumb || f.CachedBackdrop
}

type transferPlan struct {
	Host, User, Destination string
	Tree, Library           string
	Files                   []transferFile
	libraryBase             string
}

type jellyfinLocationError struct{ message string }

func (e jellyfinLocationError) Error() string { return e.message }

type transferSelection struct {
	Name, DestinationName, ReplaceRevision string
}

type transferJob struct {
	Folder      string
	BatchID     string `json:",omitempty"`
	BatchName   string `json:",omitempty"`
	Plan        transferPlan
	File        transferFile
	Choice      transferSelection
	Artwork     []byte `json:",omitempty"` // selected poster pinned for pause and resume
	Download    string `json:",omitempty"` // library-relative destination
	RemoteInput string `json:",omitempty"` // library-relative download source
}

func (s server) transferSpec(job transferJob) jobs.Spec {
	if job.Download != "" {
		return s.downloadSpec(job)
	}
	p, file, choice := job.Plan, job.File, job.Choice
	target := path.Join(p.Destination, path.Dir(file.Name), choice.DestinationName)
	remote := p.Host + ":" + target
	stage := s.transferStage(job.Folder, p, file, target)
	media := &jobs.Media{Input: file.Name, Output: remote, Kind: "transfer",
		BatchID: job.BatchID, BatchName: job.BatchName,
		BrowsePath: path.Join(p.Tree, p.Library, job.Folder, path.Dir(file.Name))}
	if p.Library == "movie" && movieFolder.MatchString(job.Folder) {
		media.Folder = job.Folder
	}
	data, _ := json.Marshal(job)
	spec := jobs.Spec{
		Label: "Transfer · " + job.Folder + " · " + choice.DestinationName,
		Media: media, Targets: []string{"ssh://" + remote}, ResumeData: data,
		Run: func(ctx context.Context, emit func(ffmpeg.ProgressState, *makemkv.Progress)) error {
			if s.catalog != nil {
				defer s.catalog.titleFolders.invalidate()
			}
			return s.sendFile(ctx, job, emit)
		},
		Discard: func(ctx context.Context) error {
			_, err := p.ssh(ctx, nil, `set -eu
if ! [ -e "$1" ] && ! [ -L "$1" ]; then exit 0; fi
`+checkPrivateStage+`
check_stage "$1"
rm -f -- "$1/file"
rmdir -- "$1"
`, stage)
			return err
		},
	}
	if !file.cachedArtwork() {
		spec.Input = filepath.Join(s.root, p.Tree, p.Library, job.Folder, file.Name)
	}
	return spec
}

func (p transferPlan) fingerprint() string {
	data, _ := json.Marshal(p)
	return fmt.Sprintf("%x", sha256.Sum256(data))
}

type transferPreview struct {
	transferPlan
	Encoded                 map[string]string `json:",omitempty"`
	RawSources              map[string]string `json:",omitempty"`
	Fingerprint             string
	Existing                []transferFile
	Renamed                 []uploadMatch `json:",omitempty"`
	LocalError, RemoteError string
}

// Decorate the same inventory used for submission. Capture the fingerprint
// before adding display metadata so both entry points approve identical plans.
func (s server) previewTransfer(ctx context.Context, p transferPlan, folder, remoteFolder string, localErr, remoteErr error, compareCopies bool) (transferPreview, error) {
	result := transferPreview{transferPlan: p, Fingerprint: p.fingerprint(), Existing: []transferFile{}}
	if remoteErr == nil {
		var files []transferFile
		files, remoteErr = p.remoteFiles(ctx)
		if files != nil {
			result.Existing = files
		}
	}
	localDir := path.Join(p.Tree, p.Library, folder)
	if localErr != nil {
		result.LocalError = localErr.Error()
	}
	if remoteErr != nil {
		result.RemoteError = remoteErr.Error()
	}
	if s.catalog == nil {
		return result, nil
	}
	if localErr == nil && remoteErr == nil {
		matches, err := s.renamedUploads(ctx, p, localDir, result.Existing, compareCopies)
		if err != nil {
			log.Printf("could not check renamed uploads: %v", err)
		}
		result.Renamed = matches
	}
	s.catalog.tagFiles("local:"+localDir, p.Library, folder, p.Files)
	s.catalog.tagFiles(remoteKey(p, p.Destination), p.Library, remoteFolder, result.Existing)
	if localErr != nil {
		return result, nil
	}
	if p.Tree == "raw" {
		links, err := s.rawRecords(localDir)
		if err != nil {
			log.Printf("reading encode relationships: %v", err)
		}
		result.Encoded = map[string]string{}
		for _, file := range p.Files {
			if link := links[localDir+"/"+file.Name]; link.Output != "" && link.Revision == file.Revision {
				result.Encoded[link.Path] = link.Output
			}
		}
		return result, nil
	}
	sources, err := s.catalog.rawSourceChoices(localDir, p.Files)
	if err != nil {
		return result, fmt.Errorf("could not load raw source choices: %w", err)
	}
	result.RawSources = sources
	scores, err := s.vmafScores(localDir)
	if err != nil {
		log.Printf("reading VMAF scores: %v", err)
	}
	for i := range p.Files {
		p.Files[i].VMAF = scores[localDir+"/"+p.Files[i].Name]
	}
	return result, nil
}

var sshName = regexp.MustCompile(`^[a-zA-Z0-9_][a-zA-Z0-9_.-]*$`)

func (s server) planTransfer(folder, tree, library string) (transferPlan, error) {
	p, localErr, remoteErr := s.transferInventory(folder, folder, tree, library)
	if localErr != nil {
		return p, localErr
	}
	return p, remoteErr
}

func sameTitle(a, b string) bool {
	if a == b {
		return true
	}
	ma, mb := titleIMDb.FindStringSubmatch(a), titleIMDb.FindStringSubmatch(b)
	return ma != nil && mb != nil && strings.EqualFold(ma[1], mb[1])
}

func (s server) transferInventory(folder, remoteFolder, tree, library string) (transferPlan, error, error) {
	localDir, remoteDir := tree+"/"+library+"/"+folder, tree+"/"+library+"/"+remoteFolder
	if !validLibraryPath(localDir, 3) || !validLibraryPath(remoteDir, 3) ||
		strings.Count(localDir, "/") != 2 || strings.Count(remoteDir, "/") != 2 || !sameTitle(folder, remoteFolder) {
		return transferPlan{}, fmt.Errorf("choose matching movie or TV folders"), nil
	}
	p, remoteErr := s.remoteLocation(remoteDir)
	p.Tree, p.Library, p.Files = tree, library, []transferFile{}
	dir, localErr := s.path(localDir)
	if localErr != nil {
		return p, localErr, remoteErr
	}
	p, localErr = s.collectTransferFiles(p, dir)
	return p, localErr, remoteErr
}

func (s server) remoteLocation(rel string) (transferPlan, error) {
	var p transferPlan
	settings := s.preferences()
	var base string
	for name, field := range map[string]*string{
		"JELLYFIN_HOST": &p.Host, "JELLYFIN_USER": &p.User, "JELLYFIN_BASE": &base,
	} {
		value, err := settings.value(name, os.Getenv(name))
		if err != nil {
			return p, err
		}
		*field = strings.TrimSpace(value)
	}
	if !sshName.MatchString(p.Host) || (p.User != "" && !sshName.MatchString(p.User)) ||
		!path.IsAbs(base) || base == "/" || strings.ContainsAny(base, "\x00\r\n") {
		return p, jellyfinLocationError{"set a Jellyfin SSH host and absolute library base in Settings"}
	}
	p.Destination = path.Join(base, rel)
	p.libraryBase = base
	return p, nil
}

func (s server) collectTransferFiles(p transferPlan, dir string) (transferPlan, error) {
	err := filepath.WalkDir(dir, func(name string, entry fs.DirEntry, err error) error {
		if err != nil {
			if name == dir && os.IsNotExist(err) {
				return nil
			}
			return err
		}
		if name == dir {
			return nil
		}
		if strings.HasPrefix(entry.Name(), ".") {
			if entry.IsDir() {
				return fs.SkipDir
			}
			return nil
		}
		if !entry.Type().IsRegular() {
			return nil
		}
		rel, err := filepath.Rel(dir, name)
		if err != nil {
			return err
		}
		artwork := filepath.Dir(rel) == "." && (isCover(entry.Name()) || isThumb(entry.Name()))
		if strings.ContainsAny(rel, "\r\n") {
			return nil
		}
		info, err := entry.Info()
		if err != nil {
			return err
		}
		p.Files = append(p.Files, transferFile{Name: rel, Revision: revision(info), Bytes: info.Size(), Modified: info.ModTime().UnixMilli(),
			ReadOnly: info.Size() == 0 || (!videoFile(name) && !artwork)})
		return nil
	})
	if err != nil {
		return p, err
	}
	return p, nil
}

func isCover(name string) bool {
	ext := strings.ToLower(filepath.Ext(name))
	stem := strings.ToLower(strings.TrimSuffix(name, filepath.Ext(name)))
	return (stem == "cover" || stem == "poster" || stem == "folder" || strings.HasSuffix(stem, "-poster")) &&
		(ext == ".jpg" || ext == ".jpeg" || ext == ".png" || ext == ".webp")
}

func isBackdrop(name string) bool {
	ext := strings.ToLower(filepath.Ext(name))
	stem := strings.ToLower(strings.TrimSuffix(name, filepath.Ext(name)))
	return (stem == "backdrop" || stem == "fanart") && (ext == ".jpg" || ext == ".jpeg" || ext == ".png" || ext == ".webp")
}

func isThumb(name string) bool {
	ext := strings.ToLower(filepath.Ext(name))
	stem := strings.ToLower(strings.TrimSuffix(name, filepath.Ext(name)))
	return (stem == "thumb" || stem == "thumbnail" || stem == "landscape" || strings.HasSuffix(stem, "-thumb")) &&
		(ext == ".jpg" || ext == ".jpeg" || ext == ".png" || ext == ".webp")
}

func imageExtension(data []byte) string {
	switch http.DetectContentType(data) {
	case "image/jpeg":
		return ".jpg"
	case "image/png":
		return ".png"
	case "image/webp":
		return ".webp"
	}
	return ""
}

func shellQuote(s string) string {
	return "'" + strings.ReplaceAll(s, "'", `'"'"'`) + "'"
}

const sshTransport = "ssh -T -o BatchMode=yes -o ConnectTimeout=8 -o StrictHostKeyChecking=yes -o ServerAliveInterval=10 -o ServerAliveCountMax=2 -o ClearAllForwardings=yes"

func (p transferPlan) sshCommand(ctx context.Context, script string, values ...string) *exec.Cmd {
	args := strings.Fields(sshTransport)[1:]
	if p.User != "" {
		args = append(args, "-l", p.User)
	}
	command := "sh -c " + shellQuote(script) + " sh"
	for _, value := range values {
		command += " " + shellQuote(value)
	}
	cmd := exec.CommandContext(ctx, "ssh", append(args, "--", p.Host, command)...)
	cmd.WaitDelay = 3 * time.Second
	return cmd
}

func (p transferPlan) ssh(ctx context.Context, input io.Reader, script string, values ...string) (string, error) {
	cmd := p.sshCommand(ctx, script, values...)
	cmd.Stdin = input
	var stderr bytes.Buffer
	cmd.Stderr = &stderr
	out, err := cmd.Output()
	if err != nil {
		if ctx.Err() != nil {
			return "", ctx.Err()
		}
		return "", fmt.Errorf("Jellyfin SSH: %w %s", err, strings.TrimSpace(stderr.String()))
	}
	return strings.TrimSuffix(string(out), "\n"), nil
}

const remoteLibraryBaseCheck = `
[ -d "$1" ] && [ -r "$1" ] && [ -x "$1" ] || { echo 'Jellyfin library base unavailable' >&2; exit 1; }
`

const remoteInventory = remotePathCheck + remoteLibraryBaseCheck + `
check_path "$2" "$1"
parent=${2%/*}
while [ "$parent" != "$1" ]; do
  if [ -d "$parent" ] && ! [ -x "$parent" ]; then
    echo 'Jellyfin library folder unavailable' >&2; exit 1
  fi
  parent=${parent%/*}
done
if [ -e "$2" ] && ! [ -d "$2" ]; then
  echo 'The configured destination is not a regular library path.' >&2; exit 1
fi
if [ -d "$2" ]; then
  find "$2" -mindepth 1 -name '.*' -prune -o -type f -printf '%P\0%s\0%T@:%i\0` + remoteBackupStamp + `\0'
fi
`

func (p transferPlan) remoteFiles(ctx context.Context) ([]transferFile, error) {
	dir := path.Dir(p.Destination)
	if p.libraryBase != "" {
		dir = p.libraryBase
	}
	out, err := p.ssh(ctx, nil, remoteInventory, dir, p.Destination)
	if err != nil {
		return nil, err
	}
	return parseRemoteFiles(out)
}

func parseRemoteFiles(out string) ([]transferFile, error) {
	files := []transferFile{}
	if out == "" {
		return files, nil
	}
	fields := strings.Split(strings.TrimSuffix(out, "\x00"), "\x00")
	if len(fields)%4 != 0 {
		return nil, fmt.Errorf("unexpected remote file listing")
	}
	for i := 0; i < len(fields); i += 4 {
		size, err := strconv.ParseInt(fields[i+1], 10, 64)
		if err != nil {
			return nil, fmt.Errorf("invalid remote size for %s", fields[i])
		}
		files = append(files, transferFile{Name: fields[i], Bytes: size, Revision: fields[i+1] + ":" + fields[i+2],
			Modified: remoteModified(fields[i+2]), backupStamp: fields[i+3]})
	}
	return files, nil
}

const checkTransferTarget = `
set -eu
root=$1
dest=$2
expected=$3
staging=${root%/*}
parent=${dest%/*}
while [ "$parent" != "$root" ]; do
  if [ -L "$parent" ] || { [ -e "$parent" ] && ! [ -d "$parent" ]; }; then
    echo 'Destination has a symlink or non-directory parent.' >&2; exit 1
  fi
  parent=${parent%/*}
done
if [ -L "$root" ] || ! [ -d "$root" ] || ! [ -w "$root" ] || ! [ -w "$staging" ]; then
  echo 'The destination library and its parent must exist and be writable.' >&2; exit 1
fi
if [ "$(stat -c %d -- "$root")" != "$(stat -c %d -- "$staging")" ]; then
  echo 'The destination library and staging parent must be on the same filesystem.' >&2; exit 1
fi
check_target() {
  if [ -z "$expected" ]; then
    if [ -e "$dest" ] || [ -L "$dest" ]; then
      echo 'The remote file already exists. Preview again to rename or replace it.' >&2; exit 1
    fi
  elif [ -L "$dest" ] || ! [ -f "$dest" ] || [ "$(find "$dest" -maxdepth 0 -printf '%s:%T@:%i')" != "$expected" ]; then
    echo 'The remote file changed. Preview again before replacing it.' >&2; exit 1
  fi
}
check_target
`

func transferProgress(phase string, sent, size int64, rate float64) ffmpeg.ProgressState {
	return ffmpeg.ProgressState{
		Percent: min(99, 100*float64(sent)/float64(size)), TotalSize: sent,
		TransferBytesPerSecond: rate, TransferTotalBytes: size,
		TransferPhase: phase,
	}
}

var rsyncRate = regexp.MustCompile(`^([0-9.]+)([kKMGT]?)B/s$`)

func scanRsyncProgress(r io.Reader, size, resumed int64, emit func(ffmpeg.ProgressState, *makemkv.Progress)) error {
	scanner := bufio.NewScanner(r)
	scanner.Split(func(data []byte, atEOF bool) (int, []byte, error) {
		if i := bytes.IndexAny(data, "\r\n"); i >= 0 {
			return i + 1, data[:i], nil
		}
		return bufio.ScanLines(data, atEOF)
	})
	starting := true
	for scanner.Scan() {
		fields := strings.Fields(scanner.Text())
		if len(fields) < 4 || !strings.HasSuffix(fields[1], "%") {
			continue
		}
		sent, err := strconv.ParseInt(strings.ReplaceAll(fields[0], ",", ""), 10, 64)
		match := rsyncRate.FindStringSubmatch(fields[2])
		if err != nil || match == nil {
			continue
		}
		rate, err := strconv.ParseFloat(match[1], 64)
		if err == nil {
			if starting && sent == resumed {
				continue
			}
			starting = false
			units := map[string]float64{"": 1, "K": 1 << 10, "M": 1 << 20, "G": 1 << 30, "T": 1 << 40}
			emit(transferProgress("uploading", sent, size, rate*units[strings.ToUpper(match[2])]), nil)
		}
	}
	return scanner.Err()
}

func (s server) transferSource(job transferJob) (io.ReadCloser, error) {
	folder, p, item := job.Folder, job.Plan, job.File
	if item.cachedArtwork() {
		data := job.Artwork
		var err error
		if item.CachedBackdrop {
			data, err = s.cachedBackdrop(folder)
		} else if len(data) == 0 {
			data, err = s.cachedPoster(folder)
		}
		if err != nil {
			return nil, err
		}
		if fmt.Sprintf("%x", sha256.Sum256(data)) != item.Revision {
			return nil, fmt.Errorf("cached artwork changed; preview the transfer again")
		}
		return io.NopCloser(bytes.NewReader(data)), nil
	}
	rel := filepath.Join(p.Tree, p.Library, folder, item.Name)
	version, _, err := s.fileVersion(rel)
	if err != nil || version != item.Revision {
		return nil, fmt.Errorf("%s changed; preview the transfer again", item.Name)
	}
	return os.Open(filepath.Join(s.root, rel))
}

const checkPrivateStage = `
check_stage() {
  if [ -L "$1" ] || ! [ -d "$1" ] || [ "$(stat -c %u -- "$1")" != "$(id -u)" ]; then
    echo 'Upload staging directory is not private.' >&2; exit 1
  fi
  # A shared library parent can pass down setgid without granting access.
  case "$(stat -c %a -- "$1")" in
    700|2700) ;;
    *) echo 'Upload staging directory is not private.' >&2; exit 1 ;;
  esac
  if [ -L "$1/file" ] || { [ -e "$1/file" ] && ! [ -f "$1/file" ]; }; then
    echo 'Upload staging file is not a regular file.' >&2; exit 1
  fi
}
`

func (s server) sendFile(ctx context.Context, job transferJob, emit func(ffmpeg.ProgressState, *makemkv.Progress)) error {
	folder, p, file, choice := job.Folder, job.Plan, job.File, job.Choice
	root := path.Dir(p.Destination)
	target := path.Join(p.Destination, path.Dir(file.Name), choice.DestinationName)
	stage := s.transferStage(folder, p, file, target)
	localDir := path.Join(p.Tree, p.Library, folder)
	local := path.Join(localDir, file.Name)
	var original backupEntry
	if !file.cachedArtwork() {
		original, _ = s.localCopyEntry(local)
	}
	emit(transferProgress("checking", 0, file.Bytes, 0), nil)
	partial, err := p.ssh(ctx, nil, checkTransferTarget+checkPrivateStage+`
if ! mv --help | grep -q -- --no-copy; then
  echo 'The destination needs GNU mv with --no-copy for safe publication.' >&2; exit 1
fi
command -v sha256sum >/dev/null
command -v rsync >/dev/null
if ! [ -e "$4" ] && ! [ -L "$4" ]; then mkdir -m 700 -- "$4"; fi
check_stage "$4"
if [ -f "$4/file" ]; then stat -c %s -- "$4/file"; else echo 0; fi
`, root, target, choice.ReplaceRevision, stage)
	if err != nil {
		return err
	}
	resumed, err := strconv.ParseInt(partial, 10, 64)
	if err != nil || resumed < 0 {
		return fmt.Errorf("invalid size of partial upload")
	}
	phase := "starting"
	if resumed > 0 {
		phase = "resuming"
	}
	emit(transferProgress(phase, min(resumed, file.Bytes), file.Bytes, 0), nil)
	verified, err := s.sendTransferFile(ctx, job, stage, resumed, emit)
	if err != nil {
		return err
	}
	emit(transferProgress("publishing", file.Bytes, file.Bytes, 0), nil)
	published, err := p.ssh(ctx, nil, checkTransferTarget+`
umask 002
mkdir -p -- "${dest%/*}"
revision=$(find "$4/file" -maxdepth 0 -printf '%s:%T@:%i')
check_verified_stage() {
  stamp=$(find "$1" -maxdepth 0 -type f -printf '`+remoteBackupStamp+`')
  if [ "$stamp" != "$2" ]; then
    echo 'The staged file changed after verification.' >&2; exit 1
  fi
}
if [ -n "$expected" ]; then
  check_verified_stage "$4/file" "$5"
  backup=$(mktemp -d -- "$staging/.media-manager-replaced.XXXXXXXXXX")
  ln -- "$dest" "$backup/${dest##*/}"
  check_target
  check_verified_stage "$4/file" "$5"
  mv --no-copy -fT -- "$4/file" "$dest"
else
  check_verified_stage "$4/file" "$5"
  mv --no-copy -nT -- "$4/file" "$dest"
  if [ -e "$4/file" ]; then echo 'The remote file already exists.' >&2; exit 1; fi
fi
printf '%s\n' "$revision"
find "$dest" -maxdepth 0 -type f -printf '%s:%T@:%i\n`+remoteBackupStamp+`' || :
`, root, target, choice.ReplaceRevision, stage, verified.stamp)
	if err == nil {
		cleanup, cancel := context.WithTimeout(context.Background(), 12*time.Second)
		defer cancel()
		publishedRevision, observed, _ := strings.Cut(published, "\n")
		finalRevision, stamp, _ := strings.Cut(observed, "\n")
		if !file.cachedArtwork() {
			if publishedRevision == finalRevision && stamp != "" && original.Type == "f" && original.Bytes == file.Bytes {
				current, statErr := s.localCopyEntry(local)
				if statErr == nil && current == original {
					check := fileCopyCheck{
						LocalName: file.Name, RemoteName: path.Join(path.Dir(file.Name), choice.DestinationName),
						LocalStamp: original.Revision, RemoteStamp: stamp, Checksum: verified.checksum, Verified: true,
					}
					if err := s.catalog.saveCopyCheck(cleanup, p, p.Destination, localDir, check); err != nil {
						log.Printf("could not record verified upload: %v", err)
					}
				}
			}
			details, metadataErr := s.localDetails(local, file.Revision)
			if metadataErr == nil {
				metadataErr = s.catalog.saveFileDetails(remoteKey(p, target), publishedRevision, details.Probe, details.Encoding)
			}
			if metadataErr != nil {
				log.Printf("could not record uploaded media details: %v", metadataErr)
			}
		}
		if _, err := p.ssh(cleanup, nil, `rmdir -- "$1"`, stage); err != nil {
			log.Printf("Could not remove empty transfer staging folder %s: %v", stage, err)
		}
	}
	return err
}

func (s server) transferStage(folder string, p transferPlan, file transferFile, target string) string {
	key, _ := json.Marshal([]string{s.root, folder, p.Tree, p.Library, file.Name, file.Revision, target})
	return path.Join(path.Dir(path.Dir(p.Destination)), fmt.Sprintf(".media-manager-upload.%x", sha256.Sum256(key)))
}

type verifiedUpload struct {
	checksum, stamp string
}

func (s server) sendTransferFile(ctx context.Context, job transferJob, stage string, resumed int64, emit func(ffmpeg.ProgressState, *makemkv.Progress)) (verifiedUpload, error) {
	folder, p, file := job.Folder, job.Plan, job.File
	src, err := s.transferSource(job)
	if err != nil {
		return verifiedUpload{}, err
	}
	defer src.Close()
	local := filepath.Join(s.root, p.Tree, p.Library, folder, file.Name)
	if file.cachedArtwork() {
		tmp, err := os.CreateTemp("", "media-manager-artwork-*")
		if err != nil {
			return verifiedUpload{}, err
		}
		local = tmp.Name()
		defer os.Remove(local)
		_, err = io.Copy(tmp, src)
		closeErr := tmp.Close()
		if err != nil {
			return verifiedUpload{}, err
		}
		if closeErr != nil {
			return verifiedUpload{}, closeErr
		}
	}
	dest := path.Join(stage, "file")
	err = runRsync(ctx, local, p.rsyncPath(dest), file.Bytes, resumed, emit)
	if err != nil {
		return verifiedUpload{}, fmt.Errorf("%s: %w", file.Name, err)
	}
	emit(transferProgress("verifying", file.Bytes, file.Bytes, 0), nil)
	digest, sent, err := localChecksum(ctx, local, file.Bytes)
	if err != nil {
		return verifiedUpload{}, err
	}
	out, err := p.ssh(ctx, nil, `set -eu
revision() { find "$1" -maxdepth 0 -type f -printf '`+remoteBackupStamp+`'; }
stamp=$(revision "$1")
test -n "$stamp"
sum=$(sha256sum < "$1")
if [ "$(revision "$1")" != "$stamp" ]; then
  echo 'The staged file changed during verification.' >&2; exit 1
fi
printf '%s\n%s' "${sum%% *}" "$stamp"
`, dest)
	if err != nil {
		return verifiedUpload{}, err
	}
	hash, stamp, _ := strings.Cut(out, "\n")
	if sent != file.Bytes || hash != digest || stamp == "" {
		// An equal-size invalid partial is skipped by append-verify. Clear
		// it so the next retry starts cleanly.
		if _, err := p.ssh(ctx, nil, `rm -f -- "$1"`, dest); err != nil {
			return verifiedUpload{}, err
		}
		return verifiedUpload{}, fmt.Errorf("remote checksum did not match for %s; retry the upload", file.Name)
	}
	check, err := s.transferSource(job)
	if err != nil {
		return verifiedUpload{}, err
	}
	return verifiedUpload{digest, stamp}, check.Close()
}

func (s server) transfer(w http.ResponseWriter, r *http.Request) {
	if err := checkSettingsOrigin.Check(r); err != nil {
		http.Error(w, "Use the panel to send a movie", 403)
		return
	}
	var in struct {
		BatchName                                        string
		Folder, RemoteFolder, Fingerprint, Tree, Library string
		Files                                            []transferSelection
		CompareCopies                                    bool
	}
	if err := json.NewDecoder(http.MaxBytesReader(w, r.Body, 65536)).Decode(&in); err != nil {
		http.Error(w, "Invalid transfer request", 400)
		return
	}
	if in.RemoteFolder == "" {
		in.RemoteFolder = in.Folder
	}
	p, localErr, remoteErr := s.transferInventory(in.Folder, in.RemoteFolder, in.Tree, in.Library)
	if r.URL.Path == "/movies/transfer/preview" {
		if p.Tree == "" {
			http.Error(w, localErr.Error(), 400)
			return
		}
		ctx, cancel := context.WithTimeout(r.Context(), 15*time.Second)
		defer cancel()
		result, err := s.previewTransfer(ctx, p, in.Folder, in.RemoteFolder, localErr, remoteErr, in.CompareCopies)
		if err != nil {
			log.Print(err)
			http.Error(w, "Could not load raw source choices", 500)
			return
		}
		respond(w, result)
		return
	}
	if localErr != nil {
		http.Error(w, localErr.Error(), 400)
		return
	}
	if remoteErr != nil {
		http.Error(w, remoteErr.Error(), 400)
		return
	}
	if in.Fingerprint != p.fingerprint() {
		http.Error(w, "Files or destination changed; preview again", 409)
		return
	}
	if len(in.Files) == 0 || len(in.Files) > 64 {
		http.Error(w, "Select between 1 and 64 files", 400)
		return
	}
	available := make(map[string]transferFile, len(p.Files))
	for _, file := range p.Files {
		available[file.Name] = file
	}
	specs := make([]jobs.Spec, 0, len(in.Files))
	batchID := ""
	if in.BatchName != "" {
		batchID = rand.Text()
	}
	for _, choice := range in.Files {
		file, ok := available[choice.Name]
		name := choice.DestinationName
		if !ok || file.ReadOnly || name == "" || len(name) > 255 || strings.HasPrefix(name, ".") ||
			strings.ContainsAny(name, "/\\\r\n\x00") || !strings.EqualFold(path.Ext(name), path.Ext(file.Name)) {
			http.Error(w, "Select a listed file and use a valid filename with the original extension", 400)
			return
		}
		plan := p
		plan.Files = nil
		specs = append(specs, s.transferSpec(transferJob{Folder: in.Folder, Plan: plan, File: file, Choice: choice,
			BatchID: batchID, BatchName: in.BatchName}))
	}
	ids, err := s.queue.AddBatch(specs)
	if err != nil {
		http.Error(w, err.Error(), 409)
		return
	}
	respondSubmission(w, ids, map[string]any{"taskID": ids[0], "taskIDs": ids})
}
