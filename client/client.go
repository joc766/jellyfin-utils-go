// Package client talks to Media Manager's HTTP API from native applications.
package client

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"strconv"
	"strings"
)

type Client struct {
	base string
	http *http.Client
}

func New(base string) (*Client, error) {
	u, err := url.Parse(strings.TrimRight(base, "/"))
	if err != nil || (u.Scheme != "http" && u.Scheme != "https") || u.Hostname() == "" ||
		u.User != nil || u.Path != "" || u.RawQuery != "" || u.ForceQuery || u.Fragment != "" {
		return nil, fmt.Errorf("use a server origin such as http://mac-mini:8080")
	}
	return &Client{base: u.String(), http: &http.Client{
		CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse },
	}}, nil
}

type APIError struct {
	Status  int    `json:"-"`
	Code    string `json:"code"`
	Message string `json:"message"`
}

func (e *APIError) Error() string {
	return fmt.Sprintf("HTTP %d: %s", e.Status, e.Message)
}

func (c *Client) request(ctx context.Context, method, route string, body any) (*http.Response, error) {
	if !strings.HasPrefix(route, "/") || strings.HasPrefix(route, "//") {
		return nil, fmt.Errorf("use an API path starting with /")
	}
	var input io.Reader
	if body != nil {
		data, err := json.Marshal(body)
		if err != nil {
			return nil, err
		}
		input = bytes.NewReader(data)
	}
	req, err := http.NewRequestWithContext(ctx, method, c.base+route, input)
	if err != nil {
		return nil, err
	}
	if input != nil {
		req.Header.Set("Content-Type", "application/json")
	}
	resp, err := c.http.Do(req)
	if err != nil {
		return nil, err
	}
	if resp.StatusCode < 200 || resp.StatusCode >= 300 {
		defer resp.Body.Close()
		data, err := io.ReadAll(io.LimitReader(resp.Body, 64<<10))
		if err != nil {
			return nil, err
		}
		var result struct{ Error APIError }
		if json.Unmarshal(data, &result) != nil || result.Error.Message == "" {
			result.Error.Message = strings.TrimSpace(string(data))
			if result.Error.Message == "" {
				result.Error.Message = resp.Status
			}
		}
		result.Error.Status = resp.StatusCode
		return nil, &result.Error
	}
	return resp, nil
}

// Call runs a JSON operation. Use a full API path, e.g. /api/v1/config.
// Pass nil for a bodyless request or when no response JSON is expected.
func (c *Client) Call(ctx context.Context, method, route string, body, result any) error {
	resp, err := c.request(ctx, method, route, body)
	if err != nil {
		return err
	}
	defer resp.Body.Close()
	if result == nil || resp.StatusCode == http.StatusNoContent {
		_, err := io.Copy(io.Discard, resp.Body)
		return err
	}
	return json.NewDecoder(resp.Body).Decode(result)
}

// Watch delivers the latest snapshot and subsequent progress for one job.
// If the connection breaks before a terminal snapshot, callers may reconnect
// using the same ID. Watch never retries a submission.
func (c *Client) Watch(ctx context.Context, id int, update func(Job) error) error {
	resp, err := c.request(ctx, http.MethodGet, "/api/v1/jobs/"+strconv.Itoa(id)+"/events", nil)
	if err != nil {
		return err
	}
	defer resp.Body.Close()
	scanner := bufio.NewScanner(resp.Body)
	scanner.Buffer(make([]byte, 4096), 4<<20)
	var event string
	var data []string
	for scanner.Scan() {
		line := scanner.Text()
		switch {
		case strings.HasPrefix(line, "event:"):
			event = strings.TrimSpace(strings.TrimPrefix(line, "event:"))
		case strings.HasPrefix(line, "data:"):
			data = append(data, strings.TrimPrefix(strings.TrimPrefix(line, "data:"), " "))
		case line == "":
			if event == "progress" && len(data) > 0 {
				var job Job
				if err := json.Unmarshal([]byte(strings.Join(data, "\n")), &job); err != nil {
					return err
				}
				if err := update(job); err != nil {
					return err
				}
				if job.Finished {
					return nil
				}
			}
			event, data = "", nil
		}
	}
	if err := scanner.Err(); err != nil {
		return err
	}
	return io.ErrUnexpectedEOF
}
