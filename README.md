# Jellyfin media tools

Run the queue server and its embedded panel with Go 1.26.5 or newer:

```sh
MEDIA_ROOT=/Volumes/SanDisk go run ./api
```

The panel listens on `0.0.0.0:8080` (all IPv4 interfaces). Open [127.0.0.1:8080](http://127.0.0.1:8080) locally. From another device, use `http://<server>:8080` with any IP address or hostname that reaches the server, including Tailscale MagicDNS short names and full names. No hostname allowlist is required.

**No login is required.** Anyone who can reach TCP port 8080 can run jobs, change settings, and delete media. Limit access to trusted networks and devices using firewall rules and tailnet policy. Paths are relative to the active local media directory (defaults to the server's working directory). Use a trusted media directory without symlinks.

To listen only on a specific interface, set `PANEL_LISTEN_ADDR` to a local IPv4 address and port, such as the Mac mini’s Tailscale IPv4 address followed by `:8080`. For local use only, set `PANEL_LISTEN_ADDR=127.0.0.1:8080`. The default remains all IPv4 interfaces; Tailscale policy does not control connections over a separate LAN interface.

For a separate development frontend, `PANEL_DEV=1` enables non-credentialed CORS for all origins, including preflight requests. Use an isolated test media directory: arbitrary websites reachable from your browser can issue destructive requests in this mode. Leave it unset when opening the built-in panel directly through an IP address or hostname.
The `/api/v1` routes retain browser origin checks and do not enable CORS under `PANEL_DEV`. Native clients can connect without an Origin header or browser session.

## Panel

**Home** shows free space on the local media volume and the configured Jellyfin volume, the current job and the last five results. **Queue** works across browser sessions and polls every second during processing and every three seconds while idle. Expand a history entry for details or error messages. Leaving a screen keeps disc and compression drafts in the current page; reloading loses those drafts.

**Library** shows searchable **Local** and **Remote** title lists. Switch between **Movies** and **TV shows**. Open a title for its workspace or its raw and compressed files. Artwork comes from cached movie metadata or an image found in the title folder. Local cards have a **⋮** menu on the right with **File information** and, when no local media files remain, **Delete title**. Deleting removes leftover empty folders and the catalog record; any real file, symlink, or queued job blocks it. **Tools** provides direct access to the workflows and individual MakeMKV commands. **Settings** lets you save the OMDb API key, local media directory, ignored files, and Jellyfin destination details.

Settings are stored in `settings.sqlite` in the local state directory, separate from per-volume catalogs. Saved values override environment defaults (`OMDB_API_KEY`, `MEDIA_ROOT` or `LOCAL_BASE`, `JELLYFIN_HOST`, `JELLYFIN_USER`, `JELLYFIN_BASE`). The OMDb key is write-only in the panel; leave its field blank to keep it, or use **Remove key on save** to disable it, including the environment fallback. The key is stored in plaintext in the owner-only database, so treat backups of it as credentials. Media-directory changes apply on restart.

**Ignored files** is a comma-separated list of filenames that never count as media, defaulting to `.DS_Store`. **Local folder cleanup** checks the title’s complete Raw and Compressed folders together and skips ignored files at every level. It lists the local folders to be deleted before asking for confirmation. Folders holding only ignored files can also be deleted from the Library card menu. Clearing the list ignores nothing.

### Movie workspaces

Matching a live movie disc saves its scan. After queueing a matched rip, **New disc** keeps the latest disc's progress and organizer available across reloads. A new live scan replaces this view. Recorded examples don't create workspaces. Open **Home → Needs attention** or **Library → Organize titles** to finish earlier discs. Recompression recalls the last successful settings and output path; replacement still requires confirmation. After a restart, scan the current disc again before ripping.

`GET /movies` discovers `Title (Year) [imdbid-tt1234567]` folders under `raw/movie` and `compressed/movie`. Opening Home, Library or a workspace refreshes the inventory, as does the refresh button. Imported files are paired by relative name; historical settings are unknown. Size and modification time flag changes. This is not integrity verification. Missing files stay visible. When a known media root is disconnected, the catalog shows the last inventory offline. Overwrite checks always use the filesystem and active jobs.

The server logs its local SQLite path at startup. The default on macOS is `~/Library/Application Support/jellyfin-utils/`, with a separate database per resolved media root path. Set `MEDIA_STATE_DIR` to change the directory. Keep it on local storage outside the media root. Stop the server before copying the directory for backup. Schema migrations run at startup.

With an OMDb key configured, imported IMDb IDs are sent to OMDb for metadata and poster lookup in the background. You can also use **Load OMDb details** from a movie workspace. Metadata and available posters are cached locally; API keys are excluded from the media catalog.

### Sending a movie to Jellyfin

Set the SSH host and Jellyfin library base in **Settings**. Leave the user blank to let OpenSSH use its configured login. The Mac needs non-interactive SSH access, an existing trusted host key, and a modern rsync on the server process's `PATH` (Homebrew rsync on macOS). The destination needs rsync, GNU `find`, `sha256sum`, `mktemp`, `stat`, and GNU `mv` with `--no-copy`. Each destination library (`compressed/movie`, `raw/movie`, `compressed/tv`, or `raw/tv`) and its parent must exist, be writable, and be on the same filesystem.

Open a title to compare **Raw** and **Compressed** copies. Rows use labels such as **Main feature**, **Trailer** or **S03E10**. Each copy shows its resolution when known. Tap **Local drive** or **Jellyfin** and choose a version to see the filename, inspect streams or manage that copy. Search accepts labels, resolutions and filenames. **Local only** checks for individual missing videos across both versions.

For Blu-ray video, open **Local drive → Compressed → Video quality · VMAF**. Check the displayed raw reference or select the matching video, then choose **Queue VMAF test**. This requires FFmpeg with `libvmaf` and both files on the local drive. Use progressive SDR video with square pixels, matching frame rates, framing and duration, and a 720p or 1080p reference. DVD comparisons are unsupported. For imports, verify that both files contain the same edit and start on the same frame.

The default sample compares 10:00–12:00. Videos under 12 minutes use a centered two-minute sample or the whole clip if shorter. **Full title** compares every frame and can take hours. The score is the mean of the video frame scores using `vmaf_v0.6.1` at the raw resolution. Audio is excluded. Library shows the full score when available; expand the score on the compressed file for both results, including the interval and reference. Replacing or removing either file hides its scores.

The SQLite catalog stores labels by file location and revision. Opening a title indexes new files. Start with `PANEL_BACKFILL_TAGS=1` to index both libraries in the background and use ffprobe for missing video heights on recognized titles. This reads local and remote media without renaming files. Resolution suffixes such as `- 1080p` are treated as version labels.

Select files to queue uploads; an incoming file can be renamed within its existing subfolder, for example to `Movie (2020) [imdbid-tt1234567] - 1080p.mp4`. Remote replacements still need confirmation. The comparison is by filename and size, so equal sizes don't establish that two files are identical.

A **Backup verified** shield appears on Local cards after the corresponding remote folders match every local version on the card. Media Manager checks the full folder layout, including hidden files and empty folders. Its local database records the SHA-256 checksum and both file revisions after a verified upload. Library checks reuse that result, including for renamed uploads, until either copy changes. A partial upload is only recorded as verified after it passes the checksum check and is published. The badge is informational; it does not delete files.

Replacing a file requires confirmation against the previewed remote revision. The previous file is retained in a hidden `.media-manager-replaced.*` directory outside the library. Each incoming file is staged outside the library, checked by SHA-256, and then published individually. Other remote files and local media stay in place.

Use **Pause** to keep an rsync job and its staged data while other jobs run. **Resume** puts the same job back in the waiting queue. Paused transfers stay available after a server restart. **Cancel** discards the staged file; if cleanup fails, the job stays paused so cancellation can be retried. A failed or disconnected transfer can still be retried by queueing the same unchanged file to the same destination. Changing the source or destination starts a new transfer. Uploads preserve modification times and are group-writable without copying user or group ownership. The running job displays rsync's transfer rate in decimal MB/s; this is a file-transfer rate, not a measurement of network overhead.

### Remote library, downloads and file information

The download icon on the **Remote** side queues a server-to-Mac transfer to the matching local path. Downloads verify the checksum before publishing and refuse to overwrite an existing local file. Use **Refresh file comparison** to check for changes made outside the app.

On either side, the delete icon lets you permanently delete an individual file after confirmation. It does not use an operating-system Trash. Deleting one copy does not delete the other. Files that changed since the listing or are reserved by a job cannot be deleted. Existing `.media-manager-removed.*` directories from previous versions are left intact.

Open a title’s **Artwork** panel to choose its portrait **Poster** and wide **Thumb** independently. The Thumb previews as a small tile. Either slot can use OMDb or TMDb: OMDb supplies one image, center-cropped to 16:9 for a Thumb, while TMDb offers galleries for both. To use TMDb, save a [TMDb API Read Access Token or v3 key](https://www.themoviedb.org/settings/api) in Settings. Previous cached wide artwork is available as a Thumb; this does not rename or remove an existing Jellyfin backdrop.

Selections are saved in Media Manager’s local database without creating a folder on the removable volume. **Upload poster to Jellyfin** and **Upload thumb to Jellyfin** queue the two images separately through verified rsync into the compressed library. Media Manager checks for an identical image and asks before replacing existing artwork of the same format. Older folders containing only artwork stay hidden from the Local shelf.

The location panel shows file size, modification date, duration, bitrate and audio tracks. It reuses details for the exact file revision and runs `ffprobe` when video details are missing. Open **Stream details** to see all tracks or refresh the inspection. Remote inspection requires `ffprobe` on the remote SSH user's path. Compression settings come from the app's records for a matching local encode or verified upload. Files uploaded before this tracking was added, or changed outside the app, may have unknown settings.

The Svelte 5 and TypeScript source is in `web/`. Vite generates `api/panel/`, which Go embeds. The generated assets are included so running the Go server doesn't require Node.js. After editing the frontend, use Node 22.12+ and run:

```sh
npm --prefix web ci
npm --prefix web run check
npm --prefix web run build
go test ./...
```

Rebuild the Go executable to include the updated assets. With Chrome, FFmpeg and ffprobe installed, `PANEL_BROWSER_TEST=1 go test -run TestPanelBrowser -count=1 ./api` exercises the embedded panel against an isolated test server using temporary media and recorded MakeMKV data.

## H.264

Install `ffmpeg` with `libx264` and native AAC, plus `ffprobe`, on the server. **Browse raw movies** starts in `raw/movie`. To compress a file elsewhere, enter its path relative to the media root and click **Inspect**. Choosing or entering `raw/movie/Title/movie.mkv` suggests `compressed/movie/Title/movie.mp4`; you can edit the destination.

* DVD defaults to CRF 20 with timestamp correction. Blu-ray defaults to CRF 18. Both use the slow preset, automatic level, no tune, 8-bit YUV 4:2:0 and square pixels. Select **High Level 4.1** for clients that require it. High frame rates or large frames may require reducing the height. This is intended for SDR; there is no HDR tone mapping.
* **Encoding mode** defaults to **CRF** for constant quality. Choose **Two-pass** to target an average video bitrate. The form suggests 10 Mb/s for Blu-ray and 2 Mb/s for DVD. Its size estimate excludes audio and MP4 overhead. The actual bitrate can vary, especially for short or simple clips. To keep both versions, give the second output a different filename.
* **Preview command** shows both passes. The queue runs them as one job, using the same crop and video filters. Pass 1 analyzes the video; pass 2 writes the MP4 with your chosen audio. Each pass accounts for half of overall progress. Remaining time refers to the current pass. Cancellation removes temporary output and pass logs.
* For `/preview` and `/queue`, use `"rateControl":"two-pass","videoKbps":10000` for 10 Mb/s, or `"rateControl":"crf","crf":18`. Requests without a mode still use CRF. Two-pass accepts 100–100,000 kb/s, up to 50,000 with Level 4.1.
* Leave height empty for the cropped source height or choose an even height through 2160. Square-pixel video at its original or cropped size skips rescaling when its dimensions are even. When scaling is needed, width follows display aspect, including anamorphic DVD. Optional crop detection samples up to ten seconds; review the preview for unintended cropping.
* Auto uses YADIF for interlaced streams, checks frame flags for unknown field order and skips progressive sources. Force YADIF or BWDIF for incorrect flags. Inverse telecine is for 3:2 pulldown NTSC film only.
* Inspect the source to see each audio track’s language tag, codec, and channel count. Hide tracks tagged non-English, or show all tracks to check them. **Listen** plays a 12-second sample at the selected position. For one source track, choose stereo AAC alone, stereo AAC plus the untouched original when MP4 supports it, or stereo AAC plus 5.1 AAC from a source with at least six channels. You can also choose several tracks as AAC with their source channel counts, or choose no audio. JSON clients can use `audio:"selected"` with zero-based `tracks` or `audio:"stereo"`, `"copy"`, or `"surround"` with a zero-based `track`. Chapters and metadata are mapped; subtitles are omitted.
* Preview runs analysis only. Encodes use a private temporary file next to the destination and publish it after success. Existing MP4s require explicit replacement. Cancelled and failed encodes discard the temporary output.

## MakeMKV

By default, MakeMKV runs **recorded logs only**. Choose **New disc → Scan example disc**, select titles, then **Queue simulation**. Replay uses excerpts from the Python `tests/data` recordings and repeats the same sample rip log per selection. Preview shows the commands. Neither replay nor preview accesses an optical drive.

For hardware testing, install `makemkvcon` and start with `ENABLE_MAKEMKV=1 MEDIA_ROOT=/Volumes/SanDisk go run ./api`. The guided panel defaults to **Server optical drive** when enabled. Click **Scan disc**. The browser finds the loaded drive, asks if ambiguous, then scans for titles. Keep the page open through selection. Choose the titles, folder and disc type, then **Queue rip**. The scan and match stay available so you can queue more titles right away. Keep the same disc inserted until all its jobs finish. The scan is held in the page; queued jobs continue on the server if the browser closes. Failure or cancellation affects only that title and may leave partial files. Live hardware behavior is unverified.

**Individual commands** keeps discovery, scanning and ripping independently accessible. The `drives` result includes `DiscLabels` keyed by drive number. For `action:"rip"`, supply `title:0` for one title or `titles:[0,3]` for two independent jobs sharing a destination. Omitting both invokes MakeMKV's native `all` as a single job; use **Select all** in the guided panel to get individual jobs. Multi-title previews return `Commands`; `Command` remains the first command.

### Processing order

* The checklist stays in disc title-number order. Checked titles appear below in **Rip order** as you select them. **Select all** appends any remaining titles in disc order. Drag rows or use the arrows to set the order for preview, confirmation and queueing, top to bottom. Filenames still use the original disc title IDs.
* **Queue** shows the running job, then waiting jobs in execution order, then history. Drag a waiting title onto another job or use the arrows. Each title has its own progress, cancellation and job ID. The running job continues uninterrupted.
* Elapsed time starts when the job runs and excludes queue time. Estimated remaining time uses FFmpeg's reported speed or the average progress rate in the current MakeMKV phase. A dash means there is no current estimate. MakeMKV can reset its progress between phases, so the estimate may change.
* `POST /queue` returns `taskIDs` in selection order, with `taskID` pointing to the first job for compatibility. The server checks the whole submission before enqueueing any part of it, including duplicate destinations and the 64-slot waiting limit.
* `PUT /queue/order` takes the current and desired waiting IDs, e.g. `{"before":[2,3,4],"after":[4,2,3]}`. Exclude the running job. The server rejects stale or invalid orders with HTTP 409, so refresh `/tasks?details` before retrying.

### Match a disc and organize the files

1. In **Settings**, enter and save an OMDb API key, or set `OMDB_API_KEY` on the server. **Test connection** looks up *Inception* using the entered key if present, or the active server key. Testing alone doesn't save a key.
2. After the scan, select titles and choose Movies or TV shows. Search by name or IMDb ID (for example, `tt1375666`), then select a result. Searches contact OMDb even in replay mode. To skip matching, leave the result unselected or click **Remove**.
3. Movies go directly into their folder, for example `raw/movie/Inception (2010) [imdbid-tt1375666]/Title 00.mkv`. For TV, **New disc folder** suggests the first unused number from `Disc 01` to `Disc 999`, excluding queued folders. You can enter the packaging number. Repeated labels are safe: the folder number only identifies storage order. To add titles or retry after that batch finishes, choose **Use existing folder** and enter its number.
4. Check the displayed destination before queueing. Replacements require a separate confirmation. Each title uses a staging folder such as `.Title 00`. Retrying deletes confirmed incomplete MKVs before MakeMKV starts. Cancelling a running guided rip removes its partial MKV after MakeMKV exits. Cancelling a waiting job leaves files untouched. A successful rip replaces only the confirmed file. Individual commands retain MakeMKV's native filenames and require a new folder.
5. **Organize this disc** shows finished titles as they become available. Choose **Start** or a position for **Play 12s** or **Show frame**. **Play 12s** prepares a small, seekable H.264/AAC MP4 for Safari. **Play full title** streams from the beginning. Playback uses an on-demand FFmpeg process separate from the serial job queue. Close the preview or leave the page to stop streaming.
6. Choose a role, check the destination, and use **Save & next**. Movies support main feature, `trailer.mkv`, or an extra under `extras/`. For TV, enter the season and episode yourself (`Season 02/Show S02E04.mkv`) or choose a special feature. **Skip for now** keeps the file numbered. **Delete title** permanently removes only the confirmed numbered file.
7. Use **Already organized** to correct local raw MKVs. Compressed and Jellyfin copies keep their existing names. Organizing cannot overwrite another file. Queued or running jobs protect the files they use.

API: `POST /omdb/search` takes `query`, `type` (`movie` or `series`) and an optional `key`. Use `GET /disc/folders?folder=...` for TV suggestions. Pass the chosen folder in `output`, the live info job's `scanID`, `numbered:true` and explicit title IDs. Existing TV folders require `reuseDisc:true`. To confirm replacements, pass the preview's `Existing` and `Incomplete` paths in `replace` and `Revisions` in `replaceRevisions`. `GET /disc/latest` restores the latest live disc. `GET /organize?root=raw/tv/...` (or `raw/movie/...`) lists local titles and revisions. `GET /frame?input=...&percent=50` returns JPEG. `GET /play?input=...&mode=clip&percent=50` or `mode=full` streams H.264 MP4. `POST /organize` takes `input`, `revision`, `role` (`feature`, `trailer`, `extra`, `episode`) and, as applicable, `name` or `season`/`episode`. `DELETE /title` requires `input` and `revision` for a numbered rip.

## Clients

Start with the [OpenAPI contract](api/openapi.yaml), also served at `/api/v1/openapi.yaml`. Native clients under [`client/`](client/) can use `Call` for JSON operations and `Watch` for job events. The CLI supports `-server http://<server>:8080` or the `MEDIA_MANAGER_URL` environment variable. For example:

```sh
export MEDIA_MANAGER_URL=http://mac-mini:8080
go run ./cli titles movie local
go run ./cli title movie 'Inception (2010) [imdbid-tt1375666]'
go run ./cli jobs
go run ./cli history
go run ./cli job 42
go run ./cli watch 42
echo '{"tool":"makemkv","action":"drives","replay":true}' | go run ./cli preview
```

### Scan and query videos

```sh
go run ./cli scan all remote
go run ./cli videos all remote --min-height 1080 --min-bitrate 8000000
go run ./cli scan movie local
go run ./cli videos movie local | jq '.[] | select(.height == 720)'
```

Choose `movie`, `tv` or `all`, then `local` (the Media Manager host) or `remote` (its configured SSH library). Both commands list current files under raw and compressed title folders, including extras and episodes. Remote queries require SSH access.

`scan` runs synchronously, one video at a time. It saves each successful detailed ffprobe result in SQLite. Running it again reuses results for the same location and revision (size and modification time, plus inode on SSH). A height label alone cannot supply bitrate. One scan can run per catalog; a concurrent scan returns HTTP 409. The CLI prints `found`, `cached`, `probed` and a `failures` map keyed by path. File failures produce a nonzero exit after printing the summary. Rerun after a failure or interruption to resume.

`videos` never runs ffprobe. It returns a JSON array sorted by path. Unknown measurements are omitted and cannot satisfy an inclusive minimum. `bitrate` is overall container bitrate in bits per second; `height` is the first video stream height in pixels. Each row includes `kind`, `side`, `folder`, `path`, `revision`, `bytes` and an optional `imdb` from the folder suffix. Use `title KIND FOLDER` to inspect copies, then preview and confirm actions against current revisions. Multiple files can share an IMDb ID. Paths and folder names can change on rename.

### Versioned API behavior

- **Library:** `GET /api/v1/library/titles?kind=movie&side=local` lists titles. `GET /api/v1/library/title?kind=movie&folder=…` returns both trees in one response. `files` pairs the two locations by exact name first and verified rename second. Each compressed video includes source provenance (`recorded`, `selected`, `assumed`, or `none`); `source.fileId` points to a raw row in the same response when available. Local or remote failures appear on that tree’s inventory, so a remote outage does not erase local files. A valid folder with no files returns an empty inventory. Use `compareCopies=true` to request verification of same-name copies too, and refresh while `checkingCopies` is true.
- **Preview and confirm:** Use `POST /api/v1/jobs/preview` with the same job body as `POST /api/v1/jobs`. For an encode replacement, set `overwrite:true` and send the returned `revisions` as `replaceRevisions`. For numbered rip replacements or partial cleanup, also send the confirmed `existing` and `incomplete` paths in `replace`. Those paths are server-relative; the displayed commands themselves can contain absolute paths. For transfers, artwork upload, and folder cleanup, carry the previewed fingerprint back to the matching action. Re-read and reconfirm after a conflict.
- **Jobs:** Every v1 submission returns `202`, `{"jobIds":[…]}`, and a `Location` for the first job. This includes `/vmaf`, `/remote/download`, `/movies/transfer`, and `/library/poster-upload` under `/api/v1`. The combined `/jobs` list shows live and recent work; `/jobs/{id}` can also retrieve older retained jobs. `/jobs/history?limit=50&beforeId=…` pages terminal records in descending job-ID order. Pass `nextBeforeId` as the next `beforeId`; its absence means there is no next page. Refresh the first page to see newly finished jobs.
- **Progress and retries:** `/jobs/{id}/events` emits named `progress` events with the same snapshot shape as the single-job resource. A reconnect starts at the latest state, without replaying intermediate events. A terminal event has `finished:true`; use `status` to tell completion from failure, cancellation, or interruption. Reads and previews can be repeated; some reads run probes or schedule verification. **Submissions and destructive operations have no idempotency key.** If a connection drops after submitting, check current jobs, history, and inventory before retrying.
- **HTTP conventions:** Send bodies as `application/json`. HTTP errors use `{"error":{"code":"conflict","message":"…"}}`, or the corresponding code for the HTTP status. Branch on status/code rather than message text. An accepted cancellation is not a finished job. Some successful domain responses have their own status or report a partial outage. Existing domain payload names, such as `Files`, `Revision`, and MakeMKV’s result fields, are preserved as documented so they don’t silently change meaning.

### Legacy CLI and endpoints

`POST /preview` and `POST /queue` remain available with their original response fields. The CLI without a subcommand reads their JSON from stdin; omit `-preview` to enqueue:

```sh
echo '{"tool":"ffmpeg","source":"bd","input":"raw/movie/Title/movie.mkv","output":"compressed/movie/Title/movie.mp4","height":720,"crf":18,"preset":"slow","tune":"film","deinterlace":"auto","parity":"auto","level41":true,"track":0,"audio":"stereo","detectCrop":false,"overwrite":false}' | go run ./cli -preview
echo '{"tool":"makemkv","action":"rip","drive":0,"source":"dvd","title":0,"output":"raw/example","replay":true}' | go run ./cli
```

* `GET /config`, `/files?dir=raw` and `/probe?input=raw/movie.mkv` expose settings, directory contents and media stream details.
* `GET /tasks` lists active IDs. `/tasks?details` includes snapshots for active jobs and the last 100 finished jobs. SQLite retains job history across restarts. `GET /movies/history?folder=…` returns the movie's finished jobs. Graceful shutdown cancels outstanding jobs. After an unexpected stop, unfinished jobs are marked interrupted and never restarted automatically.
* `GET /progress?taskID=1` streams named `progress` server-sent events starting with the latest state. A `Finished` event is terminal; check `Status` for `completed`, `failed` or `cancelled`. MakeMKV's raw counters are relative to `Max` and may reset between phases.
* `DELETE /tasks/1` cancels a queued or running job. Closing a client leaves jobs running. The server runs one job at a time. Ctrl-C cancels jobs and shuts down the server.

Run `go test -race ./...` and `go vet ./...`. The FFmpeg integration tests generate short clips if the tools are installed. For the complete Python MakeMKV logs run `PYTHON_TESTDATA="$PWD/../jellyfin-utils/tests/data" go test -count=1 ./makemkv`. MakeMKV tests use recordings and a temporary stand-in executable. OMDb tests use a local HTTP fixture.
