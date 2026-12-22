package main

import (
	"context"
	"database/sql"
	"fmt"
	"log"
	"path"
	"regexp"
	"strconv"
	"strings"
	"time"
)

type mediaTag struct {
	Role, Label     string
	Version         string `json:",omitempty"`
	Season, Episode *int   `json:",omitempty"`
	Height          int    `json:",omitempty"`
}

func saveMediaTag(db interface {
	Exec(string, ...any) (sql.Result, error)
}, location, revision string, tag *mediaTag) error {
	_, err := db.Exec(`INSERT OR REPLACE INTO media_tags(location,revision,role,label,season,episode,height,version_tag)
		VALUES(?,?,?,?,?,?,?,?)`, location, revision, tag.Role, tag.Label, tag.Season, tag.Episode, tag.Height, tag.Version)
	return err
}

var (
	heightSuffix = regexp.MustCompile(`(?i)[ ._-]+([1-9][0-9]{2,3})p$`)
	episodeCode  = regexp.MustCompile(`(?i)(?:^|[ ._-])S([0-9]{1,3})E([0-9]{1,4})(?:$|[ ._-])`)
	titleNumber  = regexp.MustCompile(`(?i)^Title [0-9]+$`)
	ripNumber    = regexp.MustCompile(`(?i)_t([0-9]+)$`)
	trailerName  = regexp.MustCompile(`(?i)(?:^|[ ._-])trailer$`)
)

func inferTag(kind, folder, name string) *mediaTag {
	base := path.Base(name)
	switch {
	case isCover(base):
		return &mediaTag{Role: "poster", Label: "Poster"}
	case isThumb(base):
		return &mediaTag{Role: "thumb", Label: "Thumbnail"}
	case isBackdrop(base):
		return &mediaTag{Role: "backdrop", Label: "Backdrop"}
	case !videoFile(base):
		return nil
	}
	stem := strings.TrimSuffix(base, path.Ext(base))
	tag := &mediaTag{Role: "video"}
	mainName := strings.TrimSpace(titleIMDb.ReplaceAllString(folder, ""))
	if suffix := strings.LastIndex(stem, " - "); suffix >= 0 {
		prefix, version := stem[:suffix], stem[suffix+3:]
		// The title itself can contain " - ". Match the full canonical
		// name first so its existing punctuation is never stripped.
		for _, main := range []string{folder, mainName} {
			if len(stem) > len(main)+3 && strings.EqualFold(stem[:len(main)+3], main+" - ") {
				prefix, version = stem[:len(main)], stem[len(main)+3:]
				break
			}
		}
		if sameTitle(prefix, folder) || strings.EqualFold(prefix, mainName) ||
			(kind == "tv" && episodeCode.MatchString(prefix)) {
			if validVersionTag(version) {
				stem, tag.Version = prefix, version
			}
		}
	}
	if m := heightSuffix.FindStringSubmatch(stem); m != nil {
		tag.Height, _ = strconv.Atoi(m[1])
		stem = strings.TrimSuffix(stem, m[0])
	} else if m := heightSuffix.FindStringSubmatch(" " + tag.Version); m != nil {
		tag.Height, _ = strconv.Atoi(m[1])
	}
	dir := strings.ToLower(path.Dir(name))
	switch {
	case dir == "extras" || dir == "featurettes" || dir == "special features" || dir == "behind the scenes":
		tag.Role, tag.Label = "extra", "Special feature · "+stem
	case dir == "trailers" || trailerName.MatchString(stem) && !strings.EqualFold(stem, folder):
		tag.Role, tag.Label = "trailer", "Trailer"
	case kind == "tv" && episodeCode.MatchString(stem):
		m := episodeCode.FindStringSubmatch(stem)
		season, _ := strconv.Atoi(m[1])
		episode, _ := strconv.Atoi(m[2])
		tag.Role, tag.Label = "episode", fmt.Sprintf("S%02dE%02d", season, episode)
		tag.Season, tag.Episode = &season, &episode
	case kind == "movie" && dir == "." && (sameTitle(stem, folder) || strings.EqualFold(stem, mainName)):
		tag.Role, tag.Label = "feature", "Main feature"
	case kind == "movie" && strings.EqualFold(stem, folder+".old"):
		tag.Role, tag.Label = "previous", "Main feature · Previous version"
	case titleNumber.MatchString(stem):
		tag.Role, tag.Label = "title", stem
		if discNumber(path.Dir(name)) > 0 {
			tag.Label = path.Dir(name) + " · " + stem
		}
	case ripNumber.MatchString(stem):
		tag.Role, tag.Label = "title", "Title "+ripNumber.FindStringSubmatch(stem)[1]
	default:
		tag.Label = strings.TrimSpace(titleIMDb.ReplaceAllString(stem, ""))
		if tag.Label == "" {
			tag.Label = "Video"
		}
	}
	return tag
}

// The current inventory determines membership. A cached tag or probe is
// reusable only for the same file revision at the same storage location.
func (c *catalog) tagFiles(root, kind, folder string, files []transferFile) {
	if len(files) == 0 {
		return
	}
	tx, err := c.db.Begin()
	if err != nil {
		log.Print(err)
		return
	}
	defer tx.Rollback()
	for i := range files {
		f := &files[i]
		key := root + "/" + f.Name
		var t mediaTag
		err = tx.QueryRow(`SELECT role,label,season,episode,height,version_tag FROM media_tags WHERE location=? AND revision=? AND version_tag IS NOT NULL`, key, f.Revision).Scan(&t.Role, &t.Label, &t.Season, &t.Episode, &t.Height, &t.Version)
		cached := err == nil
		if !cached && err != sql.ErrNoRows {
			log.Print(err)
			return
		}
		f.Tag = &t
		if !cached {
			f.Tag = inferTag(kind, folder, f.Name)
			if f.Tag == nil {
				continue
			}
		}
		if f.Tag.Height == 0 && videoFile(f.Name) {
			var height int
			e := tx.QueryRow(`SELECT json_extract(s.value,'$.height') FROM file_details d,json_each(d.probe,'$.streams') s
				WHERE d.location=? AND d.revision=? AND json_extract(s.value,'$.codec_type')='video' AND json_extract(s.value,'$.height')>0 LIMIT 1`, key, f.Revision).Scan(&height)
			if e == nil {
				f.Tag.Height = height
			} else if e != sql.ErrNoRows {
				log.Print(e)
			}
			if cached && height == 0 {
				continue
			}
		} else if cached {
			continue
		}
		if err = saveMediaTag(tx, key, f.Revision, f.Tag); err != nil {
			log.Print(err)
			return
		}
	}
	if err = tx.Commit(); err != nil {
		log.Print(err)
	}
}

func (s server) backfillTags(ctx context.Context) {
	ctx, cancel := context.WithTimeout(ctx, 10*time.Minute)
	defer cancel()
	for _, kind := range []string{"movie", "tv"} {
		for _, tree := range []string{"raw", "compressed"} {
			root := tree + "/" + kind
			dir, err := s.path(root)
			if err != nil {
				log.Print(err)
				continue
			}
			inv, err := s.collectTransferFiles(transferPlan{}, dir)
			if err != nil {
				log.Print(err)
				continue
			}
			s.catalog.tagLibrary("local:"+root, kind, inv.Files)
			for _, f := range inv.Files {
				if ctx.Err() != nil {
					return
				}
				rel := root + "/" + f.Name
				if !validLibraryPath(rel, 4) || !s.catalog.needsHeight("local:"+rel, f.Revision) {
					continue
				}
				probeCtx, stop := context.WithTimeout(ctx, 15*time.Second)
				info, e := s.inspectDetails(probeCtx, rel, false, false)
				stop()
				if e == nil && len(info.Probe) > 0 {
					s.catalog.tagLibrary("local:"+root, kind, []transferFile{f})
				}
			}
		}
		p, err := s.remoteLocation("")
		if err != nil {
			log.Print(err)
			continue
		}
		files, err := p.libraryInventory(ctx, kind)
		if err != nil {
			log.Print(err)
			continue
		}
		for _, tree := range []string{"raw", "compressed"} {
			var group []transferFile
			for _, f := range files {
				if strings.HasPrefix(f.Name, tree+"/") {
					f.Name = strings.TrimPrefix(f.Name, tree+"/")
					group = append(group, f)
				}
			}
			s.catalog.tagLibrary(remoteKey(p, path.Join(p.Destination, tree, kind)), kind, group)
			s.backfillRemoteHeights(ctx, p, tree+"/"+kind, group)
		}
	}
}

func (c *catalog) needsHeight(location, revision string) bool {
	var missing bool
	err := c.db.QueryRow(`SELECT height=0 AND role IN ('feature','episode','extra','trailer','previous')
		FROM media_tags WHERE location=? AND revision=?`, location, revision).Scan(&missing)
	return err == nil && missing
}

// Send names as NUL-delimited data. Read only the first real video stream,
// serially on the server, and accept results only for the indexed revision.
func (s server) backfillRemoteHeights(ctx context.Context, p transferPlan, root string, files []transferFile) {
	var input strings.Builder
	for _, file := range files {
		rel := root + "/" + file.Name
		full := path.Join(p.Destination, rel)
		if validLibraryPath(rel, 4) && s.catalog.needsHeight(remoteKey(p, full), file.Revision) {
			input.WriteString(full)
			input.WriteByte(0)
		}
	}
	if input.Len() == 0 {
		return
	}
	script := remotePathCheck + `
base=$1
shift
for file do
  check_path "$file" "$base"
  [ -f "$file" ] || continue
  before=$(find "$file" -maxdepth 0 -type f -printf '%s:%T@:%i')
  # CSV adds empty columns for stream side data on some DVD rips.
  height=$(timeout 15 ffprobe -v error -protocol_whitelist file -select_streams V:0 -show_entries stream=height -of default=nw=1:nk=1 "$file") || continue
  after=$(find "$file" -maxdepth 0 -type f -printf '%s:%T@:%i')
  [ "$before" = "$after" ] || continue
  printf '%s\0%s\0%s\0' "$file" "$before" "$height"
done`
	out, err := p.ssh(ctx, strings.NewReader(input.String()), `command -v ffprobe >/dev/null && xargs -0 -r sh -c `+shellQuote(script)+` sh "$1"`, p.Destination)
	if err != nil {
		log.Print(err)
		return
	}
	fields := strings.Split(strings.TrimSuffix(out, "\x00"), "\x00")
	for len(fields) >= 3 {
		name, revision, value := fields[0], fields[1], fields[2]
		fields = fields[3:]
		height, e := strconv.Atoi(value)
		if e != nil || height <= 0 {
			continue
		}
		if _, e = s.catalog.db.Exec(`UPDATE media_tags SET height=? WHERE location=? AND revision=? AND height=0`, height, remoteKey(p, name), revision); e != nil {
			log.Print(e)
			return
		}
	}
}

func (c *catalog) tagLibrary(root, kind string, files []transferFile) {
	groups := map[string][]transferFile{}
	for _, f := range files {
		folder, name, ok := strings.Cut(f.Name, "/")
		if !ok || name == "" {
			continue
		}
		f.Name = name
		groups[folder] = append(groups[folder], f)
	}
	for folder, group := range groups {
		c.tagFiles(root+"/"+folder, kind, folder, group)
	}
}
