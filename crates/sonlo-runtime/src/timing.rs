use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use serde_json::Value;
use sonlo_ai::client::NetworkTiming;

pub fn ptt_timing_enabled() -> bool {
    std::env::var("SONLO_PTT_TIMING").as_deref() == Ok("1")
}

pub(crate) fn host_press(raw: u64, host: Option<u64>, receipt: Instant) -> Option<Instant> {
    if raw == 0 {
        return None;
    }
    receipt.checked_sub(Duration::from_nanos(host?.checked_sub(raw)?))
}

pub(crate) struct TurnTiming {
    pub turn_gen: u64,
    pub press_id: u64,
    pub conn_gen: OnceLock<u64>,
    pub source: &'static str,
    pub input: &'static str,
    pub press: Option<Instant>,
    pub capture: OnceLock<Instant>,
    pub confirmed: OnceLock<Instant>,
    pub network: Arc<NetworkTiming>,
    pub written: OnceLock<Instant>,
}

impl TurnTiming {
    pub fn new(
        turn_gen: u64,
        press_id: u64,
        input: &crate::SessionInputSource,
        command: &crate::SessionCommand,
    ) -> Self {
        use crate::{SessionCommand, SessionInputSource};
        let (source, press) = match command {
            SessionCommand::MacDown(at) => ("mac", *at),
            SessionCommand::SignalDown(at) => ("signal", Some(*at)),
            SessionCommand::SpaceAt(at) => ("terminal", Some(*at)),
            SessionCommand::SpaceKeyEvent => ("terminal", None),
            _ => ("legacy", None),
        };
        Self {
            turn_gen,
            press_id,
            conn_gen: OnceLock::new(),
            source,
            input: match input {
                SessionInputSource::SyntheticMockVoice => "synthetic",
                SessionInputSource::WavPlaylist(_) => "wav",
                SessionInputSource::PhysicalMic { .. } => "mic",
            },
            press,
            capture: OnceLock::new(),
            confirmed: OnceLock::new(),
            network: Arc::default(),
            written: OnceLock::new(),
        }
    }

    pub fn report(&self, window: Duration) -> Value {
        let capture = self.capture.get().copied();
        let sent = self.network.sent.get().copied();
        let received = self.network.received.get().copied();
        let mut stages = [
            self.press,
            capture,
            self.confirmed.get().copied(),
            sent,
            received,
            self.written.get().copied(),
            None,
        ];
        let origin = stages.iter().flatten().copied().min();
        if self.press != origin {
            stages[0] = None;
        }
        let offsets = stages.map(|time| Some(time?.checked_duration_since(origin?)?.as_micros()));
        let delay = capture
            .zip(stages[0])
            .and_then(|(t, p)| t.checked_duration_since(p));
        let network = received
            .zip(sent)
            .and_then(|(r, s)| r.checked_duration_since(s));
        let warning = delay
            .filter(|d| *d > window)
            .map(|_| "首次采集较慢，开头语音可能缺失（预录窗口参考值未经校准）");
        serde_json::json!({
            "turn_gen": self.turn_gen,
            "press_id": self.press_id,
            "conn_gen": self.conn_gen.get(),
            "source": self.source,
            "input": self.input,
            "offsets_us": offsets,
            "t0_t1_us": delay.map(|d| d.as_micros()),
            "t3_t4_us": network.map(|d| d.as_micros()),
            "preroll_us": window.as_micros(),
            "diagnostic": warning,
        })
    }
}

#[derive(Default)]
pub(crate) struct TurnTimingTracker(pub std::collections::BTreeMap<u64, Arc<TurnTiming>>);

impl TurnTimingTracker {
    pub fn resolve(
        &mut self,
        head: Option<u64>,
        cancelled: Option<u64>,
        window: Duration,
        emit: &mut impl FnMut(crate::SessionEvent),
    ) {
        // Completed empty turns leave no chunk batch. FIFO generations still advance.
        self.0.retain(|&tg, timing| {
            if head.is_none_or(|first| tg < first) || cancelled == Some(tg) {
                emit(crate::SessionEvent::PttTiming(timing.report(window)));
                false
            } else {
                true
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SessionEvent;
    use sonlo_audio::cutoff::OrderedTurnAudioQueue;

    const WINDOW: Duration = Duration::from_millis(300);

    fn turn(tg: u64, press: Option<Instant>) -> TurnTiming {
        TurnTiming {
            turn_gen: tg,
            press_id: tg + 10,
            conn_gen: (tg + 20).into(),
            input: "mic",
            source: "mac",
            press,
            capture: OnceLock::new(),
            confirmed: OnceLock::new(),
            network: Arc::default(),
            written: OnceLock::new(),
        }
    }

    /// [TC-RT-010]
    #[test]
    fn ptt_timing_raw_pair_preserves_delay_and_rejects_invalid_stamps() {
        let now = Instant::now();
        assert_eq!(
            host_press(1_000, Some(9_000), now),
            now.checked_sub(Duration::from_micros(8))
        );
        assert_eq!(host_press(1, Some(1), now), Some(now));
        assert_eq!(host_press(0, Some(2), now), None);
        assert_eq!(host_press(2, Some(1), now), None);
        assert_eq!(host_press(1, None, now), None);
    }

    /// [TC-RT-011]
    #[test]
    fn ptt_timing_first_stages_report_checked_microseconds() {
        let now = Instant::now();
        let at = |us| now + Duration::from_micros(us);
        let t = turn(7, Some(now));
        t.capture.set(at(8000)).expect("first mark");
        t.confirmed.set(at(38000)).expect("first mark");
        t.network.sent.set(at(48000)).expect("first mark");
        t.network.received.set(at(92000)).expect("first mark");
        let _ = t.network.received.set(at(142_000));
        t.written.set(at(128_000)).expect("first mark");
        let row = t.report(WINDOW);
        assert_eq!(
            row["offsets_us"],
            serde_json::json!([0, 8000, 38000, 48000, 92000, 128_000, null])
        );
        assert_eq!(row["t3_t4_us"], 44000);
        let legacy = turn(8, None);
        legacy.network.sent.set(at(9)).expect("first mark");
        legacy.network.received.set(at(8)).expect("first mark");
        let row = legacy.report(WINDOW);
        assert_eq!(
            row["offsets_us"],
            serde_json::json!([null, null, null, 1, 0, null, null])
        );
        assert!(row["t3_t4_us"].is_null());
    }

    /// [TC-RT-012]
    #[test]
    fn ptt_timing_capture_threshold_warns_only_above_window_and_recovers() {
        let now = Instant::now();
        for us in [299_999, 300_000, 300_001, 0] {
            let t = turn(1, Some(now));
            t.capture
                .set(now + Duration::from_micros(us))
                .expect("first mark");
            t.network
                .sent
                .set(now + Duration::from_secs(2))
                .expect("first mark");
            let row = t.report(WINDOW);
            assert_eq!(row["t0_t1_us"], us);
            assert_eq!(row["preroll_us"], 300_000);
            if us > 300_000 {
                let warning = row["diagnostic"].as_str().expect("warning");
                assert!(warning.contains("首次采集较慢，开头语音可能缺失"));
                assert!(warning.contains("未经校准"));
            } else {
                assert!(row["diagnostic"].is_null());
            }
        }
        let missing = turn(2, None);
        missing.capture.set(now).expect("first mark");
        assert!(missing.report(WINDOW)["diagnostic"].is_null());
    }

    /// [TC-RT-013]
    #[test]
    fn ptt_timing_reverse_completion_keeps_follower_until_playback_resolves() {
        for cancel in [false, true] {
            let now = Instant::now();
            let mut tracker = TurnTimingTracker::default();
            let mut queue = OrderedTurnAudioQueue::new();
            for tg in [1, 2] {
                queue.enqueue_turn(tg);
                tracker.0.insert(tg, Arc::new(turn(tg, Some(now))));
            }
            assert!(queue.push_audio(2, vec![5]).is_empty());
            assert!(queue.mark_turn_complete(2).is_empty());
            let mut rows = Vec::new();
            let mut emit = |event| {
                if let SessionEvent::PttTiming(row) = event {
                    rows.push(row);
                }
            };
            tracker.resolve(queue.head_turn_gen(), None, WINDOW, &mut emit);
            let released = if cancel {
                queue.cancel_turn(1)
            } else {
                queue.mark_turn_complete(1)
            };
            for (tg, _) in released {
                tracker.0[&tg]
                    .written
                    .set(now + Duration::from_micros(77))
                    .expect("first mark");
            }
            tracker.resolve(
                queue.head_turn_gen(),
                cancel.then_some(1),
                WINDOW,
                &mut emit,
            );
            assert_eq!(rows.len(), 2);
            assert_eq!(rows[0]["turn_gen"], 1);
            assert!(rows[0]["offsets_us"][5].is_null());
            assert_eq!(rows[1]["press_id"], 12);
            assert_eq!(rows[1]["conn_gen"], 22);
            assert_eq!(rows[1]["offsets_us"][5], 77);
        }
    }
}
