use std::time::{Duration, Instant};

pub const PREPARE: Duration = Duration::from_secs(4);
pub const CAPTURE: Duration = Duration::from_secs(6);
const LIMIT: usize = 512;

#[derive(Clone, Copy)]
pub struct Energy(pub [u8; 18]);

#[derive(Default)]
pub struct Setup {
    windows: [Vec<(Duration, Energy)>; 4],
    calibrated_windows: [Vec<crate::calibrated_model::ModelRow>; 4],
    previous: Option<CompletedCapture>,
    capture_timeout: Option<Duration>,
    coverage: [Option<(Instant, Instant)>; 4],
    pub candidate_in_draft: bool,
    active: Option<(usize, Instant, Instant)>,
    pub fit: Option<Fit>,
    pub warning: Option<&'static str>,
    next: usize,
}

struct CompletedCapture {
    samples: Vec<(Duration, Energy)>,
    rows: Vec<crate::calibrated_model::ModelRow>,
    coverage: Option<(Instant, Instant)>,
    next: usize,
    fit: Option<Fit>,
}

pub struct Fit {
    pub baseline: [[u8; 18]; 4],
    pub thresholds: [u8; 18],
    pub overlap: bool,
    pub quality: [WindowQuality; 4],
}

#[derive(Default)]
pub struct WindowQuality {
    pub hits: usize,
    pub total: usize,
    pub near: usize,
    pub early_hits: usize,
    pub early_total: usize,
}

impl WindowQuality {
    fn summarize(rows: &[(Duration, Energy)], thresholds: &[u8; 18]) -> Self {
        let mut result = Self::default();
        for (offset, energy) in rows {
            // The strongest enabled channel determines the entry decision for a report.
            let margin = energy.0.iter().zip(thresholds)
                .filter(|(_, limit)| **limit != 0)
                .map(|(&value, &limit)| i16::from(value) - i16::from(limit))
                .max();
            let hit = margin.is_some_and(|value| value >= 0);
            result.total += 1;
            result.hits += usize::from(hit);
            result.near += usize::from(margin.is_some_and(|value| value.abs() <= 1));
            if *offset < CAPTURE / 2 {
                result.early_total += 1;
                result.early_hits += usize::from(hit);
            }
        }
        result
    }
}

impl Setup {
    pub fn stage(&self) -> usize { self.next }
    pub fn count(&self, stage: usize) -> usize { self.windows[stage].len() }

    pub fn start(&mut self, stage: usize, now: Instant) {
        self.start_capture(stage, now, None);
    }

    pub fn start_live(&mut self, stage: usize, now: Instant, timeout: Duration) {
        self.start_capture(stage, now, Some(timeout.max(Duration::from_millis(1))));
    }

    fn start_capture(&mut self, stage: usize, now: Instant, timeout: Option<Duration>) {
        if stage >= 4 || self.active.is_some() { return; }
        self.capture_timeout = timeout;
        if !self.windows[stage].is_empty() {
            self.previous = Some(CompletedCapture {
                samples: std::mem::take(&mut self.windows[stage]),
                rows: std::mem::take(&mut self.calibrated_windows[stage]),
                coverage: self.coverage[stage].take(),
                next: self.next,
                fit: self.fit.take(),
            });
        }
        self.next = stage;
        self.fit = None;
        self.warning = None;
        self.active = Some((stage, now + PREPARE, now + PREPARE + CAPTURE));
    }

    pub fn retained_reports(&self, stage: usize) -> Option<usize> {
        self.active.filter(|a| a.0 == stage)?;
        self.previous.as_ref().map(|old| old.samples.len())
    }

    pub fn cancel(&mut self) {
        if let Some((stage, _, _)) = self.active.take() {
            self.windows[stage].clear();
            self.calibrated_windows[stage].clear();
            self.coverage[stage] = None;
            if let Some(old) = self.previous.take() {
                self.windows[stage] = old.samples;
                self.calibrated_windows[stage] = old.rows;
                self.coverage[stage] = old.coverage;
                self.next = old.next;
                self.fit = old.fit;
            }
        }
    }

    pub fn countdown(&self, now: Instant) -> Option<(bool, Duration)> {
        self.active.map(|(_, begin, end)| if now < begin { (false, begin - now) }
            else { (true, end.saturating_duration_since(now)) })
    }

    pub fn sample(&mut self, received: Instant, energy: Energy) {
        if let Some((stage, begin, end)) = self.active {
            if (begin..end).contains(&received) && self.windows[stage].len() < LIMIT {
                let first = self.coverage[stage].map_or(received, |(first, _)| first);
                self.coverage[stage] = Some((first, received));
                self.windows[stage].push((received - begin, energy));
            }
        }
    }

    pub fn receive(&mut self, received: Instant, energy: Energy,
                   row: Option<crate::calibrated_model::ModelRow>) {
        let Some((stage, begin, end)) = self.active else { return; };
        if received >= end {
            self.finish_continuous(received);
            return;
        }
        if received < begin { return; }
        if let Some(timeout) = self.capture_timeout {
            let prior = self.coverage[stage].map_or(begin, |(_, last)| last);
            if received < prior || received.saturating_duration_since(prior) >= timeout {
                self.retry_interrupted_capture("Radar reports went stale during this posture. Retry with a continuous signal.");
                return;
            }
        }
        self.sample(received, energy);
        if let Some(row) = row { self.sample_calibrated(received, row); }
    }

    fn sample_calibrated(&mut self, received: Instant, row: crate::calibrated_model::ModelRow) {
        if let Some((stage, begin, end)) = self.active {
            if (begin..end).contains(&received) && self.calibrated_windows[stage].len() < LIMIT {
                self.calibrated_windows[stage].push(row);
            }
        }
    }

    pub fn model_windows(&self) -> [&[crate::calibrated_model::ModelRow]; 4] {
        self.calibrated_windows.each_ref().map(Vec::as_slice)
    }

    pub fn previous_session(&self, stage: usize, epoch: u64) -> bool {
        let rows = self.previous.as_ref()
            .filter(|_| self.active.is_some_and(|(index, _, _)| index == stage))
            .map_or(&self.calibrated_windows[stage], |old| &old.rows);
        rows.iter().any(|row| row.epoch != epoch)
    }

    pub fn captures_match(&self, epoch: u64) -> bool {
        self.model_windows().iter().all(|rows| !rows.is_empty() && rows.iter().all(|row| row.epoch == epoch))
    }

    pub fn fit_calibrated(&self, epoch: u64) -> Result<crate::calibrated_model::Fit, crate::calibrated_model::FitFailure> {
        use crate::calibrated_model::{CalibratedModel, FitFailure};
        if !self.captures_match(epoch) {
            return Err(FitFailure::SourceChanged);
        }
        CalibratedModel::fit(self.calibrated_windows.each_ref().map(|rows| rows.as_slice()))
    }

    pub fn finish_continuous(&mut self, now: Instant) {
        let Some((stage, _, end)) = self.active else { return; };
        if now < end { return; }
        if let Some(timeout) = self.capture_timeout {
            // Captures are half-open. A sample's expiry exactly at the
            // cutoff is outside the window, not a hole inside it.
            if !self.coverage[stage].is_some_and(|(_, last)| end.saturating_duration_since(last) <= timeout) {
                self.retry_interrupted_capture("The last radar report expired before this posture finished. Retry this capture.");
                return;
            }
        }
        self.finish(now);
    }

    pub fn interrupt_at(&mut self, timestamp: Instant, warning: &'static str) {
        let Some((_, _, end)) = self.active else { return; };
        if timestamp >= end { self.finish_continuous(timestamp); }
        else { self.retry_interrupted_capture(warning); }
    }

    pub fn interrupt_stale(&mut self, warning: &'static str) {
        let Some((stage, _, _)) = self.active else { return; };
        // The UI might repaint after the cutoff. The recorded sample's actual
        // expiry determines whether the prior half-open interval completed.
        if let Some(at) = self.coverage[stage].and_then(|(_, last)|
            self.capture_timeout.and_then(|timeout| last.checked_add(timeout))) {
            self.interrupt_at(at, warning);
        } else {
            self.retry_interrupted_capture(warning);
        }
    }

    pub fn retry_interrupted_capture(&mut self, warning: &'static str) {
        if self.active.is_none() { return; }
        self.cancel();
        self.warning = Some(warning);
    }

    pub fn finish(&mut self, now: Instant) {
        let Some((stage, _, end)) = self.active else { return; };
        if now < end { return; }
        if self.windows[stage].len() < 12 || !self.coverage[stage].is_some_and(|(first, last)|
            last.saturating_duration_since(first) >= Duration::from_secs(4)) {
            self.cancel();
            self.warning = Some("Too few fresh reports across this window. Check USB and retry the capture.");
            return;
        }
        self.active = None;
        self.previous = None;
        self.next = self.windows.iter().position(|samples| samples.len() < 12).unwrap_or(4);
        if self.next != 4 { return; }
        self.refit();
    }

    fn refit(&mut self) {
        let quantile = |stage: usize, gate: usize, percentile: usize| {
            let mut values: Vec<_> = self.windows[stage].iter().map(|(_, v)| v.0[gate]).collect();
            values.sort_unstable();
            values[(values.len() - 1) * percentile / 100]
        };
        let baseline = std::array::from_fn(|stage| std::array::from_fn(|gate| quantile(stage, gate, 50)));
        // Each enabled channel clears its empty-desk upper band. Require each
        // occupied posture to have at least one independently separated channel.
        let edge: [u8; 18] = std::array::from_fn(|gate| quantile(2, gate, 90).saturating_add(4).min(100));
        let thresholds = std::array::from_fn(|gate| {
            if edge[gate] < 100 && [0, 1, 3].into_iter().any(|s| quantile(s, gate, 20) > edge[gate]) {
                edge[gate]
            } else { 0 }
        });
        let overlap = [0, 1, 3].into_iter().any(|s|
            !(0..18).any(|g| thresholds[g] > 0 && quantile(s, g, 20) > thresholds[g]));
        let quality = self.windows.each_ref().map(|rows| WindowQuality::summarize(rows, &thresholds));
        self.fit = Some(Fit { baseline, thresholds, overlap, quality });
    }
}

const HEADER: &str = "PresSense engineering-gates 1";

impl Setup {
    pub fn export(&self, root: &std::path::Path) -> Result<std::path::PathBuf, String> {
        use std::io::Write;
        if self.fit.is_none() { return Err("Finish all four captures before exporting.".into()); }
        let dir = root.join("calibration-captures");
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let mut file = tempfile::Builder::new().prefix("session-").suffix(".gates")
            .tempfile_in(dir).map_err(|e| e.to_string())?;
        writeln!(file, "{HEADER}").map_err(|e| e.to_string())?;
        for (stage, rows) in self.windows.iter().enumerate() {
            for (offset, energy) in rows {
                write!(file, "{stage} {}", offset.as_micros()).map_err(|e| e.to_string())?;
                for value in energy.0 { write!(file, " {value}").map_err(|e| e.to_string())?; }
                writeln!(file).map_err(|e| e.to_string())?;
            }
        }
        file.as_file().sync_all().map_err(|e| e.to_string())?;
        file.keep().map(|(_, path)| path).map_err(|e| e.error.to_string())
    }

    fn parse(input: &str) -> Result<Self, &'static str> {
        let mut rows = input.lines();
        if rows.next() != Some(HEADER) { return Err("Unrecognized engineering-gates header."); }
        let mut session = Self::default();
        for row in rows {
            let mut fields = row.split_whitespace();
            let stage = fields.next().and_then(|v| v.parse::<usize>().ok()).filter(|n| *n < 4)
                .ok_or("Invalid stage.")?;
            let stamp = fields.next().and_then(|v| v.parse::<u64>().ok()).map(Duration::from_micros)
                .filter(|v| *v < CAPTURE).ok_or("Invalid capture timestamp.")?;
            let mut energy = [0; 18];
            for value in &mut energy {
                *value = fields.next().and_then(|v| v.parse::<u8>().ok()).filter(|v| *v <= 100)
                    .ok_or("Incomplete or invalid engineering gate report.")?;
            }
            let window = &mut session.windows[stage];
            if fields.next().is_some() || window.len() >= LIMIT ||
                window.last().is_some_and(|(previous, _)| *previous >= stamp) {
                return Err("Oversized, repeated or out-of-order report.");
            }
            window.push((stamp, Energy(energy)));
        }
        if session.windows.iter().any(|w| w.len() < 12 ||
            w.last().unwrap().0 - w.first().unwrap().0 < Duration::from_secs(4)) {
            return Err("Incomplete capture coverage.");
        }
        session.refit();
        Ok(session)
    }
}

#[cfg(debug_assertions)]
pub fn fixture_frames(path: &std::path::Path) -> Result<Vec<(Duration, crate::telemetry::Frame)>, String> {
    use crate::telemetry::{Frame, Presence};
    let bytes = crate::native::read(path, 250_000)?.ok_or("Synthetic fixture is missing.")?;
    let session = Setup::parse(std::str::from_utf8(&bytes).map_err(|e| e.to_string())?)?;
    Ok(session.windows.into_iter().enumerate().flat_map(|(stage, rows)| {
        rows.into_iter().map(move |(offset, energy)| {
            let mut motion = [0; 9];
            let mut still = [0; 9];
            motion.copy_from_slice(&energy.0[..9]);
            still.copy_from_slice(&energy.0[9..]);
            (Duration::from_secs(stage as u64 * CAPTURE.as_secs()) + offset,
                Frame { presence: Presence::Unknown, motion, still, gate: None, display_ok: false })
        })
    }).collect())
}

pub fn check_holdout(train: &std::path::Path, holdout: &std::path::Path) -> Result<String, String> {
    let read = |path: &std::path::Path| -> Result<String, String> {
        let bytes = crate::native::read(path, 250_000)?.ok_or("Capture file is missing.")?;
        String::from_utf8(bytes).map_err(|e| e.to_string())
    };
    let train = read(train)?;
    let holdout = read(holdout)?;
    let train_session = Setup::parse(&train)?;
    let validation = Setup::parse(&holdout)?;
    if train_session.windows.iter().zip(&validation.windows).any(|(a,b)|
        a.len() == b.len() && a.iter().zip(b).all(|(a,b)| a.1.0 == b.1.0)) {
        return Err("A fitted and held-out stage has identical evidence. Collect a separate session.".into());
    }
    describe_holdout(&train_session, &validation)
}

fn evidence_counts(fit: &Fit, validation: &Setup, hysteresis: u8) -> [(usize, usize); 4] {
    std::array::from_fn(|stage| {
        let rows = &validation.windows[stage];
        let occupied = rows.iter().filter(|(_, energy)| energy.0.iter().zip(&fit.thresholds)
            .any(|(&value, &threshold)| crate::comparison::gate_hit(threshold, value, hysteresis))).count();
        (occupied, rows.len())
    })
}

fn describe_holdout(train_session: &Setup, validation: &Setup) -> Result<String, String> {
    let fit = train_session.fit.as_ref().ok_or("Fit is unavailable.")?;
    let counts = evidence_counts(fit, validation, 0);
    Ok(format!("Training overlap: {}. Held-out gate evidence (Sit, Lean, Away, Return): {:?}. Entry thresholds only. Diagnostic only. Model approval: false. No profile changes.", fit.overlap, counts))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthetic_capture_quality_keeps_early_hits_and_uses_original_entry_thresholds() {
        let mut session = Setup::default();
        for stage in 0..4 {
            for i in 0..30 {
                let mut values = [0; 18];
                values[2] = match stage {
                    2 if i < 3 => 14,
                    2 => 10,
                    1 if i == 0 => 13,
                    _ => 30,
                };
                values[17] = 100; // Disabled by the empty-desk ceiling.
                session.windows[stage].push((Duration::from_millis(i * 200), Energy(values)));
            }
        }
        session.refit();
        let fit = session.fit.as_ref().unwrap();
        assert!(!fit.overlap && !session.candidate_in_draft);
        assert_eq!((fit.thresholds[2], fit.thresholds[17]), (14, 0));
        let away = &fit.quality[2];
        assert_eq!((away.hits, away.total, away.near), (3, 30, 3));
        assert_eq!((away.early_hits, away.early_total), (3, 15));
        assert_eq!((fit.quality[1].hits, fit.quality[1].near), (29, 1));
        for (quality, expected) in fit.quality.iter().zip(evidence_counts(fit, &session, 0)) {
            assert_eq!((quality.hits, quality.total), expected);
        }
        assert_eq!(session.windows[2][0].1.0[2], 14);
        session.start(2, Instant::now());
        assert!(session.fit.is_none() && session.count(2) == 0 && session.count(1) == 30);
        assert_eq!(session.retained_reports(2), Some(30));
        session.cancel();
        assert_eq!(session.fit.unwrap().quality[2].hits, 3);
    }

    #[test]
    fn quality_splits_by_elapsed_time_and_counts_each_report_once() {
        let rows = [(Duration::from_millis(2999), Energy([50; 18])),
                    (Duration::from_millis(3000), Energy([50; 18])),
                    (Duration::from_millis(3001), Energy([49; 18]))];
        let q = WindowQuality::summarize(&rows, &[50; 18]);
        assert_eq!((q.early_hits, q.early_total, q.hits, q.near), (1, 1, 2, 3));
        let disabled = WindowQuality::summarize(&rows, &[0; 18]);
        assert_eq!((disabled.hits, disabled.near), (0, 0));
    }

    #[test]
    fn equality_counts_away_evidence_without_approving_a_model() {
        fn windows(levels: [u8; 4]) -> Setup {
            let mut data = format!("{HEADER}\n");
            for (stage, level) in levels.into_iter().enumerate() {
                for i in 0..24 {
                    data.push_str(&format!("{stage} {} {level}{}\n", i * 220000, " 0".repeat(17)));
                }
            }
            Setup::parse(&data).unwrap()
        }
        let fit = windows([30, 30, 10, 30]);
        let validation = windows([31, 31, 14, 31]);
        let frozen = fit.fit.as_ref().unwrap();
        assert_eq!(frozen.thresholds[0], 14);
        assert_eq!(evidence_counts(frozen, &validation, 0)[2], (24, 24));
        let below = windows([31, 31, 13, 31]);
        assert_eq!(evidence_counts(frozen, &below, 0)[2], (0, 24));
        assert_eq!(evidence_counts(frozen, &below, 1)[2], (24, 24));
        assert_eq!(frozen.thresholds[0], 14);
        assert!(describe_holdout(&fit, &validation).unwrap().contains("Model approval: false"));
    }

    #[test]
    fn synthetic_sessions_capture_timed_energy_without_a_classifier() {
        for overlap in [false, true] {
            let mut sample = Setup::default();
            let now = Instant::now();
            for stage in 0..4 {
                let t = now + Duration::from_secs(20 * stage as u64);
                sample.start(stage, t);
                sample.sample(t, Energy([100; 18]));
                sample.sample(t + PREPARE + CAPTURE, Energy([100; 18]));
                for frame in 0..24 {
                    let mut energy = [3 + (frame % 4) as u8; 18];
                    if stage != 2 && !overlap { energy[stage] = 25 + (frame % 6) as u8; }
                    sample.sample(t + PREPARE + Duration::from_millis(220 * frame), Energy(energy));
                }
                sample.finish(t + PREPARE + CAPTURE);
                assert_eq!(sample.count(stage), 24);
            }
            let fit = sample.fit.unwrap();
            assert_eq!(fit.overlap, overlap);
            assert_eq!(fit.thresholds[2], 0);
        }
    }

    #[test]
    fn synthetic_replay_rejects_truncated_and_repeated_rows() {
        assert!(Setup::parse(&format!("{HEADER}\n0 0 5")).is_err());
        let row = format!("0 0 {}", ["5"; 18].join(" "));
        assert!(Setup::parse(&format!("{HEADER}\n{row}\n{row}")).is_err());
        let mut complete = String::from(HEADER);
        for stage in 0..4 {
            for index in 0..24 {
                complete.push_str(&format!("\n{stage} {} {}", index * 220_000, ["5"; 18].join(" ")));
            }
        }
        assert!(Setup::parse(&complete).unwrap().fit.unwrap().overlap);
    }

    #[test]
    fn sparse_and_cancelled_windows_do_not_advance() {
        let mut s = Setup::default();
        let t = Instant::now();
        s.start(0, t);
        s.cancel();
        assert!(s.countdown(t).is_none());
        s.start(0, t);
        s.sample(t + PREPARE, Energy([5; 18]));
        s.finish(t + PREPARE + CAPTURE);
        assert!(s.warning.is_some());
        assert_eq!(s.stage(), 0);
    }
}

#[test]
fn keep_completed_capture_until_replacement_passes() {
    let mut s = Setup::default();
    let t = Instant::now();
    for (attempt, samples) in [30, 0, 4, 8, 24].into_iter().enumerate() {
        let now = t + Duration::from_secs(12 * attempt as u64);
        s.start(0, now);
        for i in 0..samples {
            s.sample(now + PREPARE + Duration::from_millis(i * 200), Energy([attempt as u8; 18]));
        }
        match attempt {
            1 => s.cancel(),
            2 => s.retry_interrupted_capture("lost"),
            _ => s.finish(now + PREPARE + CAPTURE),
        }
        assert_eq!((s.count(0), s.stage()), (if attempt == 4 {24} else {30}, 1));
        assert_eq!(s.windows[0][0].1.0[0], if attempt == 4 {4} else {0});
    }
}
