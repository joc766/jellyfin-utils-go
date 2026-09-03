package ffmpeg

import (
	"slices"
	"testing"
)

func findPattern(t *testing.T, name string) patternMatcher {
	t.Helper()
	for _, p := range patterns {
		if p.name == name {
			return p
		}
	}
	t.Fatalf("no pattern named %q", name)
	return patternMatcher{}
}

type regexTestCase struct {
	name string
	line string
	want []string
}

func testPatternRegex(t *testing.T, tests []regexTestCase, patternName string) {
	p := findPattern(t, patternName)
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			got := p.re.FindStringSubmatch(tt.line)
			if got == nil {
				if tt.want != nil {
					t.Errorf("parseSpeed() = %v, want %v", got, tt.want)
				}
				return
			}
			if !slices.Equal(tt.want, got[1:]) {
				t.Errorf("parseSpeed() = %v, want %v", got[1:], tt.want)
			}
		})
	}
}

func Test_speedRegex(t *testing.T) {
	tests := []regexTestCase{
		{
			name: "test_1",
			line: "speed=6.8x",
			want: []string{"6.8"},
		}, {
			name: "test_2",
			line: "speed= 6.80x",
			want: []string{"6.80"},
		}, {
			name: "test_3",
			line: "speed=9.46x",
			want: []string{"9.46"},
		}, {
			name: "test_4",
			line: "speed=10.24x",
			want: []string{"10.24"},
		}, {
			name: "test_5",
			line: "frame=76",
			want: nil,
		},
	}
	testPatternRegex(t, tests, "speed")
}

func Test_outtimeRegex(t *testing.T) {
	tests := []regexTestCase{
		{
			name: "test_1",
			line: "out_time_us=6229333",
			want: []string{"6229333"},
		},
	}
	testPatternRegex(t, tests, "outtime")
}

func Test_sizeRegex(t *testing.T) {
	tests := []regexTestCase{
		{
			name: "test_1",
			line: "total_size=33030312",
			want: []string{"33030312"},
		},
		{
			name: "test_1",
			line: "total_size=985212840",
			want: []string{"985212840"},
		},
	}
	testPatternRegex(t, tests, "size")
}

func Test_formatSigDigits(t *testing.T) {
	tests := []struct {
		name string // description of this test case
		// Named input parameters for target function.
		val     string
		digits  int
		want    string
		wantErr bool
	}{
		{
			name:    "test 1",
			val:     "6.84",
			digits:  3,
			want:    "6.84",
			wantErr: false,
		}, {
			name:    "test 2",
			val:     "6.8",
			digits:  3,
			want:    "6.80",
			wantErr: false,
		}, {
			name:    "test 3",
			val:     "12.4",
			digits:  3,
			want:    "12.4",
			wantErr: false,
		}, {
			name:    "test 4",
			val:     "100.0",
			digits:  3,
			want:    "100",
			wantErr: false,
		}, {
			name:    "test 5",
			val:     "100",
			digits:  3,
			want:    "100",
			wantErr: false,
		}, {
			name:    "test 6",
			val:     "9",
			digits:  3,
			want:    "9.00",
			wantErr: false,
		},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			got, gotErr := formatSigDigits(tt.val, tt.digits)
			if gotErr != nil {
				if !tt.wantErr {
					t.Errorf("formatSigDigits() failed: %v", gotErr)
				}
				return
			}
			if tt.wantErr {
				t.Fatal("formatSigDigits() succeeded unexpectedly")
			}
			if tt.want != got {
				t.Errorf("formatSigDigits() = %v, want %v", got, tt.want)
			}
		})
	}
}
