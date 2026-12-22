package main

import (
	"context"
	"encoding/xml"
	"errors"
	"net/http"
	"os/exec"
	"runtime"
	"strings"
	"time"
)

const opticalDrives = "optical-drive:"

type trayStatus struct {
	Tray struct {
		State string `xml:"value,attr"`
	} `xml:"trayState"`
	Media  *struct{} `xml:"mediaIsPresent"`
	Info   *struct{} `xml:"mediaInfo"`
	Busy   *struct{} `xml:"mediaIsBusy"`
	Moving *struct{} `xml:"mediaIsInTransition"`
}

func readTrays(ctx context.Context) ([]trayStatus, error) {
	output, err := exec.CommandContext(ctx, "/usr/bin/drutil", "status", "-xml").Output()
	if err != nil {
		return nil, err
	}
	return parseTrayStatus(output)
}

func parseTrayStatus(output []byte) ([]trayStatus, error) {
	var status struct {
		XMLName xml.Name     `xml:"statusdoc"`
		Trays   []trayStatus `xml:"statusfordevice>deviceStatus"`
	}
	if err := xml.Unmarshal(output, &status); err != nil {
		return nil, err
	}
	if len(status.Trays) == 0 {
		return nil, errors.New("no optical drive reported its status")
	}
	for _, tray := range status.Trays {
		if tray.Tray.State != "open" && tray.Tray.State != "closed" {
			return nil, errors.New("the drive did not report whether its tray is open")
		}
	}
	return status.Trays, nil
}

func (s server) canEjectDisc() bool {
	return s.live && runtime.GOOS == "darwin"
}

func (s server) ejectDisc(w http.ResponseWriter, r *http.Request) {
	s.operateTray(w, r, "eject", "eject the disc")
}

func (s server) openTray(w http.ResponseWriter, r *http.Request) {
	s.operateTray(w, r, "open", "open the empty tray")
}

func (s server) operateTray(w http.ResponseWriter, r *http.Request, action, description string) {
	if checkSettingsOrigin.Check(r) != nil {
		http.Error(w, "Use the panel to operate the optical drive", http.StatusForbidden)
		return
	}
	if !s.canEjectDisc() {
		http.Error(w, "Tray controls are available on macOS with live disc access enabled", http.StatusNotImplemented)
		return
	}
	release, err := s.queue.ReserveFile(opticalDrives)
	if err != nil {
		http.Error(w, "Wait for queued or active disc jobs to finish before using the tray controls.", http.StatusConflict)
		return
	}
	defer release()

	ctx, cancel := context.WithTimeout(r.Context(), 10*time.Second)
	defer cancel()
	if action == "open" {
		trays, err := readTrays(ctx)
		if err != nil {
			http.Error(w, "Could not confirm the tray is empty: "+err.Error(), http.StatusServiceUnavailable)
			return
		}
		for _, tray := range trays {
			if tray.Media != nil || tray.Info != nil || tray.Busy != nil || tray.Moving != nil {
				http.Error(w, "The drive is loaded or busy. Use Eject disc before opening an empty tray.", http.StatusConflict)
				return
			}
		}
	}
	output, err := exec.CommandContext(ctx, "/usr/bin/drutil", "tray", action).CombinedOutput()
	if err != nil {
		message := strings.TrimSpace(string(output))
		if message == "" {
			message = err.Error()
		}
		http.Error(w, "Could not "+description+": "+message, http.StatusServiceUnavailable)
		return
	}
	trays, err := readTrays(ctx)
	if err != nil {
		http.Error(w, "Command sent, but could not confirm the drive status: "+err.Error(), http.StatusServiceUnavailable)
		return
	}
	for _, tray := range trays {
		if tray.Tray.State == "closed" && (action == "open" || tray.Media != nil || tray.Info != nil || tray.Moving != nil) {
			http.Error(w, "Command sent, but the drive still reports the tray closed.", http.StatusConflict)
			return
		}
	}
	w.WriteHeader(http.StatusNoContent)
}
