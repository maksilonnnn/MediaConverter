//! Parser for FFmpeg `-progress pipe:1` output and batch progress aggregation.

/// One completed `-progress` record (emitted when `progress=continue|end` is seen).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProgressUpdate {
    /// Processed media time in microseconds (`out_time_us`), `None` when `N/A`.
    pub out_time_us: Option<u64>,
    pub frame: Option<u64>,
    pub fps: Option<f64>,
    pub speed: Option<f64>,
    pub total_size: Option<u64>,
    pub is_end: bool,
}

/// Incremental line parser for the key=value stream written by `-progress pipe:1`.
#[derive(Debug, Default)]
pub struct ProgressParser {
    cur: ProgressUpdate,
}

impl ProgressParser {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds a single line (without trailing newline). Returns a completed record when the
    /// line is `progress=continue` or `progress=end`.
    pub fn feed_line(&mut self, raw_line: &str) -> Option<ProgressUpdate> {
        let line = raw_line.trim_end_matches(['\r', '\n']);
        let Some((key, value)) = line.split_once('=') else { return None };
        let key = key.trim();
        let value = value.trim();
        match key {
            "out_time_us" => self.cur.out_time_us = parse_u64(value),
            "out_time" => {
                if self.cur.out_time_us.is_none() {
                    self.cur.out_time_us = parse_hms_to_us(value);
                }
            }
            "frame" => self.cur.frame = parse_u64(value),
            "fps" => self.cur.fps = parse_f64(value),
            "speed" => self.cur.speed = parse_speed(value),
            "total_size" => self.cur.total_size = parse_u64(value),
            "progress" => {
                if value == "end" {
                    self.cur.is_end = true;
                    let done = std::mem::take(&mut self.cur);
                    return Some(done);
                }
                if value == "continue" {
                    let done = std::mem::take(&mut self.cur);
                    return Some(done);
                }
            }
            _ => {}
        }
        None
    }

    /// Last built record even if no `progress=` terminator was seen yet.
    pub fn pending(&self) -> &ProgressUpdate {
        &self.cur
    }
}

fn parse_u64(v: &str) -> Option<u64> {
    if v.eq_ignore_ascii_case("N/A") || v.is_empty() {
        None
    } else {
        v.parse::<u64>().ok()
    }
}

fn parse_f64(v: &str) -> Option<f64> {
    if v.eq_ignore_ascii_case("N/A") || v.is_empty() {
        None
    } else {
        v.parse::<f64>().ok().filter(|x| x.is_finite())
    }
}

fn parse_speed(v: &str) -> Option<f64> {
    // e.g. "1.23x" or " 149x" or "N/A"
    let t = v.trim().trim_end_matches('x').trim();
    parse_f64(t)
}

/// Parses `HH:MM:SS.micro` into microseconds.
pub fn parse_hms_to_us(v: &str) -> Option<u64> {
    if v.eq_ignore_ascii_case("N/A") || v.is_empty() {
        return None;
    }
    let (neg, v) = match v.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, v),
    };
    let mut parts = v.split(':');
    let h: u64 = parts.next()?.parse().ok()?;
    let m: u64 = parts.next()?.parse().ok()?;
    let sec_part = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    let (sec_str, frac_str) = match sec_part.split_once('.') {
        Some((s, f)) => (s, f),
        None => (sec_part, ""),
    };
    let s: u64 = sec_str.parse().ok()?;
    let mut us: u64 = 0;
    if !frac_str.is_empty() {
        let mut digits: String = frac_str.chars().take(6).collect();
        while digits.len() < 6 {
            digits.push('0');
        }
        us = digits.parse().ok()?;
    }
    let total = ((h * 60 + m) * 60 + s) * 1_000_000 + us;
    Some(if neg { 0 } else { total })
}

/// Computes per-job weights for batch progress: known durations are used as-is;
/// jobs with unknown duration receive the average known duration, or 1 when nothing is known.
pub fn compute_weights(durations_ms: &[Option<u64>]) -> Vec<u64> {
    let known: Vec<u64> = durations_ms.iter().filter_map(|d| *d).filter(|d| *d > 0).collect();
    let fallback = if known.is_empty() {
        1
    } else {
        let sum: u128 = known.iter().map(|d| *d as u128).sum();
        ((sum / known.len() as u128) as u64).max(1)
    };
    durations_ms
        .iter()
        .map(|d| match d {
            Some(v) if *v > 0 => *v,
            _ => fallback,
        })
        .collect()
}

/// Aggregates batch progress from job weights and the media position of any
/// number of concurrently active jobs. `overall_fraction` sums finished job
/// weights plus the partial fractions of all active (not yet finished) jobs.
#[derive(Debug, Clone)]
pub struct ProgressAggregator {
    weights: Vec<u64>,
    total_weight: u64,
    done: Vec<bool>,
    active: Vec<bool>,
    fractions: Vec<f64>,
    /// Last index selected through the single-job compatibility helpers.
    current_index: Option<usize>,
}

impl ProgressAggregator {
    pub fn new(weights: Vec<u64>) -> Self {
        let weights: Vec<u64> = weights.into_iter().map(|w| w.max(1)).collect();
        let total_weight = weights.iter().sum();
        let len = weights.len();
        ProgressAggregator {
            weights,
            total_weight,
            done: vec![false; len],
            active: vec![false; len],
            fractions: vec![0.0; len],
            current_index: None,
        }
    }

    /// Marks job `index` as started/active for parallel batches.
    pub fn set_active(&mut self, index: usize) {
        if let Some(active) = self.active.get_mut(index) {
            *active = true;
        }
        if let Some(fraction) = self.fractions.get_mut(index) {
            *fraction = 0.0;
        }
    }

    /// Updates progress of a specific active job. `position_us` is processed
    /// media time; `duration_ms` the job's total duration (`None` = unknown).
    pub fn update_job(&mut self, index: usize, position_us: Option<u64>, duration_ms: Option<u64>) {
        let fraction = match (position_us, duration_ms) {
            (Some(pos), Some(dur)) if dur > 0 => {
                (pos as f64 / (dur as f64 * 1000.0)).clamp(0.0, 1.0)
            }
            _ => 0.0,
        };
        if let Some(current) = self.fractions.get_mut(index) {
            *current = fraction;
        }
    }

    /// Marks a specific job as finished (counts its full weight once).
    pub fn finish_job(&mut self, index: usize) {
        if let Some(done) = self.done.get_mut(index) {
            *done = true;
        }
        if let Some(active) = self.active.get_mut(index) {
            *active = false;
        }
        if let Some(fraction) = self.fractions.get_mut(index) {
            *fraction = 0.0;
        }
        if self.current_index == Some(index) {
            self.current_index = None;
        }
    }

    /// Single-job compatibility helper: marks `index` as the current active job.
    pub fn set_current(&mut self, index: usize) {
        self.set_active(index);
        self.current_index = Some(index);
    }

    /// Updates progress of the current job. `position_us` is processed media time;
    /// `duration_ms` the job's total duration (`None` = unknown, indeterminate).
    pub fn update_current(&mut self, position_us: Option<u64>, duration_ms: Option<u64>) {
        if let Some(index) = self.current_index {
            self.update_job(index, position_us, duration_ms);
        }
    }

    /// Marks the current job as finished (adds its full weight once).
    pub fn finish_current(&mut self) {
        if let Some(index) = self.current_index.take() {
            self.finish_job(index);
        }
    }

    /// Overall fraction in `0.0..=1.0`.
    pub fn overall_fraction(&self) -> f64 {
        if self.total_weight == 0 {
            return 1.0;
        }
        let finished: u64 = self
            .weights
            .iter()
            .zip(self.done.iter())
            .filter(|(_, done)| **done)
            .map(|(weight, _)| *weight)
            .sum();
        let active: f64 = self
            .weights
            .iter()
            .zip(self.done.iter())
            .zip(self.active.iter())
            .zip(self.fractions.iter())
            .filter(|(((_, done), active), _)| !**done && **active)
            .map(|(((weight, _), _), fraction)| *weight as f64 * fraction.clamp(0.0, 1.0))
            .sum();
        ((finished as f64 + active) / self.total_weight as f64).clamp(0.0, 1.0)
    }
}

/// Formats milliseconds as `MM:SS` or `H:MM:SS` (language-neutral).
pub fn format_duration_ms(ms: u64) -> String {
    let total_secs = ms / 1000;
    let h = total_secs / 3600;
    let m = (total_secs % 3600) / 60;
    let s = total_secs % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed_all(parser: &mut ProgressParser, text: &str) -> Vec<ProgressUpdate> {
        let mut out = Vec::new();
        for line in text.lines() {
            if let Some(u) = parser.feed_line(line) {
                out.push(u);
            }
        }
        out
    }

    #[test]
    fn parses_real_ffmpeg_output() {
        let sample = "\
bitrate= 198.3kbits/s
total_size=49572
out_time_us=2000000
out_time_ms=2000000
out_time=00:00:02.000000
dup_frames=0
drop_frames=0
speed= 149x
progress=end
";
        let mut p = ProgressParser::new();
        let updates = feed_all(&mut p, sample);
        assert_eq!(updates.len(), 1);
        let u = &updates[0];
        assert_eq!(u.out_time_us, Some(2_000_000));
        assert_eq!(u.total_size, Some(49_572));
        assert_eq!(u.fps, None);
        assert_eq!(u.speed, Some(149.0));
        assert!(u.is_end);
    }

    #[test]
    fn handles_na_and_continuation() {
        let sample = "\
frame=10
fps=25.00
out_time_us=N/A
out_time=N/A
speed=N/A
progress=continue
frame=20
fps=24.50
out_time_us=1500000
speed=1.5x
progress=continue
";
        let mut p = ProgressParser::new();
        let updates = feed_all(&mut p, sample);
        assert_eq!(updates.len(), 2);
        assert_eq!(updates[0].frame, Some(10));
        assert_eq!(updates[0].fps, Some(25.0));
        assert_eq!(updates[0].out_time_us, None);
        assert_eq!(updates[0].speed, None);
        assert!(!updates[0].is_end);
        assert_eq!(updates[1].out_time_us, Some(1_500_000));
        assert_eq!(updates[1].speed, Some(1.5));
    }

    #[test]
    fn truncated_stream_without_terminator_leaves_pending_only() {
        let mut p = ProgressParser::new();
        let updates = feed_all(&mut p, "frame=5\nout_time_us=100\n");
        assert!(updates.is_empty());
        assert_eq!(p.pending().out_time_us, Some(100));
    }

    #[test]
    fn hms_fallback_and_hours() {
        let mut p = ProgressParser::new();
        let updates = feed_all(&mut p, "out_time=01:02:03.5\nprogress=continue\n");
        assert_eq!(updates[0].out_time_us, Some(((1 * 60 + 2) * 60 + 3) * 1_000_000 + 500_000));
        assert_eq!(parse_hms_to_us("00:00:02.000000"), Some(2_000_000));
        assert_eq!(parse_hms_to_us("N/A"), None);
        assert_eq!(parse_hms_to_us("garbage"), None);
    }

    #[test]
    fn weights_use_durations_or_equal_fallback() {
        assert_eq!(compute_weights(&[Some(1000), Some(3000)]), vec![1000, 3000]);
        assert_eq!(compute_weights(&[None, None, None]), vec![1, 1, 1]);
        // Unknown duration receives the average of known ones.
        assert_eq!(compute_weights(&[Some(1000), None, Some(3000)]), vec![1000, 2000, 3000]);
        assert_eq!(compute_weights(&[Some(0), Some(0)]), vec![1, 1]);
    }

    #[test]
    fn aggregator_tracks_overall_progress() {
        let mut agg = ProgressAggregator::new(vec![1000, 3000]);
        assert_eq!(agg.overall_fraction(), 0.0);
        agg.set_current(0);
        agg.update_current(Some(500_000), Some(1000));
        assert!((agg.overall_fraction() - 0.125).abs() < 1e-9);
        agg.finish_current();
        agg.set_current(1);
        agg.update_current(Some(1_500_000), Some(3000));
        assert!((agg.overall_fraction() - (0.25 + 0.375)).abs() < 1e-9);
        agg.finish_current();
        assert_eq!(agg.overall_fraction(), 1.0);
        // Re-visiting a finished job never pushes progress past 100%.
        agg.set_current(1);
        agg.update_current(Some(1_500_000), None);
        assert_eq!(agg.overall_fraction(), 1.0);
        // Unknown duration never advances the fraction of a running job.
        let mut unknown = ProgressAggregator::new(vec![1000, 3000]);
        unknown.set_current(1);
        unknown.update_current(Some(1_500_000), None);
        assert_eq!(unknown.overall_fraction(), 0.0);
    }

    #[test]
    fn aggregator_tracks_multiple_active_jobs() {
        let mut agg = ProgressAggregator::new(vec![1000, 2000, 1000]);
        agg.set_active(0);
        agg.set_active(1);
        agg.update_job(0, Some(500_000), Some(1000));
        agg.update_job(1, Some(1_000_000), Some(2000));
        // 0.5*1000 + 0.5*2000 = 1500 of 4000.
        assert!((agg.overall_fraction() - 0.375).abs() < 1e-9);
        agg.finish_job(0);
        // Job 0 is fully counted (1000), job 1 remains half (1000).
        assert!((agg.overall_fraction() - 0.5).abs() < 1e-9);
        agg.set_active(2);
        agg.update_job(2, Some(1_000_000), Some(1000));
        assert!((agg.overall_fraction() - 0.75).abs() < 1e-9);
        agg.finish_job(1);
        agg.finish_job(2);
        assert_eq!(agg.overall_fraction(), 1.0);
        // Updates for a finished job never push overall progress past 100%.
        agg.set_active(1);
        agg.update_job(1, Some(2_000_000), Some(2000));
        assert_eq!(agg.overall_fraction(), 1.0);
    }

    #[test]
    fn duration_formatting() {
        assert_eq!(format_duration_ms(0), "00:00");
        assert_eq!(format_duration_ms(61_000), "01:01");
        assert_eq!(format_duration_ms(3_661_000), "1:01:01");
    }
}
