//! Single standby candidate prewarm & `goAway` swap policy (TR6 / TR22 / P0-2).

use std::time::Duration;

pub const GO_AWAY_IMMEDIATE_THRESHOLD: Duration = Duration::from_secs(10);
pub const STANDBY_TTL: Duration = Duration::from_secs(240);
pub const MAX_PREWARM_RETRIES: u32 = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CandidateAction {
    StartPrewarm {
        conn_gen: u64,
        lang_ver: u64,
    },
    SchedulePrewarmAt {
        deadline: Duration,
    },
    PromoteStandby {
        new_conn_gen: u64,
        old_conn_gen: u64,
    },
    CloseExpiredStandby {
        conn_gen: u64,
    },
    PrewarmRetriesExhaustedKeepPrimary,
}

#[derive(Debug, Clone)]
struct StandbySlot {
    conn_gen: u64,
    lang_ver: u64,
    ready: bool,
    expires_at: Option<Duration>,
}

/// Manages at most ONE standby connection alongside an active primary connection.
#[derive(Debug, Clone)]
pub struct CandidateManager {
    primary_conn_gen: u64,
    primary_lang_ver: u64,
    next_conn_gen: u64,
    standby: Option<StandbySlot>,
    retries: u32,
    latest_swap_deadline: Option<Duration>,
}

impl CandidateManager {
    pub fn new(primary_conn_gen: u64, primary_lang_ver: u64) -> Self {
        Self {
            primary_conn_gen,
            primary_lang_ver,
            next_conn_gen: primary_conn_gen,
            standby: None,
            retries: 0,
            latest_swap_deadline: None,
        }
    }

    pub fn primary_conn_gen(&self) -> u64 {
        self.primary_conn_gen
    }

    /// Handles server `goAway(timeLeft)`:
    /// - If `timeLeft <= 10s`: immediately launches single standby prewarm.
    /// - Else: records `latest_swap_deadline = now + timeLeft - 10s`.
    pub fn on_go_away(&mut self, time_left: Duration, now: Duration) -> Option<CandidateAction> {
        self.retries = 0;
        if time_left <= GO_AWAY_IMMEDIATE_THRESHOLD {
            self.latest_swap_deadline = Some(now);
            Some(self.spawn_standby(self.primary_lang_ver))
        } else {
            let deadline = now
                .saturating_add(time_left)
                .saturating_sub(GO_AWAY_IMMEDIATE_THRESHOLD);
            self.latest_swap_deadline = Some(deadline);
            Some(CandidateAction::SchedulePrewarmAt { deadline })
        }
    }

    pub fn on_standby_ready(&mut self, conn_gen: u64, now: Duration) -> bool {
        if let Some(slot) = &mut self.standby {
            if slot.conn_gen == conn_gen {
                slot.ready = true;
                slot.expires_at = Some(now + STANDBY_TTL);
                self.retries = 0;
                return true;
            }
        }
        false
    }

    /// Handles standby prewarm failure while primary is still healthy: retries up to `2` times
    /// before returning `PrewarmRetriesExhaustedKeepPrimary` (never degrades healthy primary!).
    pub fn on_standby_failed(&mut self, _now: Duration) -> Option<CandidateAction> {
        self.standby = None;
        if self.retries < MAX_PREWARM_RETRIES {
            self.retries += 1;
            Some(self.spawn_standby(self.primary_lang_ver))
        } else {
            self.latest_swap_deadline = None;
            self.retries = MAX_PREWARM_RETRIES + 1;
            Some(CandidateAction::PrewarmRetriesExhaustedKeepPrimary)
        }
    }

    /// Promotes ready, non-expired, language-matching standby ONLY when idle (`Ready`).
    pub fn try_promote_in_idle(
        &mut self,
        requested_lang_ver: u64,
        now: Duration,
    ) -> Option<CandidateAction> {
        let promoted = self.standby.take_if(|s| {
            s.ready && s.lang_ver == requested_lang_ver && s.expires_at.is_none_or(|exp| now < exp)
        })?;
        let old = self.primary_conn_gen;
        self.primary_conn_gen = promoted.conn_gen;
        self.primary_lang_ver = promoted.lang_ver;
        self.latest_swap_deadline = None;
        Some(CandidateAction::PromoteStandby {
            new_conn_gen: promoted.conn_gen,
            old_conn_gen: old,
        })
    }

    /// Periodic tick checking scheduled `goAway` prewarm deadline and standby TTL expiration.
    pub fn on_tick(&mut self, now: Duration) -> Option<CandidateAction> {
        if let Some(expired) = self
            .standby
            .take_if(|slot| slot.expires_at.is_some_and(|exp| now >= exp))
        {
            return Some(CandidateAction::CloseExpiredStandby {
                conn_gen: expired.conn_gen,
            });
        }
        if let Some(deadline) = self.latest_swap_deadline {
            if now >= deadline && self.standby.is_none() && self.retries <= MAX_PREWARM_RETRIES {
                return Some(self.spawn_standby(self.primary_lang_ver));
            }
        }
        None
    }

    fn spawn_standby(&mut self, lang_ver: u64) -> CandidateAction {
        self.next_conn_gen += 1;
        let conn_gen = self.next_conn_gen;
        self.standby = Some(StandbySlot {
            conn_gen,
            lang_ver,
            ready: false,
            expires_at: None,
        });
        CandidateAction::StartPrewarm { conn_gen, lang_ver }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// [TC-AI-006] [TR6] [TR22]
    #[test]
    fn candidate_manager_handles_delayed_go_away_ttl_expiry_and_lang_mismatch() {
        let mut mgr = CandidateManager::new(1, 1);

        // 1. goAway > 10s schedules delayed prewarm at now + timeLeft - 10s
        let act = mgr.on_go_away(Duration::from_secs(30), Duration::from_secs(100));
        assert_eq!(
            act,
            Some(CandidateAction::SchedulePrewarmAt {
                deadline: Duration::from_secs(120)
            })
        );
        assert_eq!(mgr.on_tick(Duration::from_secs(119)), None);
        let prewarm = mgr.on_tick(Duration::from_secs(120));
        let standby_cg = match prewarm {
            Some(CandidateAction::StartPrewarm {
                conn_gen,
                lang_ver: 1,
            }) => conn_gen,
            other => panic!("expected StartPrewarm at deadline, got {other:?}"),
        };

        assert!(mgr.on_standby_ready(standby_cg, Duration::from_secs(121)));

        // 2. Language version mismatch blocks idle promotion
        assert_eq!(mgr.try_promote_in_idle(2, Duration::from_secs(122)), None);

        // 3. Expired standby (> STANDBY_TTL) cannot promote and is closed by on_tick
        assert_eq!(
            mgr.try_promote_in_idle(1, Duration::from_secs(121) + STANDBY_TTL),
            None
        );
        assert_eq!(
            mgr.on_tick(Duration::from_secs(121) + STANDBY_TTL),
            Some(CandidateAction::CloseExpiredStandby {
                conn_gen: standby_cg
            })
        );

        // 4. Fresh standby promotes cleanly in idle
        let prewarm2 = mgr.on_tick(Duration::from_secs(400));
        let cg2 = match prewarm2 {
            Some(CandidateAction::StartPrewarm { conn_gen, .. }) => conn_gen,
            other => panic!("expected respawn prewarm, got {other:?}"),
        };
        assert!(mgr.on_standby_ready(cg2, Duration::from_secs(401)));
        assert_eq!(
            mgr.try_promote_in_idle(1, Duration::from_secs(402)),
            Some(CandidateAction::PromoteStandby {
                new_conn_gen: cg2,
                old_conn_gen: 1,
            })
        );
        assert_eq!(mgr.primary_conn_gen(), cg2);
    }

    /// [TC-AI-013] [TR6] [TR22]
    #[test]
    fn candidate_manager_stops_prewarm_ticks_after_retries_exhausted() {
        let mut mgr = CandidateManager::new(1, 1);

        // Immediate goAway launches initial standby prewarm.
        assert!(matches!(
            mgr.on_go_away(Duration::from_secs(8), Duration::from_secs(100)),
            Some(CandidateAction::StartPrewarm { lang_ver: 1, .. })
        ));

        // Exhaust all retries (MAX_PREWARM_RETRIES == 2 -> 2 retries, 3rd failure exhausts).
        for i in 1..=MAX_PREWARM_RETRIES {
            assert!(matches!(
                mgr.on_standby_failed(Duration::from_secs(100 + u64::from(i))),
                Some(CandidateAction::StartPrewarm { .. })
            ));
        }
        assert_eq!(
            mgr.on_standby_failed(Duration::from_secs(110)),
            Some(CandidateAction::PrewarmRetriesExhaustedKeepPrimary)
        );

        // Subsequent periodic ticks MUST NOT trigger an infinite prewarm storm.
        for t in [111, 120, 300, 1000] {
            assert_eq!(
                mgr.on_tick(Duration::from_secs(t)),
                None,
                "on_tick at {t}s must return None after prewarm retries are exhausted"
            );
        }
        assert_eq!(mgr.primary_conn_gen(), 1);
    }
}
