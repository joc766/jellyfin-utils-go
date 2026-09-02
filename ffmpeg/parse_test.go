package ffmpeg

import "testing"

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

func Test_parseSpeed(t *testing.T) {
	tests := []struct {
		name string // description of this test case
		// Named input parameters for target function.
		line  string
		want  bool
		want2 string
	}{
		{
			name:  "test_1",
			line:  "speed=6.8x",
			want:  true,
			want2: "6.80x",
		}, {
			name:  "test_2",
			line:  "speed= 6.8x",
			want:  true,
			want2: "6.80x",
		}, {
			name:  "test_3",
			line:  "speed=9.46x",
			want:  true,
			want2: "9.46x",
		}, {
			name:  "test_4",
			line:  "speed=10.24x",
			want:  true,
			want2: "10.2x",
		}, {
			name:  "test_5",
			line:  "frame=76",
			want:  false,
			want2: "",
		},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			got, got2 := parseSpeed(tt.line)
			if tt.want != got {
				t.Errorf("parseSpeed() = %v, want %v", got, tt.want)
			}
			if tt.want2 != got2 {
				t.Errorf("parseSpeed() = %v, want %v", got2, tt.want2)
			}
		})
	}
}

func Test_parseOutTime(t *testing.T) {
	tests := []struct {
		name string // description of this test case
		// Named input parameters for target function.
		line  string
		want  bool
		want2 int
	}{
		{
			name:  "test_1",
			line:  "out_time_us=6229333",
			want:  true,
			want2: 6229333,
		},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			got, got2 := parseOutTime(tt.line)
			if got != tt.want {
				t.Errorf("parseOutTime() = %v, want %v", got, tt.want)
			}
			if got2 != tt.want2 {
				t.Errorf("parseOutTime() = %v, want %v", got2, tt.want2)
			}
		})
	}
}

func Test_parseSize(t *testing.T) {
	tests := []struct {
		name string // description of this test case
		// Named input parameters for target function.
		line  string
		want  bool
		want2 int64
	}{
		{
			name:  "test_1",
			line:  "total_size=33030312",
			want:  true,
			want2: 33030312,
		},
		{
			name:  "test_1",
			line:  "total_size=985212840",
			want:  true,
			want2: 985212840,
		},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			got, got2 := parseSize(tt.line)
			if got != tt.want {
				t.Errorf("parseSize() = %v, want %v", got, tt.want)
			}
			if got2 != tt.want2 {
				t.Errorf("parseSize() = %v, want %v", got2, tt.want2)
			}
		})
	}
}
