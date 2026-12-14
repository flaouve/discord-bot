package moderation

import (
	"errors"
	"fmt"
	"math"
	"strconv"
	"strings"
	"time"
)

var errInvalidDurationFormat = errors.New("invalid duration: expected positive durations using w, d, h, m, s (e.g. 4d, 5h, 1w2d, 30m)")

const (
	dayDuration  = 24 * time.Hour
	weekDuration = 7 * dayDuration
)

// ParseDuration parses a positive duration composed of one or more <integer><unit>
// segments where unit is w (7d), d (24h), h, m, or s (case-insensitive, trimmed).
// Examples: "4d", "5h", "30m", "1w2d", "2h15m".
func ParseDuration(raw string) (time.Duration, error) {
	s := strings.TrimSpace(raw)
	if s == "" {
		return 0, errInvalidDurationFormat
	}

	var total time.Duration
	i := 0
	for i < len(s) {
		if s[i] < '0' || s[i] > '9' {
			return 0, errInvalidDurationFormat
		}

		var val int64
		for i < len(s) && s[i] >= '0' && s[i] <= '9' {
			digit := int64(s[i] - '0')
			if val > (math.MaxInt64-digit)/10 {
				return 0, fmt.Errorf("%w: value overflows time.Duration", errInvalidDurationFormat)
			}
			val = val*10 + digit
			i++
		}

		if i >= len(s) {
			return 0, errInvalidDurationFormat
		}

		var unit time.Duration
		switch s[i] {
		case 'w', 'W':
			unit = weekDuration
		case 'd', 'D':
			unit = dayDuration
		case 'h', 'H':
			unit = time.Hour
		case 'm', 'M':
			unit = time.Minute
		case 's', 'S':
			unit = time.Second
		default:
			return 0, errInvalidDurationFormat
		}
		i++

		if val > math.MaxInt64/int64(unit) {
			return 0, fmt.Errorf("%w: value overflows time.Duration", errInvalidDurationFormat)
		}
		seg := time.Duration(val) * unit
		if total > time.Duration(math.MaxInt64)-seg {
			return 0, fmt.Errorf("%w: total overflows time.Duration", errInvalidDurationFormat)
		}
		total += seg
	}

	if total <= 0 {
		return 0, errInvalidDurationFormat
	}
	return total, nil
}

// FormatDuration formats a positive duration concisely using w, d, h, m, s units.
func FormatDuration(d time.Duration) string {
	if d == 0 {
		return "0s"
	}
	if d < 0 {
		return d.String()
	}

	if d%time.Second != 0 && d < time.Second {
		return d.String()
	}

	var b strings.Builder
	writeUnit := func(unit time.Duration, suffix string) {
		if d >= unit {
			n := d / unit
			b.WriteString(strconv.FormatInt(int64(n), 10))
			b.WriteString(suffix)
			d %= unit
		}
	}

	writeUnit(weekDuration, "w")
	writeUnit(dayDuration, "d")
	writeUnit(time.Hour, "h")
	writeUnit(time.Minute, "m")
	writeUnit(time.Second, "s")

	if d > 0 {
		b.WriteString(d.String())
	}
	if b.Len() == 0 {
		return "0s"
	}
	return b.String()
}
