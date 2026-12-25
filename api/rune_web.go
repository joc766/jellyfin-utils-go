package main

import (
	"io/fs"
	"net/http"
	"strconv"
	"strings"
)

var runeWeb fs.FS

func registerRuneWeb(mux *http.ServeMux) {
	if runeWeb == nil {
		return
	}
	assets := http.StripPrefix("/app", http.FileServerFS(runeWeb))
	mux.HandleFunc("GET /app/", func(w http.ResponseWriter, r *http.Request) {
		name := strings.TrimPrefix(r.URL.Path, "/app/")
		if name != "" {
			info, err := fs.Stat(runeWeb, name)
			if err != nil || info.IsDir() {
				http.NotFound(w, r)
				return
			}
		}
		if strings.HasSuffix(name, ".wasm") {
			w.Header().Set("Content-Type", "application/wasm")
		}
		if strings.HasSuffix(name, ".webmanifest") {
			w.Header().Set("Content-Type", "application/manifest+json")
		}
		w.Header().Set("Cache-Control", "no-cache")
		w.Header().Set("Content-Security-Policy", "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; object-src 'none'; frame-ancestors 'self'; base-uri 'none'")
		if name == "app_bg.wasm" {
			w.Header().Add("Vary", "Accept-Encoding")
			if acceptsRuneGzip(r.Header.Values("Accept-Encoding")) {
				if _, err := fs.Stat(runeWeb, name+".gz"); err == nil {
					w.Header().Set("Content-Encoding", "gzip")
					r = r.Clone(r.Context())
					r.URL.Path += ".gz"
					r.URL.RawPath = ""
				}
			}
		}
		assets.ServeHTTP(w, r)
	})
}

func acceptsRuneGzip(values []string) bool {
	for _, coding := range strings.Split(strings.Join(values, ","), ",") {
		name, quality, parameter := strings.Cut(coding, ";")
		if !strings.EqualFold(strings.TrimSpace(name), "gzip") {
			continue
		}
		if !parameter {
			return true
		}
		key, value, found := strings.Cut(strings.TrimSpace(quality), "=")
		q, err := strconv.ParseFloat(strings.TrimSpace(value), 64)
		return found && strings.EqualFold(strings.TrimSpace(key), "q") && err == nil && q > 0 && q <= 1
	}
	return false
}
