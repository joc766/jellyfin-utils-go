package main

import (
	"encoding/json"
	"os"
	"path/filepath"
	"testing"
)

func TestParseRemoteStorage(t *testing.T) {
	stats, err := parseRemoteStorage("1000 400 4096\n")
	if err != nil || stats.Total != 4096000 || stats.Available != 1638400 {
		t.Fatal(stats, err)
	}
	for _, bad := range []string{"", "1 2", "0 0 4096", "100 200 4096", "100 50 0", "-1 0 4096", "x 1 2"} {
		if _, err := parseRemoteStorage(bad); err == nil {
			t.Errorf("accepted invalid remote stats %q", bad)
		}
	}
}

func TestRemoteStorage(t *testing.T) {
	s := catalogServer(t, t.TempDir(), filepath.Join(t.TempDir(), "library.sqlite"))
	h := s.routes()
	// A fresh catalog has no Jellyfin destination configured.
	call(t, h, "GET", "/storage?side=remote", "", 503)

	host, base := "jellyfin.example", "/srv/jellyfin"
	if err := s.preferences().save(settingsUpdate{JellyfinHost: &host, JellyfinBase: &base}); err != nil {
		t.Fatal(err)
	}
	bin := t.TempDir()
	fakeSSH := func(script string) {
		t.Helper()
		if err := os.WriteFile(filepath.Join(bin, "ssh"), []byte("#!/bin/sh\n"+script), 0755); err != nil {
			t.Fatal(err)
		}
	}
	t.Setenv("PATH", bin+":"+os.Getenv("PATH"))

	fakeSSH("printf '1000 400 4096\\n'\n")
	var disk struct{ Total, Available uint64 }
	if err := json.Unmarshal([]byte(call(t, h, "GET", "/storage?side=remote", "", 200)), &disk); err != nil ||
		disk.Total != 4096000 || disk.Available != 1638400 {
		t.Fatal(disk, err)
	}

	fakeSSH("echo 'ssh: connect to host jellyfin.example: Connection refused' >&2; exit 255\n")
	call(t, h, "GET", "/storage?side=remote", "", 503)

	fakeSSH("printf 'garbage\\n'\n")
	call(t, h, "GET", "/storage?side=remote", "", 503)
}
