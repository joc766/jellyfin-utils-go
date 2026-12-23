// Command cli queries Media Manager and submits or watches jobs.
package main

import (
	"context"
	"encoding/json"
	"flag"
	"fmt"
	"io"
	"log"
	"net/http"
	"net/url"
	"os"
	"os/signal"
	"strconv"

	"github.com/joc766/jellyfin-utils-go/client"
)

func main() {
	preview := flag.Bool("preview", false, "use the legacy preview endpoint (without a subcommand)")
	base := os.Getenv("MEDIA_MANAGER_URL")
	if base == "" {
		base = "http://127.0.0.1:8080"
	}
	server := flag.String("server", base, "Media Manager server origin")
	flag.Usage = func() {
		fmt.Fprintln(os.Stderr, "Usage: cli [flags] [titles KIND SIDE | title KIND FOLDER | jobs | job ID | history [BEFORE_ID] | watch ID | preview | submit]")
		fmt.Fprintln(os.Stderr, "       cli [flags] scan movie|tv|all local|remote")
		fmt.Fprintln(os.Stderr, "       cli [flags] videos movie|tv|all local|remote [--min-height PX] [--min-bitrate BPS]")
		flag.PrintDefaults()
	}
	flag.Parse()
	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt)
	defer stop()
	api, err := client.New(*server)
	if err == nil {
		err = run(ctx, api, flag.Args(), *preview)
	}
	if err != nil {
		log.Fatal(err)
	}
}

func run(ctx context.Context, api *client.Client, args []string, legacyPreview bool) error {
	output := json.NewEncoder(os.Stdout)
	method, route := http.MethodGet, ""
	switch {
	case len(args) == 0:
		route, method = "/queue", http.MethodPost
		if legacyPreview {
			route = "/preview"
		}
	case legacyPreview:
		return fmt.Errorf("-preview is only used without a subcommand; use the preview subcommand for v1")
	case len(args) == 1 && (args[0] == "preview" || args[0] == "submit"):
		route, method = "/api/v1/jobs", http.MethodPost
		if args[0] == "preview" {
			route += "/preview"
		}
	case len(args) == 1 && args[0] == "jobs":
		route = "/api/v1/jobs"
	case len(args) == 2 && (args[0] == "job" || args[0] == "watch"):
		id, err := positiveInt(args[1])
		if err != nil {
			return err
		}
		if args[0] == "watch" {
			return api.Watch(ctx, id, func(job client.Job) error {
				if err := output.Encode(job); err != nil {
					return err
				}
				if job.Finished && job.Status != "completed" {
					return fmt.Errorf("job %d %s", job.ID, job.Status)
				}
				return nil
			})
		}
		route = "/api/v1/jobs/" + strconv.Itoa(id)
	case len(args) <= 2 && args[0] == "history":
		route = "/api/v1/jobs/history"
		if len(args) == 2 {
			id, err := positiveInt(args[1])
			if err != nil {
				return err
			}
			route += "?beforeId=" + strconv.Itoa(id)
		}
	case len(args) == 3 && args[0] == "scan":
		route = "/api/v1/library/scan?" + url.Values{"kind": {args[1]}, "side": {args[2]}}.Encode()
		var summary client.ScanResult
		if err := api.Call(ctx, http.MethodPost, route, nil, &summary); err != nil {
			return err
		}
		if err := output.Encode(summary); err != nil {
			return err
		}
		if len(summary.Failures) > 0 {
			return fmt.Errorf("inspection failed for %d file(s)", len(summary.Failures))
		}
		return nil
	case len(args) >= 3 && args[0] == "videos":
		filters := flag.NewFlagSet("videos", flag.ContinueOnError)
		height := filters.String("min-height", "", "minimum video height in pixels")
		bitrate := filters.String("min-bitrate", "", "minimum container bitrate in bits per second")
		if err := filters.Parse(args[3:]); err != nil {
			return err
		}
		if filters.NArg() != 0 {
			return fmt.Errorf("unexpected argument %q", filters.Arg(0))
		}
		q := url.Values{"kind": {args[1]}, "side": {args[2]}}
		if *height != "" {
			q.Set("minHeight", *height)
		}
		if *bitrate != "" {
			q.Set("minBitrate", *bitrate)
		}
		route = "/api/v1/library/videos?" + q.Encode()
	case len(args) == 3 && args[0] == "titles":
		route = "/api/v1/library/titles?" + url.Values{"kind": {args[1]}, "side": {args[2]}}.Encode()
	case len(args) == 3 && args[0] == "title":
		route = "/api/v1/library/title?" + url.Values{"kind": {args[1]}, "folder": {args[2]}}.Encode()
	default:
		flag.Usage()
		return fmt.Errorf("invalid command or arguments")
	}
	var input any
	if method == http.MethodPost {
		decoder := json.NewDecoder(os.Stdin)
		var raw json.RawMessage
		if err := decoder.Decode(&raw); err != nil {
			return err
		}
		if decoder.Decode(new(any)) != io.EOF {
			return fmt.Errorf("expected exactly one JSON request on stdin")
		}
		input = raw
	}
	var result json.RawMessage
	if err := api.Call(ctx, method, route, input, &result); err != nil {
		return err
	}
	return output.Encode(result)
}

func positiveInt(value string) (int, error) {
	id, err := strconv.Atoi(value)
	if err != nil || id < 1 {
		return 0, fmt.Errorf("expected a positive ID")
	}
	return id, nil
}
