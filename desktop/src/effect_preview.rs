//! Bounded synthetic Effects strip framing. No display operations or raw
//! sensor data can be expressed by this protocol.
use std::io::{self, Read, Write};

pub(crate) const CONTROL_EPOCH: u64 = u64::MAX;
const FRAMES: usize = 21;
const HEIGHT: usize = 9;
const WIDTH: usize = 32;
const PACKED: usize = FRAMES * HEIGHT * WIDTH / 2;

pub(crate) fn effective_fade(saved_ms: u64, reduced_motion: bool) -> u64 {
    if reduced_motion { 0 } else { saved_ms }
}

pub(crate) fn before_deadline(now: std::time::Instant, deadline: std::time::Instant) -> bool { now < deadline }

pub(crate) struct Strip {
    pixels: Box<[u8; PACKED]>,
    pub duration_ms: u16,
}

impl Strip {
    pub fn pack(frames: &[Vec<Vec<u8>>], duration: u64) -> Option<Self> {
        if frames.len() != FRAMES || duration > 10_000
            || frames.iter().any(|frame| frame.len() != HEIGHT ||
                frame.iter().any(|row| row.len() != WIDTH || row.iter().any(|shade| *shade > 9))) {
            return None;
        }
        let mut pixels = Box::new([0; PACKED]);
        for (offset, row) in frames.iter().flatten().enumerate() {
            for (pair, nibbles) in row.chunks_exact(2).enumerate() {
                pixels[offset * (WIDTH / 2) + pair] = nibbles[0] << 4 | nibbles[1];
            }
        }
        Some(Self { pixels, duration_ms: duration as u16 })
    }

    pub fn step(&self, elapsed: std::time::Duration) -> (usize, bool) {
        if self.duration_ms == 0 { return (FRAMES - 1, false); }
        let index = (elapsed.as_millis().saturating_mul((FRAMES - 1) as u128) /
            u128::from(self.duration_ms)).min((FRAMES - 1) as u128) as usize;
        (index, index != FRAMES - 1)
    }

    pub fn frame(&self, index: usize) -> Option<[[u8; WIDTH]; HEIGHT]> {
        if index >= FRAMES { return None; }
        let mut frame = [[0; WIDTH]; HEIGHT];
        let mut data = self.pixels[index * HEIGHT * WIDTH / 2..][..HEIGHT * WIDTH / 2].iter().copied();
        for row in &mut frame {
            for pair in row.chunks_exact_mut(2) {
                let byte = data.next()?;
                pair[0] = byte >> 4;
                pair[1] = byte & 0x0f;
            }
        }
        Some(frame)
    }
}

pub(crate) struct Report {
    pub focus_epoch: u64,
    pub request: u64,
    pub strip: Option<Strip>,
}

impl Report {
    pub fn write(&self, out: &mut impl Write, generation: u64) -> io::Result<()> {
        let mut frame = Vec::with_capacity(35 + PACKED);
        frame.extend_from_slice(&generation.to_le_bytes());
        frame.extend_from_slice(&CONTROL_EPOCH.to_le_bytes());
        frame.extend_from_slice(&self.focus_epoch.to_le_bytes());
        frame.extend_from_slice(&self.request.to_le_bytes());
        frame.push(u8::from(self.strip.is_some()));
        if let Some(strip) = &self.strip {
            frame.extend_from_slice(&strip.duration_ms.to_le_bytes());
            frame.extend_from_slice(strip.pixels.as_slice());
        }
        out.write_all(&frame)
    }

    pub fn read(input: &mut impl Read) -> io::Result<Self> {
        let invalid = || io::Error::from(io::ErrorKind::InvalidData);
        let mut head = [0; 17];
        input.read_exact(&mut head)?;
        let focus_epoch = u64::from_le_bytes(head[..8].try_into().unwrap());
        let request = u64::from_le_bytes(head[8..16].try_into().unwrap());
        if focus_epoch == 0 || focus_epoch > (u64::MAX >> 1) || request == 0 { return Err(invalid()); }
        let strip = match head[16] {
            0 => None,
            1 => {
                let mut duration = [0; 2];
                input.read_exact(&mut duration)?;
                let duration_ms = u16::from_le_bytes(duration);
                if duration_ms > 10_000 { return Err(invalid()); }
                let mut pixels = Box::new([0; PACKED]);
                input.read_exact(pixels.as_mut_slice())?;
                if pixels.iter().any(|byte| byte >> 4 > 9 || byte & 0x0f > 9) { return Err(invalid()); }
                Some(Strip { pixels, duration_ms })
            }
            _ => return Err(invalid()),
        };
        Ok(Self { focus_epoch, request, strip })
    }
}

pub(crate) struct Job {
    deadline: std::time::Instant,
    cancelled: std::sync::Arc<std::sync::atomic::AtomicBool>,
    result: std::sync::mpsc::Receiver<Option<Strip>>,
}

impl Job {
    pub fn new(helper: std::path::PathBuf, saved_profile: String, duration: u64, repaint: eframe::egui::Context) -> Option<Self> {
        use std::sync::atomic::Ordering;
        Self::start(repaint, move |until, stop| {
            if stop.load(Ordering::Acquire) { return None; }
            let frames = crate::native::preview_using(&helper, &saved_profile,
                |command| crate::owner::run_bounded(command, until, stop)).ok()?;
            Strip::pack(&frames, duration)
        })
    }

    fn start(
        repaint: eframe::egui::Context,
        run: impl FnOnce(std::time::Instant, &std::sync::atomic::AtomicBool) -> Option<Strip> + Send + 'static,
    ) -> Option<Self> {
        use std::sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}, mpsc};
        use std::time::{Duration, Instant};
        static ACTIVE: Mutex<()> = Mutex::new(());
        let deadline = Instant::now() + Duration::from_secs(3);
        let cancelled = Arc::new(AtomicBool::new(false));
        let stop = cancelled.clone();
        let (reply, result) = mpsc::sync_channel(1);
        let worker = repaint.clone();
        std::thread::Builder::new().name("synthetic effect strip".into()).spawn(move || {
            let value = ACTIVE.try_lock().ok().and_then(|_guard| {
                if stop.load(Ordering::Acquire) || Instant::now() >= deadline { return None; }
                run(deadline, &stop)
            });
            if !stop.load(Ordering::Acquire) && Instant::now() < deadline { let _ = reply.send(value); }
            drop(reply);
            worker.request_repaint();
        }).ok()?;
        repaint.request_repaint_after(Duration::from_secs(3));
        Some(Self { deadline, cancelled, result })
    }

    pub fn poll(&self) -> Option<Option<Strip>> {
        if std::time::Instant::now() >= self.deadline { return Some(None); }
        match self.result.try_recv() {
            Ok(value) => Some(value),
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(None),
        }
    }
}

impl Drop for Job {
    fn drop(&mut self) { self.cancelled.store(true, std::sync::atomic::Ordering::Release); }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effect_preview_wire_reduced_motion_and_zero_fade_are_static_and_deadline_is_strict() {
        use std::time::{Duration, Instant};
        let now = Instant::now();
        let deadline = now + Duration::from_secs(4);
        assert!(before_deadline(now, deadline));
        assert!(!before_deadline(deadline, deadline));
        assert!(!before_deadline(deadline + Duration::from_millis(1), deadline));
        let frames = vec![vec![vec![8; WIDTH]; HEIGHT]; FRAMES];
        for (saved, reduced) in [(9000, true), (0, false)] {
            let report = Report { focus_epoch: 1, request: 3, strip: Strip::pack(&frames, effective_fade(saved, reduced)) };
            let mut output = Vec::new();
            report.write(&mut output, 7).unwrap();
            let decoded = Report::read(&mut &output[16..]).unwrap().strip.unwrap();
            assert_eq!(decoded.duration_ms, 0);
            assert_eq!(decoded.step(Duration::ZERO), (20, false));
        }
        assert_eq!(Strip::pack(&frames, effective_fade(9000, false)).unwrap().step(Duration::ZERO), (0, true));
    }

    #[test]
    fn effect_preview_existing_helper_contract_uses_only_offline_strip() {
        use std::{os::windows::process::ExitStatusExt, path::Path, process::{ExitStatus, Output}};
        let profile = crate::native::DEFAULT_PROFILE;
        let result = crate::native::preview_using(Path::new("inert-helper"), profile, |command| {
            let args: Vec<_> = command.get_args().collect();
            assert_eq!(args.len(), 2);
            assert_eq!(args[0].to_str(), Some("preview-strip"));
            assert_eq!(std::fs::read(args[1]).unwrap(), profile.as_bytes());
            let mut stdout = Vec::new();
            for n in 0..FRAMES {
                stdout.extend(format!("{n}\n").bytes());
                for _ in 0..HEIGHT { stdout.extend([b' '; WIDTH]); stdout.push(b'\n'); }
            }
            Ok(Output { status: ExitStatus::from_raw(0), stdout, stderr: Vec::new() })
        }).unwrap();
        assert_eq!(result.len(), 21);
        assert_eq!(Strip::pack(&result, 600).unwrap().frame(20).unwrap(), [[0; WIDTH]; HEIGHT]);
    }

    #[test]
    fn effect_preview_frame_is_bounded_and_exact() {
        let mut frames = vec![vec![vec![0; WIDTH]; HEIGHT]; FRAMES];
        frames[0][1][2] = 9;
        frames[20][8][31] = 4;
        let report = Report { focus_epoch: 2, request: 7, strip: Strip::pack(&frames, 600) };
        let mut wire = Vec::new();
        report.write(&mut wire, 19).unwrap();
        assert_eq!(wire.len(), 35 + PACKED);
        let report = Report::read(&mut wire[16..].as_ref()).unwrap();
        assert_eq!((report.focus_epoch, report.request), (2,7));
        let strip = report.strip.unwrap();
        assert_eq!(strip.duration_ms, 600);
        assert_eq!(strip.frame(0).unwrap()[1][2], 9);
        assert_eq!(strip.frame(20).unwrap()[8][31], 4);
        assert!(strip.frame(21).is_none());
        assert!(Report::read(&mut wire[16..wire.len()-1].as_ref()).is_err());
        *wire.last_mut().unwrap() = 0xfa;
        assert!(Report::read(&mut wire[16..].as_ref()).is_err());
        frames[0][1].pop();
        assert!(Strip::pack(&frames, 1000).is_none());
    }
}
