// SPDX-License-Identifier: GPL-3.0-only
//! The supervisor, our one helper thread: it writes the log, watches for a
//! sign of life from the starter, and at the end has everything given back.

use std::io::Write;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering::{AcqRel, Acquire, Release, SeqCst};
use std::thread::sleep;
use std::time::{Duration, Instant};

use windows_sys::Win32::System::SystemInformation::GetTickCount64;

use super::flyer::{ACTIVE, ALREADY_IDLE, ASKED, GIVE_BACK, GIVEN_BACK, NOT_ASKED, TOO_LATE};
use super::ring::RECORDS;
use super::{FAULTS, FINISHED, STOP, fail, hook, shared};
use crate::log::Log;
use crate::shared::fault;

/// Set by `end_zone` to flush pending records to disk before returning.
pub static FLUSH_NOW: AtomicBool = AtomicBool::new(false);

/// How long it waits for a script run that gives the camera back.
const RELEASE_WAIT: Duration = Duration::from_secs(12);
const LEAVE_WAIT: Duration = Duration::from_secs(5);
const FLUSH_EVERY: Duration = Duration::from_millis(500);

/// `W` is the log file. The tests put something in its place that they can
/// look into.
pub struct Supervisor<W> {
    pub file: W,
    pub base: usize,
    pub heartbeat_ms: u64,
    /// The return is logged for this long.
    pub watch: Duration,
    pub flushed: Instant,
}

impl<W: Write> Supervisor<W> {
    fn write_records(&mut self) {
        self.flushed = Instant::now();
        let mut text = String::new();
        while let Some(r) = RECORDS.pop() {
            text += &r.line();
            text.push('\n');
        }
        if self.file.write_all(text.as_bytes()).is_err() {
            fail(fault::LOG_WRITE);
        }
    }

    /// Sleeps a little, writes what is due.
    fn idle(&mut self) {
        sleep(Duration::from_millis(20));
        self.write_due();
    }

    fn write_due(&mut self) {
        // The request is read before the records are taken, and only a request
        // that was there by then is answered. One that came during a write of
        // the timer was answered with it, and `end_zone` returned before the
        // zone's last line was in the file.
        let asked = FLUSH_NOW.load(Acquire);
        if asked || self.flushed.elapsed() >= FLUSH_EVERY {
            self.write_records();
            let _ = self.file.flush();
            if asked {
                FLUSH_NOW.store(false, Release);
            }
        }
    }

    /// Until `stop` is called or the starter is gone.
    fn watch(&mut self) {
        while !STOP.load(Acquire) {
            self.idle();
            // SAFETY: no arguments.
            let tick = unsafe { GetTickCount64() };
            let beat = shared().map_or(0, |s| s.heartbeat.load(Acquire));
            if tick.saturating_sub(beat) > self.heartbeat_ms {
                fail(fault::STARTER_GONE);
                return;
            }
        }
    }

    /// Camera back, entries back, everybody out.
    fn leave(&mut self) {
        let _ = GIVE_BACK.compare_exchange(NOT_ASKED, ASKED, AcqRel, Acquire);
        let asked = Instant::now();
        while GIVE_BACK.load(Acquire) != GIVEN_BACK {
            // Not if the camera is given back in this very moment.
            let late = asked.elapsed() > RELEASE_WAIT
                && GIVE_BACK.compare_exchange(ASKED, TOO_LATE, AcqRel, Acquire).is_ok();
            if late {
                // No script ran, for example in a pause menu. The hook stays,
                // so that the next script run still gives the camera back. It
                // finds `TOO_LATE` and ends our work with that: nobody is
                // left to write its records.
                fail(fault::NOT_GIVEN_BACK | fault::NOT_RESTORED);
                return;
            }
            self.idle();
        }
        if !ALREADY_IDLE.load(Acquire) {
            let back = Instant::now();
            while back.elapsed() < self.watch {
                self.idle();
            }
        }
        ACTIVE.store(false, SeqCst);
        // SAFETY: the image checked in `start`.
        if !unsafe { hook::restore(self.base) } {
            fail(fault::NOT_RESTORED);
        }
        let since = Instant::now();
        while hook::inside() != 0 {
            if since.elapsed() > LEAVE_WAIT {
                fail(fault::THREADS_INSIDE);
                return;
            }
            self.idle();
        }
    }

    pub fn run(mut self) {
        for part in [Self::watch, Self::leave, Self::write_records] {
            if catch_unwind(AssertUnwindSafe(|| part(&mut self))).is_err() {
                fail(fault::PANIC);
            }
        }
        let last = Log::last_line(FAULTS.load(SeqCst)) + "\n";
        if self.file.write_all(last.as_bytes()).is_err() {
            fail(fault::LOG_WRITE);
        }
        FINISHED.store(true, SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dll::alone;
    use crate::log::Record;

    /// Stands in for the log file. During its first write it plays the other
    /// side: the title's thread ends a zone, and `end_zone` asks for a flush.
    struct Sink {
        text: Vec<u8>,
        zone_end: Option<Record>,
    }

    impl Write for Sink {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            if let Some(end) = self.zone_end.take() {
                RECORDS.push(end);
                FLUSH_NOW.store(true, SeqCst);
            }
            self.text.extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_flush_asked_for_during_a_write_is_not_answered_by_that_write() {
        let _alone = alone();
        let zone_end = Some(Record::ZoneEnd { index: 1, bits: 0 });
        let mut s = Supervisor {
            file: Sink { text: vec![], zone_end },
            base: 0,
            heartbeat_ms: 0,
            watch: Duration::ZERO,
            // The timer is due.
            flushed: Instant::now() - FLUSH_EVERY,
        };
        RECORDS.push(Record::Fov(50.0));
        s.write_due();
        assert_eq!(s.file.text, b"B 50\n");
        assert!(FLUSH_NOW.load(SeqCst), "the zone's last line is not in the file yet");
        // The next round answers it.
        s.write_due();
        assert_eq!(s.file.text, b"B 50\nV 1 0\n");
        assert!(!FLUSH_NOW.load(SeqCst));
    }
}
