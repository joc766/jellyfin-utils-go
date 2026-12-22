package ffmpeg

import (
	"context"
	"encoding/json"
	"fmt"
	"math"
	"os/exec"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"time"
)

var Presets = strings.Fields("ultrafast superfast veryfast faster fast medium slow slower veryslow placebo")
var Tunes = strings.Fields("film animation grain stillimage psnr ssim fastdecode zerolatency")

type Options struct {
	Source                            string
	Height                            int
	CRF                               *int
	RateControl                       string `json:",omitempty"`
	VideoKbps                         int    `json:",omitempty"`
	Preset, Tune, Deinterlace, Parity string
	Audio                             string
	Track                             int
	Tracks                            []int `json:",omitempty"`
	DetectCrop, Overwrite             bool
	Level41                           bool
}

type Stream struct {
	Type                    string `json:"codec_type"`
	Codec                   string `json:"codec_name"`
	Width, Height, Channels int
	FieldOrder              string `json:"field_order"`
	SAR                     string `json:"sample_aspect_ratio"`
	Rate                    string `json:"avg_frame_rate"`
	Transfer                string `json:"color_transfer"`
	Tags                    struct{ Language, Title string }
}

type Media struct {
	Video    Stream
	Audio    []Stream
	Duration float64
}

func Probe(ctx context.Context, path string) (Media, error) {
	ctx, cancel := context.WithTimeout(ctx, 15*time.Second)
	defer cancel()
	var info struct {
		Streams []Stream
		Format  struct{ Duration string }
	}
	var m Media
	data, err := exec.CommandContext(ctx, "ffprobe", "-v", "error", "-protocol_whitelist", "file",
		"-show_entries", "format=duration:stream=codec_type,codec_name,width,height,channels,field_order,sample_aspect_ratio,avg_frame_rate,color_transfer:stream_tags=language,title",
		"-of", "json", path).Output()
	if err != nil {
		return m, fmt.Errorf("ffprobe: %w", err)
	}
	if err = json.Unmarshal(data, &info); err != nil {
		return m, err
	}
	for _, s := range info.Streams {
		switch s.Type {
		case "video":
			if m.Video.Height == 0 {
				m.Video = s
			}
		case "audio":
			m.Audio = append(m.Audio, s)
		}
	}
	if m.Video.Height == 0 {
		return m, fmt.Errorf("no video stream")
	}
	if d, err := strconv.ParseFloat(info.Format.Duration, 64); err == nil && d > 0 && d < 1e10 {
		m.Duration = d
	}
	return m, nil
}

// Check the MP4 muxer before queueing a long video encode. A single audio
// packet is enough to test whether the muxer accepts the original codec.
func CheckAudioCopy(ctx context.Context, path string, track int) error {
	ctx, cancel := context.WithTimeout(ctx, 15*time.Second)
	defer cancel()
	cmd := exec.CommandContext(ctx, "ffmpeg", "-v", "error", "-nostdin", "-protocol_whitelist", "file",
		"-i", path, "-map", fmt.Sprintf("0:a:%d", track), "-c:a", "copy", "-frames:a", "1",
		"-movflags", "+delay_moov+frag_keyframe", "-f", "mp4", "pipe:1")
	return cmd.Run()
}

var cropPattern = regexp.MustCompile(`crop=\d+:\d+:\d+:\d+`)

func DetectCrop(ctx context.Context, path string, duration float64) (string, error) {
	ctx, cancel := context.WithTimeout(ctx, 45*time.Second)
	defer cancel()
	start := strconv.FormatFloat(min(duration/3, 900), 'f', 3, 64)
	log, err := exec.CommandContext(ctx, "ffmpeg", "-nostdin", "-protocol_whitelist", "file", "-ss", start, "-i", path, "-t", "10", "-vf", "cropdetect=round=2", "-an", "-sn", "-f", "null", "-").CombinedOutput()
	if err != nil {
		return "", fmt.Errorf("crop detection: %w", err)
	}
	matches := cropPattern.FindAllString(string(log), -1)
	if len(matches) == 0 {
		return "", fmt.Errorf("no crop detected; disable crop detection and retry")
	}
	return matches[len(matches)-1], nil
}

func ratio(value, sep string) float64 {
	a, b, _ := strings.Cut(value, sep)
	num, _ := strconv.Atoi(a)
	den, _ := strconv.Atoi(b)
	if num <= 0 || den <= 0 {
		return 0
	}
	return float64(num) / float64(den)
}

// Check High@4.1 picture and macroblock-rate limits before requesting a
// constrained encode. Do not silently lower the frame rate.
func checkLevel41(v Stream, height int, crop string) error {
	w, h := v.Width, v.Height
	if crop != "" {
		if _, err := fmt.Sscanf(crop, "crop=%d:%d:", &w, &h); err != nil {
			return err
		}
	}
	if height == 0 {
		height = h - h%2
	}
	sar := ratio(v.SAR, ":")
	if sar == 0 {
		sar = 1
	}
	fps := ratio(v.Rate, "/")
	if w <= 0 || h <= 0 || height <= 0 || fps == 0 {
		return fmt.Errorf("level 4.1 requires known dimensions and frame rate")
	}
	width := int(math.Round(float64(height)*float64(w)*sar/float64(h)/2)) * 2
	blocks := ((width + 15) / 16) * ((height + 15) / 16)
	if width > 4096 || blocks > 8192 || float64(blocks)*fps > 245760 {
		return fmt.Errorf("output exceeds level 4.1; reduce height or use automatic level")
	}
	return nil
}

// Args is the single-command interface for CRF encodes.
func (o Options) Args(input, output string, m Media, crop string) ([]string, error) {
	passes, err := o.EncodePasses(input, output, m, crop)
	if err != nil {
		return nil, err
	}
	if len(passes) != 1 {
		return nil, fmt.Errorf("two-pass encoding requires EncodePasses")
	}
	return passes[0], nil
}

// EncodePasses builds all commands from one filter chain. Run them in order
// in a private working directory so x264's stats and mbtree files stay together.
func (o Options) EncodePasses(input, output string, m Media, crop string) ([][]string, error) {
	if o.Source != "dvd" && o.Source != "bd" {
		return nil, fmt.Errorf("source must be dvd or bd")
	}
	var rate []string
	switch o.RateControl {
	case "", "crf":
		if o.VideoKbps != 0 {
			return nil, fmt.Errorf("target video bitrate requires two-pass encoding")
		}
		crf := 18
		if o.Source == "dvd" {
			crf = 20
		}
		if o.CRF != nil {
			crf = *o.CRF
		}
		if crf < 1 || crf > 51 {
			return nil, fmt.Errorf("High profile CRF must be 1–51")
		}
		rate = []string{"-crf", strconv.Itoa(crf)}
	case "two-pass":
		if o.CRF != nil {
			return nil, fmt.Errorf("choose either CRF or two-pass encoding")
		}
		if o.VideoKbps < 100 || o.VideoKbps > 100000 {
			return nil, fmt.Errorf("target video bitrate must be 0.1–100 Mb/s")
		}
		if o.Level41 && o.VideoKbps > 50000 {
			return nil, fmt.Errorf("level 4.1 limits video bitrate to 50 Mb/s")
		}
		rate = []string{"-b:v", strconv.Itoa(o.VideoKbps) + "k", "-passlogfile", "x264"}
	default:
		return nil, fmt.Errorf("choose CRF or two-pass encoding")
	}
	if o.Height != 0 && (o.Height < 2 || o.Height > 2160 || o.Height%2 != 0) {
		return nil, fmt.Errorf("height must be even, 2–2160")
	}
	if o.Preset == "" {
		o.Preset = "slow"
	}
	if !slices.Contains(Presets, o.Preset) || o.Tune != "" && !slices.Contains(Tunes, o.Tune) {
		return nil, fmt.Errorf("invalid x264 preset or tune")
	}
	if o.Parity == "" {
		o.Parity = "auto"
	}
	if !slices.Contains([]string{"auto", "tff", "bff"}, o.Parity) {
		return nil, fmt.Errorf("invalid field order")
	}
	var filters []string
	switch o.Deinterlace {
	case "", "auto":
		f := m.Video.FieldOrder
		if f != "progressive" {
			mode := "interlaced"
			if slices.Contains([]string{"tt", "bb", "tb", "bt"}, f) {
				mode = "all"
			}
			filters = append(filters, "yadif=send_frame:"+o.Parity+":"+mode)
		}
	case "yadif", "bwdif":
		filters = append(filters, o.Deinterlace+"=send_frame:"+o.Parity+":all")
	case "ivtc":
		filters = append(filters, "fieldmatch=order="+o.Parity, "yadif=send_frame:"+o.Parity+":interlaced", "decimate")
	case "off":
	default:
		return nil, fmt.Errorf("invalid deinterlacing mode")
	}
	width, height := m.Video.Width, m.Video.Height
	if crop != "" {
		if cropPattern.FindString(crop) != crop {
			return nil, fmt.Errorf("invalid crop")
		}
		if _, err := fmt.Sscanf(crop, "crop=%d:%d:", &width, &height); err != nil {
			return nil, fmt.Errorf("invalid crop: %w", err)
		}
		filters = append(filters, crop)
	}
	// The scale filter uses display aspect after cropping for anamorphic input.
	if ratio(m.Video.SAR, ":") != 1 || (o.Height != 0 && o.Height != height) || width%2 != 0 || height%2 != 0 {
		h := "ih"
		if o.Height != 0 {
			h = strconv.Itoa(o.Height)
		} else if height%2 != 0 {
			h = "trunc(ih/2)*2"
		}
		filters = append(filters, "scale=round("+h+"*dar/2)*2:"+h+":flags=lanczos", "setsar=1")
	}
	args := []string{"-v", "error", "-nostdin", "-n", "-progress", "pipe:1", "-nostats", "-protocol_whitelist", "file"}
	if o.Source == "dvd" {
		args = append(args, "-fflags", "+genpts")
	}
	args = append(args, "-i", input, "-map_metadata", "0", "-map_chapters", "0", "-sn", "-map", "0:v:0",
		"-c:v", "libx264", "-profile:v", "high", "-pix_fmt", "yuv420p",
		"-preset", o.Preset)
	args = append(args, rate...)
	if len(filters) != 0 {
		args = append(args, "-vf", strings.Join(filters, ","))
	}
	if o.Level41 {
		if err := checkLevel41(m.Video, o.Height, crop); err != nil {
			return nil, err
		}
		args = append(args, "-level:v", "4.1", "-refs:v", "4", "-maxrate:v", "50000k", "-bufsize:v", "62500k")
	}
	if o.Tune != "" {
		args = append(args, "-tune", o.Tune)
	}
	var passes [][]string
	if o.RateControl == "two-pass" {
		first := append(slices.Clone(args), "-pass", "1", "-an", "-f", "null", "-")
		passes = append(passes, first)
		args = append(args, "-pass", "2")
	}
	if o.Audio == "" {
		o.Audio = "surround"
		if len(m.Audio) == 0 {
			o.Audio = "none"
		}
	}
	if !slices.Contains([]string{"none", "stereo", "surround", "copy", "selected"}, o.Audio) {
		return nil, fmt.Errorf("invalid audio mode")
	}
	if o.Audio == "selected" {
		seen := make(map[int]bool)
		if len(o.Tracks) == 0 {
			return nil, fmt.Errorf("select at least one audio track or choose no audio")
		}
		for i, track := range o.Tracks {
			if track < 0 || track >= len(m.Audio) || seen[track] {
				return nil, fmt.Errorf("audio tracks must be available and unique")
			}
			seen[track] = true
			disposition := "0"
			if i == 0 {
				disposition = "default"
			}
			// Keep one AAC stream per selection, with the source channel layout.
			stream := strconv.Itoa(i)
			bitrate := min(512, 96*max(1, m.Audio[track].Channels))
			args = append(args, "-map", fmt.Sprintf("0:a:%d", track), "-c:a:"+stream, "aac",
				"-b:a:"+stream, fmt.Sprintf("%dk", bitrate), "-disposition:a:"+stream, disposition)
		}
	} else if o.Audio != "none" {
		if o.Track < 0 || o.Track >= len(m.Audio) {
			return nil, fmt.Errorf("audio track unavailable")
		}
		track := "0:a:" + strconv.Itoa(o.Track)
		args = append(args, "-map", track, "-c:a:0", "aac", "-ac:a:0", "2", "-ar:a:0", "48000", "-b:a:0", "256k",
			"-filter:a:0", "acompressor=threshold=-20dB:ratio=3,loudnorm=I=-18:TP=-1.5:LRA=10",
			"-disposition:a:0", "default", "-metadata:s:a:0", "title=Stereo AAC")
		if o.Audio == "copy" {
			args = append(args, "-map", track, "-c:a:1", "copy", "-disposition:a:1", "0")
		} else if o.Audio == "surround" && m.Audio[o.Track].Channels >= 6 {
			args = append(args, "-map", track, "-c:a:1", "aac", "-ac:a:1", "6", "-b:a:1", "512k", "-disposition:a:1", "0", "-metadata:s:a:1", "title=Surround 5.1")
		}
	}
	if o.Source == "dvd" {
		args = append(args, "-avoid_negative_ts", "make_zero")
	}
	args = append(args, "-movflags", "+faststart", "-f", "mp4", output)
	return append(passes, args), nil
}
