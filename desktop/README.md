# Media Manager desktop plan

Start with an Apple Silicon macOS client in Rust and Rune. Keep the mobile web app and CLI usable throughout. The first build should answer two questions: can I inspect a title and follow a job started on my phone, and can I seek through an encode on either drive without downloading the whole file?

## First iteration

From this directory on macOS:

```sh
cargo run --locked -p media-desktop
MEDIA_MANAGER_URL=http://127.0.0.1:8081 cargo run --locked -p media-desktop
```

The first command connects to the Mac mini; the second shows how to select an isolated server. Library shows **Local** and **Remote** poster shelves in one scrolling area with one search. **Local only** uses the server's copy comparison. Title cards show the available versions and load selected, cached and folder posters using the web app's order of preference. Movies and TV keep their loaded shelves and posters when switching between them, while titles refresh in the background.

Open a title to see its project page, with poster, wide thumbnail, and paired **Local drive** and **Jellyfin** file cards. **Raw** and **Compressed** are separate collapsible sections, both open by default. Use the **ⓘ** on a copy to inspect its container, resolution, bitrate, duration and FFprobe streams. Multiple copies open in tabs in the information sidebar. For compressed files, choose a sample position and press **Play 12s** from that copy's information panel. Clickable cards, tabs, titles and buttons show a pointer cursor and subtle hover and press shading.

Posters and thumbnails are cached both decoded in memory and on disk, shared between Library shelves and title pages, so reopening a title, switching between Movies and TV, or refreshing a shelf does not download the same image again. Concurrent loads for the same URL also share one request. The default cache is `~/Library/Caches/jellyfin-utils/media-manager/images` on macOS; set `MEDIA_MANAGER_CACHE_DIR` to choose another directory. Folder artwork is refreshed after 5 minutes, cached posters after 1 hour, and saved TMDB artwork after 7 days. Delete the cache directory to force an immediate refresh.

Queue separates running, waiting and paused jobs, follows live progress, and supports pause, resume, cancellation with confirmation, and moving waiting jobs up or down. Job cards show the title's poster, a clickable title that opens its project page, large percentage, progress bar, elapsed time, estimated remaining time, encoder speed or rsync MB/s, transfer byte totals, and transfer phases such as verifying checksums or publishing. Pause, resume, cancel and reorder controls are icon buttons with accessible labels. Each action refreshes from the server; an out-of-date order is rejected instead of overriding another client's changes.

Title pages show active queue work directly on the affected copy card: uploads and compression progress on the local card, downloads on the Jellyfin card, and VMAF tests on the local compressed card. The circular indicator is vertically centered with a one-word task label (`upload`, `download`, `vmaf`, or `compress`); pausable jobs have a pause/resume button in the ring, and non-pausable jobs show their job-type icon. Queued jobs for that card appear as a clickable `N queued` badge beside the Local drive or Jellyfin heading, which opens the queue. The section heading identifies Raw or Compressed, and the filename label identifies the version.

Library and title pages show a highlighted bottom bar for the currently running job, with its title, action or transfer phase, progress, percent, remaining time, and waiting count. Clicking the bar opens the Queue.

The sidebar shows server connection status. After wake, the app refreshes the Library, Queue and open project, with automatic retries for temporary failures. Recently opened projects show their last comparison while refreshing. The **Files** header shows freshness and offers **Refresh** or **Retry**. If Jellyfin cannot be reached, its files are marked unavailable while the local inventory remains visible.

Set `MEDIA_REQUEST_TIMINGS=1` when launching the desktop app to log redacted request timings. Match the request ID to the Go server's `title comparison` timing line to see folder lookup, inventory and catalog timings.

## Browser build

The same Rune app builds for the browser. On phones it uses bottom navigation, stacked file comparisons, and a full-width inspector. Video samples are available in the native app. The classic web panel keeps its existing encoding, disc and settings workflows.

The browser build also needs Python 3.11 or newer. From the repository root, install the Wasm target and the `wasm-bindgen-cli` version listed in `desktop/Cargo.lock`, then build the bundled server:

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130 --locked
bash desktop/web/build.sh
go build -tags runeweb -o /path/to/media-manager ./api
```

Use `bash desktop/web/build.sh --dev` for a faster local build. No Node.js is needed on the deployed server. The optional `runeweb` tag embeds the generated assets; Go builds without that tag still serve the classic panel. The Rune app is at `/app/` and uses the same origin for its API requests.

Test locally at `http://localhost:8080/app/`. To access it on a phone, use HTTPS. For a private Tailscale deployment, start the Go server with `PANEL_LISTEN_ADDR=127.0.0.1:8080` and run `tailscale serve --bg http://127.0.0.1:8080` on the server. This changes direct LAN access; point native clients at the HTTPS address before switching. The API itself has no login, so keep it private to authorized devices. In Safari, open the HTTPS `/app/` URL and use **Add to Home Screen**. Media operations still require a connection to the server.

For a phone-sized Chrome smoke test against an isolated fixture: run `npm ci` in `web/`, build the browser assets, then run `PANEL_BROWSER_TEST=1 go test -tags runeweb ./api -run '^TestRuneWeb'` from the repository root.

In a title project, the arrow between file cards opens a single-file **Upload** or **Download** review. Missing copies point toward the destination. For a differing pair, a known local revision change (or a newer local modification time when no verified revisions were seen in this project) can suggest uploading. Existing Jellyfin destinations require explicit replacement approval. Tagged filenames are preserved by default.

Right-click a project file card or the file information panel to open its actions at the pointer, or use the **•••** button on the card or inspector header. Delete local or Jellyfin files permanently from that menu, or choose **File information** and the available upload/download action. Deletion is revision-pinned, disabled while that file has active queue work, and asks for confirmation; when no other verified copy exists, it explains what could be lost and requires an acknowledgement. Successful deletion refreshes the project and closes that copy's inspector tab.

When a local Raw or Compressed folder holds only empty directories and the server's configured ignored files (`.DS_Store` by default), the project shows an **Empty local folders** callout with **Clean up**. Local title cards show an **Empty** badge and expose the same cleanup from their **•••** or right-click menu. Confirmation lists the affected folders and ignored-file count with an expandable file list; it never offers to delete populated folders. Cleanup is disabled while the title has active queue work, rechecks the folders and queue before submitting, and keeps the catalog record if meaningful local content remains or cannot be checked. If only Jellyfin content remains, or its availability is unknown, the project stays open; if nothing remains, it returns to Library.

Edit a local video's version tag from the inspector Summary, or start a Sample or Full VMAF test from the local compressed file's VMAF section. Click the project poster or thumbnail to choose artwork from TMDb or OMDb in a larger preview gallery. A provider dropdown remembers your last choice, **Save locally** stores artwork without uploading, and **Upload to Jellyfin** saves, checks the destination and queues the upload in one step; replacing existing Jellyfin artwork requires explicit confirmation. Arrow keys browse TMDb candidates, Cmd/Ctrl+Enter uploads, Cmd/Ctrl+S saves locally and Cmd/Ctrl+F focuses the OMDb search. Artwork selection is keyed to the project's IMDb ID.

Queue → History pages through retained jobs with title/filename search, type and outcome filters, and expandable details. The app shows in-app notifications for successful and failed jobs it was following, including jobs that finish while the Mac sleeps. **Open web app** still provides encode and disc workflows, settings, and cleanup.

```sh
cargo test --locked
cargo run --locked -p media-desktop -- --scene library --snap /path/to/library.png
cargo run --locked -p media-desktop -- --scene library-cleanup --snap /path/to/library-cleanup.png
cargo run --locked -p media-desktop -- --scene project --snap /path/to/project.png
cargo run --locked -p media-desktop -- --scene project-cleanup --snap /path/to/project-cleanup.png
cargo run --locked -p media-desktop -- --scene project-cleanup-dialog --snap /path/to/project-cleanup-dialog.png
cargo run --locked -p media-desktop -- --scene queue --snap /path/to/queue.png
MEDIA_MANAGER_URL=http://jacks-mac-mini:8080 cargo test --locked -p media-client --test contract live_library_queue_and_ranges -- --ignored --nocapture
MEDIA_MANAGER_URL=http://jacks-mac-mini:8080 cargo test --locked -p media-desktop live_posters_decode_for_both_locations -- --ignored --nocapture
```

The screenshot scenes use offline fixtures. Live integration checks cover a one-byte seek, poster decoding, and FFprobe on both locations. FFprobe may populate the server's probe cache. To test queue changes on an isolated Go server, run `PANEL_TEST_RUNE=1 go test ./api -run '^TestDesktopQueueControls$' -count=1 -v` from the repository root.

For a native playback smoke test, set `MEDIA_MANAGER_TEST_VIDEO` to a revisioned `/api/v1/media/play` URL for a movie longer than one minute and run `cargo run --locked -p media-desktop --example playback_probe`. This opens a real macOS window, seeks to 25%, checks pause/resume, and checks the presented video frame at the 12-second cutoff. Run once per location.

## Architecture

```text
Rune windows, menu bar, notifications
             │ actions / snapshots
Rust application state ── Rust HTTP client ── /api/v1 on the Mac mini
             │                                      │
   local UI preferences                    Go queue, SQLite, tools,
                                           SanDisk and Jellyfin SSH
```

- Start with `http://jacks-mac-mini:8080/api/v1`, configurable for a test server. Keep access restricted to trusted devices on the tailnet. The server has no login; verify network restrictions before connecting another Mac. Never expose it publicly.
- “Local drive” means the **server's** drive. Upload/download still moves media between SanDisk and Jellyfin. Never interpret a server path as a desktop filesystem path. A Finder reveal action would require a verified local mapping.
- Closing or updating the app must leave the queue running. The desktop owns window layout, preferences, cached artwork and drafts. The server owns file presence, title matching, source provenance, settings, defaults, verification and every mutation. No embedded Go service, direct SQLite reads, SSH credentials or local FFmpeg dependency.
- Use a separate Cargo workspace under `desktop/`: a UI-independent `media-client` crate (reqwest, Tokio, Serde, SSE) and a `media-desktop` binary (Rune and application state). Send typed updates to the UI, cancel obsolete reads and discard late responses after navigation or server changes. Keep network and image decoding off the rendering thread.

## Parallel development

| Work | Can start now | Coordination point |
| --- | --- | --- |
| Desktop UI | Build a resizable Library, title inspector and queue with fixtures. | UI reads application state; swap in the HTTP client without changing views. |
| Client | Implement reads and per-job events against [v1](../api/openapi.yaml). Use the [Go client](../client/) as a behavior reference. | Test captured, sanitized responses and mock failures against the same types. |
| Backend | Expand underspecified response schemas as each workflow needs them. | Compare fixtures to actual Go handlers in CI. Add optional fields compatibly; retain existing routes and behavior. |

Use `desktop/rune` for the client and `development` for backend and web changes. Pull the latter into the desktop branch at integration points. Keep Go and Cargo builds independent. Use isolated media roots, state, ports and a disposable remote for mutation tests. Live checks are read-only. A desktop release should work against the deployed v1 baseline (`f665f8a`) without a server restart.

Several v1 responses are generic JSON, including parts of jobs and settings. Title details mix `localPresent` with `Name` and `Revision`. Map wire names explicitly and tolerate added fields. Start with small typed models; consider generation once the schemas describe the responses completely.

## Delivery order

1. **Prove Rune and playback.** Pin a single Rune git revision and commit `Cargo.lock`. Build a minimal window, a virtualized list and a media view. Test `HEAD` and byte-range `GET /media/play` with side, path and revision. Use the same sample positions as the web app, stop at 12 seconds of playback, and close the stream when switching files. Test a known encode on both SanDisk and Jellyfin, seek near the end, check audio sync, and test unsupported codecs and interrupted connections. Verify macOS HTTP permissions in a packaged app. Preserve original compressed bytes. Keep an “Open in web app” fallback while investigating player gaps.
2. **Read-only daily use.** Load `/config`, `/storage`, `/library/titles`, `/library/title`, `/jobs` and `/jobs/history`. Show Movies/TV, search, Local drive/Jellyfin, Raw/Compressed, Local only and Not on Jellyfin. Use a split view: title list, file comparison, collapsible inspector. Show multiple encodes per Raw, source evidence, tags, VMAF and per-file progress. A missing connection must never appear as an empty drive.
3. **Queue and transfers.** Follow visible active jobs via `/jobs/{id}/events`. Reconnect for the latest snapshot, refresh `/jobs` periodically and on wake to discover work from other clients, and refresh affected titles on completion. Add pause/resume, cancel, reorder, transfer previews, verified uploads/downloads and explicit replacement. Display MB/s for transfers and kb/s or Mb/s for media. Add an optional menu-bar monitor and deduplicated completion/failure notifications while the app runs.
4. **Review and encode.** Compare two versions at matching positions in a detachable window. Start with A/B switching; validate timing and bandwidth before synchronized playback. Use `/frame`, `/play` and `/audio/preview` for Raw review. Support source overrides and clearing, editable tags, VMAF, CRF defaults, two-pass bitrate, filters, audio language and track selection, stereo, passthrough and 5.1. Use `/jobs/preview` before submission and supply reviewed replacement revisions.
5. **Disc and library management.** Add scan, rip, eject, safe disc numbering, progressive organization and corrections, metadata, artwork, settings and tools. Use keyboard navigation for episode review and native file drops for poster upload. Finish with destructive actions: individual file removal, empty titles and whole-title cleanup. Reuse `wholeTitle:true`, display every affected folder, respect configured ignored files and require the fresh fingerprint and explicit confirmation. Keep unbacked deletion separately acknowledged and server-authorized.
6. **Release.** Test keyboard use, VoiceOver, resizing, sleep/wake and concurrent web edits. Run Rune headless scene tests and real macOS playback/notification checks. Package a local `.app`; handle signing and notarization before wider distribution. Track parity against the web workflows in the [project README](../README.md).

## Backend changes to consider after the first build

- **Retry safety:** today a submission returns `202` and `jobIds`. After a lost response, show “outcome unknown” and reconcile against jobs/history. Never automatically resend a write. Add server-side idempotency keys before enabling automatic submission retries.
- **Queue discovery:** if polling costs too much or notifications arrive late, add a queue-wide change stream with snapshot recovery. Keep per-job SSE and polling for older servers.
- **Library consistency:** refresh visible inventories on focus and after jobs, and poll while `checkingCopies` is true. If web and desktop repeatedly show stale edits, consider lightweight change notifications. On a conflict, refresh and require new review; never replay a stale confirmation.
- **Capabilities:** introduce explicit feature flags if clients need to support multiple server releases with optional features. No new endpoint is required for the first read-only build.

## Rune references

Anomaly's [Rune framework](https://github.com/anomalyco/rune) is MIT-licensed and pre-release. Follow its [dependency guidance](https://github.com/anomalyco/rune/blob/dev/crates/rune/README.md); avoid a floating branch. The [OpenCode desktop manifest](https://github.com/anomalyco/opencode/blob/dev/packages/desktop/Cargo.toml) pinned `d2a013388cea7e5d9e11986ecf7d385a30f89bba` when reviewed. Treat that as a candidate to test. OpenCode's session and agent crates are unnecessary.

Start from [hello](https://github.com/anomalyco/rune/tree/dev/examples/hello), [video-player](https://github.com/anomalyco/rune/tree/dev/examples/video-player) and [electron-port](https://github.com/anomalyco/rune/tree/dev/examples/electron-port). The [examples index](https://github.com/anomalyco/rune/blob/dev/examples/README.md) documents `--snap`, `--tree` and `--script` for repeatable UI checks. These examples demonstrate framework features; actual codec coverage, remote seeking and performance still need validation.
