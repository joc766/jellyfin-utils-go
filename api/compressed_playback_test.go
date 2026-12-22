package main

import (
	"net/http"
	"net/http/httptest"
	"net/url"
	"testing"
)

func TestCompressedPlayback(t *testing.T) {
	s := testServer(t)
	const name = "compressed/movie/Film/Film.mp4"
	writeTestMedia(t, s.root, name, "video bytes")
	h := s.routes()
	checkVideoRange(t, h, "local", name, "video bytes")
	call(t, h, "GET", "/media/play?side=local&path="+url.QueryEscape(name)+"&revision=stale", "", 409)
	call(t, h, "GET", "/media/play?side=local&path=raw/movie/Film/Film.mp4", "", 400)
}

func checkVideoRange(t *testing.T, h http.Handler, side, name, content string) {
	t.Helper()
	query := url.Values{"side": {side}, "path": {name}}
	target := "/media/play?" + query.Encode()
	head := httptest.NewRequestWithContext(t.Context(), "HEAD", target, nil)
	headers := httptest.NewRecorder()
	h.ServeHTTP(headers, head)
	if headers.Code != 200 || headers.Header().Get("Accept-Ranges") != "bytes" || headers.Body.Len() != 0 {
		t.Fatalf("video HEAD: %d %v %q", headers.Code, headers.Header(), headers.Body.String())
	}
	r := httptest.NewRequestWithContext(t.Context(), "GET", target, nil)
	r.Header.Set("Range", "bytes=2-6")
	w := httptest.NewRecorder()
	h.ServeHTTP(w, r)
	if w.Code != 206 || w.Header().Get("Content-Type") != "video/mp4" || w.Body.String() != content[2:7] {
		t.Fatalf("direct video range: %d %v %q", w.Code, w.Header(), w.Body.String())
	}
}
