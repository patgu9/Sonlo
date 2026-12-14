//! Single-actor domain state machine for `sonlo-core`.
//!
//! The actor checks readiness before capture and binds each press to one language.
//! Generation checks prevent stale opens after release. A standby can replace an idle
//! connection, but an active turn is cancelled on disconnect.
//! Transcript watermarks keep late fragments from restoring cleared text.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use crate::languages::{is_supported_language, normalize_language_code};
use crate::safety::SafetyGate;
use crate::transcript::{TranscriptDelta, TranscriptSnapshot, TranscriptStore};
use crate::types::{
    AlertEvent, AlertSeverity, CommandAck, ForceReleaseReason, ModelConfigIssue, OutputGateMode,
    PendingTurn, ReadinessReport, SonloError, StateSnapshot, SystemPreflightIssue, TransportState,
    WaitReason,
};

pub const PENDING_TURN_TIMEOUT: Duration = Duration::from_secs(2);
pub const GO_AWAY_IMMEDIATE_PREWARM_THRESHOLD: Duration = Duration::from_secs(10);
pub const STANDBY_TTL: Duration = Duration::from_secs(240);
pub const MAX_STANDBY_RETRIES: u32 = 2;

/// Inputs for the five system and device readiness checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreflightInput {
    pub mic_permission_granted: bool,
    pub input_monitoring_ready: bool,
    pub virtual_mic_ready: bool,
    pub physical_mic_valid: bool,
    pub physical_mic_count: usize,
    pub default_mic_loopback: bool,
    pub hotkey_bound: bool,
}

impl PreflightInput {
    pub fn is_valid_for_capture(&self) -> bool {
        self.mic_permission_granted
            && self.input_monitoring_ready
            && self.virtual_mic_ready
            && self.physical_mic_valid
            && self.physical_mic_count > 0
            && !self.default_mic_loopback
            && self.hotkey_bound
    }
}

/// API key availability and target language for the two model readiness checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelConfigInput {
    pub has_api_key: bool,
    pub target_language: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct StandbyCandidate {
    conn_gen: u64,
    lang_ver: u64,
    target_language: String,
    ready: bool,
    expires_at: Option<Duration>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ReadyDeferred {
    conn_gen: u64,
    lang_ver: u64,
    target_language: String,
    expires_at: Option<Duration>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DrainingTail {
    conn_gen: u64,
    turn_gen: u64,
}

/// Events fed into the single core actor loop.
#[derive(Clone, PartialEq, Eq)]
pub enum CoreEvent {
    SetupComplete {
        conn_gen: u64,
        lang_ver: u64,
        preflight_recheck: PreflightInput,
    },
    StandbySetupComplete {
        conn_gen: u64,
        lang_ver: u64,
    },
    SpeechConfirmed {
        press_id: u64,
    },
    TailRenderConfirmed {
        turn_gen: u64,
    },
    TailIdleTimeout {
        turn_gen: u64,
    },
    TailAbsoluteTimeout {
        conn_gen: u64,
        turn_gen: u64,
    },
    GoAway {
        conn_gen: u64,
        time_left: Duration,
    },
    ConnectionLost {
        conn_gen: u64,
        reason: String,
    },
    TranscriptionFragment {
        conn_gen: u64,
        turn_gen: u64,
        audio_offset_ms: Option<u64>,
        is_input: bool,
        text: String,
        language_code: Option<String>,
        finished: bool,
    },
    PassthroughFirstNonZeroSample {
        turn_gen: u64,
    },
    DeviceStatusUpdated(PreflightInput),
    Tick,
}

impl std::fmt::Debug for CoreEvent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SetupComplete {
                conn_gen,
                lang_ver,
                preflight_recheck,
            } => f
                .debug_struct("SetupComplete")
                .field("conn_gen", conn_gen)
                .field("lang_ver", lang_ver)
                .field("preflight_recheck", preflight_recheck)
                .finish(),
            Self::StandbySetupComplete { conn_gen, lang_ver } => f
                .debug_struct("StandbySetupComplete")
                .field("conn_gen", conn_gen)
                .field("lang_ver", lang_ver)
                .finish(),
            Self::SpeechConfirmed { press_id } => f
                .debug_struct("SpeechConfirmed")
                .field("press_id", press_id)
                .finish(),
            Self::TailRenderConfirmed { turn_gen } => f
                .debug_struct("TailRenderConfirmed")
                .field("turn_gen", turn_gen)
                .finish(),
            Self::TailIdleTimeout { turn_gen } => f
                .debug_struct("TailIdleTimeout")
                .field("turn_gen", turn_gen)
                .finish(),
            Self::TailAbsoluteTimeout { conn_gen, turn_gen } => f
                .debug_struct("TailAbsoluteTimeout")
                .field("conn_gen", conn_gen)
                .field("turn_gen", turn_gen)
                .finish(),
            Self::GoAway {
                conn_gen,
                time_left,
            } => f
                .debug_struct("GoAway")
                .field("conn_gen", conn_gen)
                .field("time_left", time_left)
                .finish(),
            Self::ConnectionLost { conn_gen, reason } => f
                .debug_struct("ConnectionLost")
                .field("conn_gen", conn_gen)
                .field("reason", reason)
                .finish(),
            Self::TranscriptionFragment {
                conn_gen,
                turn_gen,
                audio_offset_ms,
                is_input,
                text,
                language_code,
                finished,
            } => f
                .debug_struct("TranscriptionFragment")
                .field("conn_gen", conn_gen)
                .field("turn_gen", turn_gen)
                .field("audio_offset_ms", audio_offset_ms)
                .field("is_input", is_input)
                .field("text", &format_args!("<redacted len={}>", text.len()))
                .field("language_code", language_code)
                .field("finished", finished)
                .finish(),
            Self::PassthroughFirstNonZeroSample { turn_gen } => f
                .debug_struct("PassthroughFirstNonZeroSample")
                .field("turn_gen", turn_gen)
                .finish(),
            Self::DeviceStatusUpdated(pf) => {
                f.debug_tuple("DeviceStatusUpdated").field(pf).finish()
            }
            Self::Tick => f.write_str("Tick"),
        }
    }
}

/// Side-effect directives emitted by the core actor for audio / translator / UI layers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoreAction {
    StateChanged(StateSnapshot),
    ConnectPrimary {
        conn_gen: u64,
        target_language: String,
        lang_ver: u64,
    },
    PrewarmStandby {
        conn_gen: u64,
        target_language: String,
        lang_ver: u64,
    },
    CloseConnection {
        conn_gen: u64,
    },
    StartCaptureTurn {
        press_id: u64,
        turn_gen: u64,
        safety_gen: u64,
        capture_gen: u64,
    },
    SendAudioToPrimary,
    SendTurnEnd {
        conn_gen: u64,
        turn_gen: u64,
    },
    FlushPendingTurnAndContinue {
        conn_gen: u64,
        turn_gen: u64,
    },
    FlushPendingTurnAndEnd {
        conn_gen: u64,
        turn_gen: u64,
    },
    DiscardPendingAudio,
    /// Keeps the previous connection open for playback while the next turn uses
    /// a separate connection.
    DetachTailForDrain {
        conn_gen: u64,
        turn_gen: u64,
    },
    AbortDownlinkTurn {
        old_turn_gen: u64,
        new_turn_gen: u64,
    },
    InvalidateTranslatorTurn {
        conn_gen: u64,
        old_turn_gen: u64,
    },
    SwitchToPassthrough {
        safety_gen: u64,
        capture_gen: u64,
    },
    StopAllAudio,
    TranscriptDelta(TranscriptDelta),
    EmitAlert(AlertEvent),
    ClearAlerts,
}

pub struct CoreStateMachine {
    offline_voice_policy: crate::OfflineVoicePolicy,
    state: TransportState,
    state_seq: u64,
    safety_gate: Arc<SafetyGate>,
    transcript: TranscriptStore,

    last_preflight: Option<PreflightInput>,
    active_target_language: Option<String>,
    pending_target_language: Option<String>,
    active_lang_ver: u64,
    requested_lang_ver: u64,

    next_conn_gen: u64,
    active_conn_gen: Option<u64>,
    pending_primary_setup_conn_gen: Option<u64>,
    standby: Option<StandbyCandidate>,
    standby_retries: u32,
    ready_deferred: Option<ReadyDeferred>,
    go_away_pending: bool,
    latest_swap_deadline: Option<Duration>,

    next_press_id: u64,
    active_press_id: Option<u64>,
    active_press_gens: Option<(u64, u64)>, // (safety_gen, capture_gen) captured when press opened
    pending_turn_safety_gen: Option<u64>,
    active_turn_gen: u64,
    active_tail_draining: bool,
    draining_tails: VecDeque<DrainingTail>,
    current_press_speech_confirmed: bool,
    pending_turn: Option<PendingTurn>,

    require_key_zero_before_rearm: bool,
    physical_hotkey_pressed: bool,
    api_key_edit_active: bool,
}

impl Default for CoreStateMachine {
    fn default() -> Self {
        Self::new()
    }
}

impl CoreStateMachine {
    pub fn new() -> Self {
        Self::with_safety_gate(Arc::new(SafetyGate::new()))
    }

    pub fn with_offline_voice_policy(policy: crate::OfflineVoicePolicy) -> Self {
        Self {
            offline_voice_policy: policy,
            ..Self::new()
        }
    }

    pub fn with_safety_gate(safety_gate: Arc<SafetyGate>) -> Self {
        Self {
            offline_voice_policy: crate::OfflineVoicePolicy::Mute,
            state: TransportState::Disconnected,
            state_seq: 0,
            safety_gate,
            transcript: TranscriptStore::new(),
            last_preflight: None,
            active_target_language: None,
            pending_target_language: None,
            active_lang_ver: 0,
            requested_lang_ver: 0,
            next_conn_gen: 0,
            active_conn_gen: None,
            pending_primary_setup_conn_gen: None,
            standby: None,
            standby_retries: 0,
            ready_deferred: None,
            go_away_pending: false,
            latest_swap_deadline: None,
            next_press_id: 0,
            active_press_id: None,
            active_press_gens: None,
            pending_turn_safety_gen: None,
            active_turn_gen: 0,
            active_tail_draining: false,
            draining_tails: VecDeque::new(),
            current_press_speech_confirmed: false,
            pending_turn: None,
            require_key_zero_before_rearm: false,
            physical_hotkey_pressed: false,
            api_key_edit_active: false,
        }
    }

    fn offline_idle(&self) -> TransportState {
        match self.offline_voice_policy {
            crate::OfflineVoicePolicy::Mute => TransportState::OfflineMuted,
            crate::OfflineVoicePolicy::AllowOnFreshPress => TransportState::PassthroughIdle,
        }
    }

    pub fn state(&self) -> TransportState {
        self.state
    }

    pub fn is_billing_notice_active(&self) -> bool {
        self.state.is_billing_notice_active()
    }

    pub fn safety_gate(&self) -> &Arc<SafetyGate> {
        &self.safety_gate
    }

    pub fn active_conn_gen(&self) -> Option<u64> {
        self.active_conn_gen
    }

    pub fn standby_conn_gen(&self) -> Option<u64> {
        self.standby.as_ref().map(|s| s.conn_gen)
    }

    pub fn active_press_id(&self) -> Option<u64> {
        self.active_press_id
    }

    pub fn active_turn_gen(&self) -> u64 {
        self.active_turn_gen
    }

    pub fn draining_tail_count(&self) -> usize {
        self.draining_tails.len()
    }

    pub fn active_lang_ver(&self) -> u64 {
        self.active_lang_ver
    }

    pub fn requested_lang_ver(&self) -> u64 {
        self.requested_lang_ver
    }

    pub fn pending_turn(&self) -> Option<&PendingTurn> {
        self.pending_turn.as_ref()
    }

    pub fn requires_key_zero_before_rearm(&self) -> bool {
        self.require_key_zero_before_rearm
    }

    pub fn transcript_snapshot(&self) -> TranscriptSnapshot {
        self.transcript.snapshot()
    }

    pub fn state_snapshot(&self) -> StateSnapshot {
        StateSnapshot {
            state_seq: self.state_seq,
            state: self.state,
            is_billing_notice_active: self.state.is_billing_notice_active(),
            active_target_language: self.active_target_language.clone(),
            pending_target_language: self.pending_target_language.clone(),
            can_edit_api_key: self.state == TransportState::Disconnected,
            can_rebind_hotkey: !self.physical_hotkey_pressed
                && !matches!(
                    self.state,
                    TransportState::Translating | TransportState::PassthroughLive
                ),
        }
    }

    /// Reports the five system and device checks separately from the two model checks.
    pub fn evaluate_readiness(
        &self,
        preflight: &PreflightInput,
        model_config: &ModelConfigInput,
    ) -> ReadinessReport {
        let mut system_missing = Vec::new();
        if !preflight.mic_permission_granted {
            system_missing.push(SystemPreflightIssue::MicPermissionMissing);
        }
        if !preflight.input_monitoring_ready {
            system_missing.push(SystemPreflightIssue::InputMonitoringNotReady);
        }
        if !preflight.virtual_mic_ready {
            system_missing.push(SystemPreflightIssue::VirtualMicNotReady);
        }
        if preflight.default_mic_loopback {
            system_missing.push(SystemPreflightIssue::DefaultMicLoopback);
        } else if !preflight.physical_mic_valid || preflight.physical_mic_count == 0 {
            system_missing.push(SystemPreflightIssue::NoValidPhysicalMic);
        }
        if !preflight.hotkey_bound {
            system_missing.push(SystemPreflightIssue::HotkeyUnbound);
        }

        let mut model_missing = Vec::new();
        if !model_config.has_api_key {
            model_missing.push(ModelConfigIssue::ApiKeyMissing);
        }
        match model_config.target_language.as_deref() {
            Some(lang) if is_supported_language(lang) => {}
            other => model_missing.push(ModelConfigIssue::TargetLanguageMissingOrUnsupported(
                other.map(str::to_string),
            )),
        }

        ReadinessReport {
            system_missing,
            model_missing,
        }
    }

    pub fn begin_api_key_edit(&mut self) -> Result<CommandAck, SonloError> {
        if self.state != TransportState::Disconnected {
            return Err(SonloError::ApiKeyEditBlockedWhileActive);
        }
        self.api_key_edit_active = true;
        Ok(CommandAck::Applied)
    }

    pub fn end_api_key_edit(&mut self) -> Result<CommandAck, SonloError> {
        self.api_key_edit_active = false;
        Ok(CommandAck::Applied)
    }

    pub fn set_physical_hotkey_pressed(&mut self, pressed: bool) -> CommandAck {
        self.physical_hotkey_pressed = pressed;
        if !pressed {
            self.require_key_zero_before_rearm = false;
        }
        CommandAck::Applied
    }

    #[allow(clippy::needless_pass_by_value)] // Keeps owned-input symmetry with `preflight: PreflightInput`.
    pub fn start_session(
        &mut self,
        preflight: PreflightInput,
        model_config: ModelConfigInput,
        _now: Duration,
    ) -> Result<CommandAck, SonloError> {
        if self.api_key_edit_active {
            return Err(SonloError::ApiKeyEditInProgress);
        }
        if self.state != TransportState::Disconnected {
            return Err(SonloError::SessionAlreadyActive);
        }
        let report = self.evaluate_readiness(&preflight, &model_config);
        if !report.is_ready() {
            return Err(SonloError::PreflightFailed(report));
        }

        let Some(lang) = model_config
            .target_language
            .as_deref()
            .and_then(normalize_language_code)
            .map(str::to_string)
        else {
            return Err(SonloError::PreflightFailed(report));
        };

        self.transcript.clear(None, None);
        self.last_preflight = Some(preflight);
        self.active_target_language = Some(lang);
        self.pending_target_language = None;
        self.active_lang_ver = 1;
        self.requested_lang_ver = 1;
        self.standby = None;
        self.standby_retries = 0;
        self.ready_deferred = None;
        self.go_away_pending = false;
        self.latest_swap_deadline = None;
        self.pending_turn = None;
        self.pending_turn_safety_gen = None;
        self.active_tail_draining = false;
        self.draining_tails.clear();
        self.physical_hotkey_pressed = false;
        self.require_key_zero_before_rearm = false;

        self.next_conn_gen += 1;
        let conn_gen = self.next_conn_gen;
        self.active_conn_gen = Some(conn_gen);
        self.pending_primary_setup_conn_gen = Some(conn_gen);
        self.transition_to(TransportState::Connecting);

        Ok(CommandAck::Enqueued { cmd_id: conn_gen })
    }

    pub fn stop_session(&mut self, _now: Duration) -> Vec<CoreAction> {
        let mut actions = Vec::new();
        self.safety_gate.sync_force_close_all();

        if let Some(turn_gen) = self.active_turn_gen.checked_sub(0) {
            if let Some(delta) = self.transcript.finalize_turn(turn_gen) {
                actions.push(CoreAction::TranscriptDelta(delta));
            }
        }
        if let Some(c) = self.active_conn_gen.take() {
            actions.push(CoreAction::CloseConnection { conn_gen: c });
        }
        if let Some(s) = self.standby.take() {
            actions.push(CoreAction::CloseConnection {
                conn_gen: s.conn_gen,
            });
        }
        if let Some(rd) = self.ready_deferred.take() {
            actions.push(CoreAction::CloseConnection {
                conn_gen: rd.conn_gen,
            });
        }
        while let Some(dt) = self.draining_tails.pop_front() {
            if let Some(delta) = self.transcript.finalize_turn(dt.turn_gen) {
                actions.push(CoreAction::TranscriptDelta(delta));
            }
            actions.push(CoreAction::CloseConnection {
                conn_gen: dt.conn_gen,
            });
        }

        self.active_press_id = None;
        self.active_press_gens = None;
        self.pending_turn_safety_gen = None;
        self.pending_primary_setup_conn_gen = None;
        self.active_tail_draining = false;
        self.current_press_speech_confirmed = false;
        self.pending_turn = None;
        self.go_away_pending = false;
        self.latest_swap_deadline = None;
        self.pending_target_language = None;
        self.physical_hotkey_pressed = false;
        self.require_key_zero_before_rearm = false;

        actions.push(CoreAction::StopAllAudio);
        actions.push(CoreAction::ClearAlerts);

        if self.state != TransportState::Disconnected {
            self.transition_to(TransportState::Disconnected);
            actions.push(CoreAction::StateChanged(self.state_snapshot()));
        }
        actions
    }

    pub fn reconnect(&mut self, _now: Duration) -> Result<Vec<CoreAction>, SonloError> {
        if !matches!(
            self.state,
            TransportState::OfflineMuted
                | TransportState::PassthroughIdle
                | TransportState::PassthroughLive
        ) {
            return Err(SonloError::SessionNotReady);
        }
        let target_language = self
            .pending_target_language
            .clone()
            .or_else(|| self.active_target_language.clone())
            .ok_or_else(|| SonloError::UnsupportedTargetLanguage(String::new()))?;

        let mut actions = Vec::new();
        if let Some(old) = self.standby.take() {
            actions.push(CoreAction::CloseConnection {
                conn_gen: old.conn_gen,
            });
        }
        if let Some(old_rd) = self.ready_deferred.take() {
            actions.push(CoreAction::CloseConnection {
                conn_gen: old_rd.conn_gen,
            });
        }

        self.next_conn_gen += 1;
        let conn_gen = self.next_conn_gen;
        let lang_ver = self.requested_lang_ver;
        self.standby = Some(StandbyCandidate {
            conn_gen,
            lang_ver,
            target_language: target_language.clone(),
            ready: false,
            expires_at: None,
        });
        actions.push(CoreAction::PrewarmStandby {
            conn_gen,
            target_language,
            lang_ver,
        });
        Ok(actions)
    }

    pub fn set_target_language(
        &mut self,
        code: &str,
        _now: Duration,
    ) -> Result<(u64, Vec<CoreAction>), SonloError> {
        let normalized = normalize_language_code(code)
            .ok_or_else(|| SonloError::UnsupportedTargetLanguage(code.to_string()))?
            .to_string();

        let effective_target = self
            .pending_target_language
            .as_deref()
            .or(self.active_target_language.as_deref());
        if effective_target == Some(normalized.as_str()) {
            return Ok((self.requested_lang_ver, Vec::new()));
        }

        let mut actions = Vec::new();
        self.requested_lang_ver += 1;
        self.pending_target_language = Some(normalized.clone());

        // A pending turn reserves the only standby for the language selected at key-down.
        if self.pending_turn.is_none() && self.state != TransportState::Disconnected {
            if let Some(old_s) = self.standby.take() {
                actions.push(CoreAction::CloseConnection {
                    conn_gen: old_s.conn_gen,
                });
            }
            self.next_conn_gen += 1;
            let conn_gen = self.next_conn_gen;
            self.standby = Some(StandbyCandidate {
                conn_gen,
                lang_ver: self.requested_lang_ver,
                target_language: normalized.clone(),
                ready: false,
                expires_at: None,
            });
            actions.push(CoreAction::PrewarmStandby {
                conn_gen,
                target_language: normalized,
                lang_ver: self.requested_lang_ver,
            });
        }

        Ok((self.requested_lang_ver, actions))
    }

    pub fn clear_transcript(
        &mut self,
        current_turn_input_watermark_ms: Option<u64>,
    ) -> Result<TranscriptDelta, SonloError> {
        let mut active_keys = Vec::new();
        let mut closed_keys: Vec<(u64, u64)> = self
            .draining_tails
            .iter()
            .map(|dt| (dt.conn_gen, dt.turn_gen))
            .collect();

        if matches!(
            self.state,
            TransportState::Translating | TransportState::Tail
        ) {
            if let Some(c) = self.active_conn_gen {
                active_keys.push((c, self.active_turn_gen));
            }
        } else if let Some(c) = self.active_conn_gen {
            if self.active_turn_gen > 0 {
                closed_keys.push((c, self.active_turn_gen));
            }
        }

        Ok(self.transcript.clear_with_turns(
            &active_keys,
            &closed_keys,
            current_turn_input_watermark_ms,
        ))
    }

    pub fn on_ptt_down(&mut self, now: Duration) -> Result<Vec<CoreAction>, SonloError> {
        let (s_gen, c_gen) = self.safety_gate.snapshot_gens();
        self.on_ptt_down_with_gens(s_gen, c_gen, now)
    }

    /// Opens a turn with the safety and capture generations recorded at key-down.
    /// The gate rejects the press if a screen lock or release invalidated it.
    pub fn on_ptt_down_with_gens(
        &mut self,
        expected_safety_gen: u64,
        expected_capture_gen: u64,
        now: Duration,
    ) -> Result<Vec<CoreAction>, SonloError> {
        if self.require_key_zero_before_rearm {
            return Err(SonloError::KeyZeroRequiredBeforeRearm);
        }
        self.physical_hotkey_pressed = true;
        self.require_key_zero_before_rearm = true;
        if let Some(pf) = &self.last_preflight {
            if !pf.is_valid_for_capture() {
                return Err(SonloError::NoValidPhysicalMic);
            }
        }

        let mut actions = Vec::new();

        match self.state {
            TransportState::Disconnected
            | TransportState::Connecting
            | TransportState::OfflineMuted => {
                return Err(SonloError::SessionNotReady);
            }
            TransportState::Translating | TransportState::PassthroughLive => {
                self.require_key_zero_before_rearm = false;
                return Ok(actions);
            }
            TransportState::Ready | TransportState::Tail => {
                let was_tail = self.state == TransportState::Tail;
                let will_detach_active_tail =
                    was_tail && self.pending_turn.is_none() && self.active_tail_draining;
                let has_ready_same_lang = self.has_ready_standby(self.active_lang_ver, now);
                let has_ready_req_lang = self.has_ready_standby(self.requested_lang_ver, now);
                let entering_pending =
                    self.requested_lang_ver != self.active_lang_ver && !has_ready_req_lang;

                let will_have_draining_tails = !self.draining_tails.is_empty()
                    || (will_detach_active_tail && self.active_conn_gen.is_some());
                let target_output_mode = if entering_pending && !will_have_draining_tails {
                    OutputGateMode::Silence
                } else {
                    OutputGateMode::Translated
                };

                self.safety_gate
                    .try_open_gate(
                        expected_safety_gen,
                        expected_capture_gen,
                        true,
                        target_output_mode,
                    )
                    .map_err(|_| SonloError::SafetyGateRejected)?;

                self.require_key_zero_before_rearm = false;
                let old_turn_gen = self.active_turn_gen;
                self.next_press_id += 1;
                let press_id = self.next_press_id;
                self.active_turn_gen += 1;
                let new_turn_gen = self.active_turn_gen;

                let mut detached_old_conn = false;
                if was_tail {
                    if self.pending_turn.take().is_some() {
                        // A turn still waiting for its language has no playback to drain.
                        self.pending_turn_safety_gen = None;
                        self.active_tail_draining = false;
                        actions.push(CoreAction::DiscardPendingAudio);
                    } else if self.active_tail_draining {
                        self.active_tail_draining = false;
                        if let Some(old_c) = self.active_conn_gen.take() {
                            if self.pending_primary_setup_conn_gen == Some(old_c) {
                                self.pending_primary_setup_conn_gen = None;
                            }
                            self.draining_tails.push_back(DrainingTail {
                                conn_gen: old_c,
                                turn_gen: old_turn_gen,
                            });
                            actions.push(CoreAction::DetachTailForDrain {
                                conn_gen: old_c,
                                turn_gen: old_turn_gen,
                            });
                            detached_old_conn = true;
                        }
                    }
                }

                if self.requested_lang_ver == self.active_lang_ver {
                    if detached_old_conn || self.active_conn_gen.is_none() {
                        if has_ready_same_lang {
                            if let Some(promoted) =
                                self.take_ready_standby(self.active_lang_ver, now)
                            {
                                self.active_conn_gen = Some(promoted.conn_gen);
                                self.pending_primary_setup_conn_gen = None;
                            }
                        } else {
                            self.next_conn_gen += 1;
                            let fresh_cg = self.next_conn_gen;
                            self.active_conn_gen = Some(fresh_cg);
                            self.pending_primary_setup_conn_gen = Some(fresh_cg);
                            let target_lang = self
                                .active_target_language
                                .clone()
                                .unwrap_or_else(|| "en".to_string());
                            actions.push(CoreAction::ConnectPrimary {
                                conn_gen: fresh_cg,
                                target_language: target_lang,
                                lang_ver: self.active_lang_ver,
                            });
                        }
                    }
                    self.commit_translating_turn(
                        press_id,
                        new_turn_gen,
                        expected_safety_gen,
                        expected_capture_gen,
                        &mut actions,
                    );
                } else if has_ready_req_lang {
                    if let Some(promoted) = self.take_ready_standby(self.requested_lang_ver, now) {
                        if let Some(old_c) = self.active_conn_gen.replace(promoted.conn_gen) {
                            actions.push(CoreAction::CloseConnection { conn_gen: old_c });
                        }
                        self.pending_primary_setup_conn_gen = None;
                        self.active_lang_ver = promoted.lang_ver;
                        self.active_target_language = Some(promoted.target_language);
                        self.pending_target_language = None;
                        self.commit_translating_turn(
                            press_id,
                            new_turn_gen,
                            expected_safety_gen,
                            expected_capture_gen,
                            &mut actions,
                        );
                    }
                } else {
                    self.active_press_id = Some(press_id);
                    self.active_press_gens = Some((expected_safety_gen, expected_capture_gen));
                    self.pending_turn_safety_gen = Some(expected_safety_gen);
                    self.current_press_speech_confirmed = false;
                    self.pending_turn = Some(PendingTurn {
                        press_id,
                        turn_gen: new_turn_gen,
                        locked_lang_ver: self.requested_lang_ver,
                        speech_confirmed: false,
                        released_at: None,
                        wait_deadline: now.saturating_add(PENDING_TURN_TIMEOUT),
                        reason: WaitReason::LanguageSwitch,
                    });

                    let needs_spawn = self
                        .standby
                        .as_ref()
                        .is_none_or(|s| s.lang_ver != self.requested_lang_ver);
                    if needs_spawn {
                        if let Some(old_s) = self.standby.take() {
                            actions.push(CoreAction::CloseConnection {
                                conn_gen: old_s.conn_gen,
                            });
                        }
                        self.next_conn_gen += 1;
                        let standby_cg = self.next_conn_gen;
                        let target_lang = self
                            .pending_target_language
                            .clone()
                            .or_else(|| self.active_target_language.clone())
                            .unwrap_or_else(|| "en".to_string());
                        self.standby = Some(StandbyCandidate {
                            conn_gen: standby_cg,
                            lang_ver: self.requested_lang_ver,
                            target_language: target_lang.clone(),
                            ready: false,
                            expires_at: None,
                        });
                        actions.push(CoreAction::PrewarmStandby {
                            conn_gen: standby_cg,
                            target_language: target_lang,
                            lang_ver: self.requested_lang_ver,
                        });
                    }

                    self.transition_to(TransportState::Translating);
                    actions.push(CoreAction::StartCaptureTurn {
                        press_id,
                        turn_gen: new_turn_gen,
                        safety_gen: expected_safety_gen,
                        capture_gen: expected_capture_gen,
                    });
                    actions.push(CoreAction::StateChanged(self.state_snapshot()));
                }
            }
            TransportState::PassthroughIdle => {
                self.safety_gate
                    .try_open_gate(
                        expected_safety_gen,
                        expected_capture_gen,
                        true,
                        OutputGateMode::Passthrough,
                    )
                    .map_err(|_| SonloError::SafetyGateRejected)?;

                self.require_key_zero_before_rearm = false;
                self.next_press_id += 1;
                let press_id = self.next_press_id;
                self.active_turn_gen += 1;
                let turn_gen = self.active_turn_gen;

                self.active_press_id = Some(press_id);
                self.active_press_gens = Some((expected_safety_gen, expected_capture_gen));
                self.transition_to(TransportState::PassthroughLive);
                actions.push(CoreAction::StartCaptureTurn {
                    press_id,
                    turn_gen,
                    safety_gen: expected_safety_gen,
                    capture_gen: expected_capture_gen,
                });
                actions.push(CoreAction::SwitchToPassthrough {
                    safety_gen: expected_safety_gen,
                    capture_gen: expected_capture_gen,
                });
                actions.push(CoreAction::StateChanged(self.state_snapshot()));
            }
        }

        Ok(actions)
    }

    /// Drop unsent input without releasing a held hotkey or ending another turn's playback.
    pub fn discard_input_turn(&mut self, turn_gen: u64, now: Duration) {
        if self.active_turn_gen == turn_gen {
            if self
                .pending_turn
                .take_if(|turn| turn.turn_gen == turn_gen)
                .is_some()
            {
                self.pending_turn_safety_gen = None;
            }
            self.current_press_speech_confirmed = false;
            if self.state == TransportState::Translating {
                if self.active_press_id.take().is_some() {
                    self.active_press_gens = None;
                    self.safety_gate.sync_on_ptt_up(false);
                    if self.draining_tails.is_empty() {
                        self.safety_gate.close_output_silence();
                    }
                }
                return;
            }
        }
        self.handle_event(CoreEvent::TailRenderConfirmed { turn_gen }, now);
    }

    pub fn on_ptt_up(&mut self, now: Duration) -> Vec<CoreAction> {
        self.physical_hotkey_pressed = false;
        self.require_key_zero_before_rearm = false;
        let mut actions = Vec::new();

        match self.state {
            TransportState::Translating => {
                self.safety_gate.sync_on_ptt_up(false);
                self.active_press_id = None;
                self.active_press_gens = None;

                if let Some(pending) = &mut self.pending_turn {
                    if pending.speech_confirmed {
                        pending.released_at = Some(now);
                        self.active_tail_draining = true;
                        self.transition_to(TransportState::Tail);
                        actions.push(CoreAction::StateChanged(self.state_snapshot()));
                    } else {
                        self.pending_turn = None;
                        self.pending_turn_safety_gen = None;
                        actions.push(CoreAction::DiscardPendingAudio);
                        if self.draining_tails.is_empty() {
                            self.finish_to_idle_state(now, &mut actions);
                        } else {
                            self.active_tail_draining = false;
                            self.transition_to(TransportState::Tail);
                            actions.push(CoreAction::StateChanged(self.state_snapshot()));
                        }
                    }
                    return actions;
                }

                if self.current_press_speech_confirmed {
                    self.current_press_speech_confirmed = false;
                    self.active_tail_draining = true;
                    self.transition_to(TransportState::Tail);
                    if let Some(c) = self.active_conn_gen {
                        actions.push(CoreAction::SendTurnEnd {
                            conn_gen: c,
                            turn_gen: self.active_turn_gen,
                        });
                    }
                    actions.push(CoreAction::StateChanged(self.state_snapshot()));
                } else {
                    actions.push(CoreAction::DiscardPendingAudio);
                    if self.draining_tails.is_empty() {
                        self.finish_to_idle_state(now, &mut actions);
                    } else {
                        self.active_tail_draining = false;
                        self.transition_to(TransportState::Tail);
                        actions.push(CoreAction::StateChanged(self.state_snapshot()));
                    }
                }
            }
            TransportState::PassthroughLive => {
                self.safety_gate.sync_on_ptt_up(true);
                self.active_press_id = None;
                self.active_press_gens = None;

                if let Some(delta) = self.transcript.finalize_turn(self.active_turn_gen) {
                    actions.push(CoreAction::TranscriptDelta(delta));
                }
                self.finish_passthrough_release(now, &mut actions, true);
            }
            _ => {}
        }

        actions
    }

    pub fn force_release_ptt(
        &mut self,
        reason: ForceReleaseReason,
        now: Duration,
    ) -> Vec<CoreAction> {
        let mut actions = Vec::new();
        self.safety_gate.sync_force_close_all();

        let active_press_in_flight = self.physical_hotkey_pressed
            || matches!(
                self.state,
                TransportState::Translating | TransportState::PassthroughLive
            );
        if reason != ForceReleaseReason::StopSession && active_press_in_flight {
            self.require_key_zero_before_rearm = true;
        }
        self.active_press_id = None;
        self.active_press_gens = None;
        self.pending_turn_safety_gen = None;
        self.active_tail_draining = false;
        self.current_press_speech_confirmed = false;

        if self.pending_turn.take().is_some() {
            actions.push(CoreAction::DiscardPendingAudio);
        }
        while let Some(dt) = self.draining_tails.pop_front() {
            actions.push(CoreAction::InvalidateTranslatorTurn {
                conn_gen: dt.conn_gen,
                old_turn_gen: dt.turn_gen,
            });
            actions.push(CoreAction::CloseConnection {
                conn_gen: dt.conn_gen,
            });
            if let Some(delta) = self.transcript.finalize_turn(dt.turn_gen) {
                actions.push(CoreAction::TranscriptDelta(delta));
            }
        }

        let can_recover_to_ready = !matches!(
            reason,
            ForceReleaseReason::MicDisconnected
                | ForceReleaseReason::PermissionRevoked
                | ForceReleaseReason::VirtualMicFailed
        );

        match self.state {
            TransportState::Translating | TransportState::Tail => {
                let old_tg = self.active_turn_gen;
                self.active_turn_gen += 1;
                if let Some(c) = self.active_conn_gen {
                    actions.push(CoreAction::InvalidateTranslatorTurn {
                        conn_gen: c,
                        old_turn_gen: old_tg,
                    });
                }
                actions.push(CoreAction::AbortDownlinkTurn {
                    old_turn_gen: old_tg,
                    new_turn_gen: self.active_turn_gen,
                });
                if let Some(delta) = self.transcript.finalize_turn(old_tg) {
                    actions.push(CoreAction::TranscriptDelta(delta));
                }
                self.finish_to_idle_state(now, &mut actions);
            }
            TransportState::PassthroughLive => {
                if let Some(delta) = self.transcript.finalize_turn(self.active_turn_gen) {
                    actions.push(CoreAction::TranscriptDelta(delta));
                }
                self.finish_passthrough_release(now, &mut actions, can_recover_to_ready);
            }
            _ => {}
        }

        actions
    }

    pub fn handle_event(&mut self, event: CoreEvent, now: Duration) -> Vec<CoreAction> {
        let mut actions = Vec::new();
        match event {
            CoreEvent::SetupComplete {
                conn_gen,
                lang_ver,
                preflight_recheck,
            } => {
                let is_initial_connecting = self.state == TransportState::Connecting
                    && self.active_conn_gen == Some(conn_gen);
                let is_pipelined_primary = self.active_conn_gen == Some(conn_gen)
                    && self.pending_primary_setup_conn_gen == Some(conn_gen)
                    && matches!(
                        self.state,
                        TransportState::Translating | TransportState::Tail | TransportState::Ready
                    );

                if !is_initial_connecting && !is_pipelined_primary {
                    actions.push(CoreAction::CloseConnection { conn_gen });
                    return actions;
                }
                self.pending_primary_setup_conn_gen = None;
                self.last_preflight = Some(preflight_recheck.clone());

                if is_initial_connecting {
                    if !preflight_recheck.is_valid_for_capture() {
                        self.active_conn_gen = None;
                        self.transition_to(TransportState::Disconnected);
                        actions.push(CoreAction::CloseConnection { conn_gen });
                        actions.push(CoreAction::EmitAlert(AlertEvent {
                            code: "PREFLIGHT_RECHECK_FAILED".into(),
                            severity: AlertSeverity::Error,
                            message: "设备或权限复检失败，已断开连接".into(),
                        }));
                        actions.push(CoreAction::StateChanged(self.state_snapshot()));
                        return actions;
                    }
                    self.active_lang_ver = lang_ver;
                    self.transition_to(TransportState::Ready);
                    actions.push(CoreAction::ClearAlerts);
                    actions.push(CoreAction::StateChanged(self.state_snapshot()));
                    self.maybe_promote_standby_in_ready(now, &mut actions);
                } else {
                    if !preflight_recheck.is_valid_for_capture() {
                        actions.extend(
                            self.force_release_ptt(ForceReleaseReason::PermissionRevoked, now),
                        );
                        actions.push(CoreAction::CloseConnection { conn_gen });
                        if self.active_conn_gen == Some(conn_gen) {
                            self.active_conn_gen = None;
                            self.transition_to(self.offline_idle());
                            actions.push(CoreAction::StateChanged(self.state_snapshot()));
                        }
                        return actions;
                    }
                    self.active_lang_ver = lang_ver;
                    actions.push(CoreAction::ClearAlerts);
                }
            }

            CoreEvent::StandbySetupComplete { conn_gen, lang_ver } => {
                self.handle_standby_setup_complete(conn_gen, lang_ver, now, &mut actions);
            }

            CoreEvent::SpeechConfirmed { press_id } => {
                if self.active_press_id == Some(press_id) {
                    self.current_press_speech_confirmed = true;
                }
                if let Some(pending) = &mut self.pending_turn {
                    if pending.press_id == press_id {
                        pending.speech_confirmed = true;
                    }
                }
            }

            CoreEvent::TailRenderConfirmed { turn_gen }
            | CoreEvent::TailIdleTimeout { turn_gen } => {
                if let Some(drained) = self
                    .draining_tails
                    .iter()
                    .position(|t| t.turn_gen == turn_gen)
                    .and_then(|pos| self.draining_tails.remove(pos))
                {
                    if let Some(delta) = self.transcript.finalize_turn(drained.turn_gen) {
                        actions.push(CoreAction::TranscriptDelta(delta));
                    }
                    actions.push(CoreAction::CloseConnection {
                        conn_gen: drained.conn_gen,
                    });
                    if self.state == TransportState::Tail
                        && !self.active_tail_draining
                        && self.draining_tails.is_empty()
                        && self.pending_turn.is_none()
                    {
                        self.finish_to_idle_state(now, &mut actions);
                    }
                } else if self.state == TransportState::Tail
                    && self.active_turn_gen == turn_gen
                    && self.pending_turn.is_none()
                {
                    self.active_tail_draining = false;
                    if let Some(delta) = self.transcript.finalize_turn(turn_gen) {
                        actions.push(CoreAction::TranscriptDelta(delta));
                    }
                    if self.draining_tails.is_empty() {
                        self.finish_to_idle_state(now, &mut actions);
                    }
                }
            }

            CoreEvent::TailAbsoluteTimeout { conn_gen, turn_gen } => {
                if let Some(timed_out) = self
                    .draining_tails
                    .iter()
                    .position(|t| t.conn_gen == conn_gen && t.turn_gen == turn_gen)
                    .and_then(|pos| self.draining_tails.remove(pos))
                {
                    if let Some(delta) = self.transcript.finalize_turn(timed_out.turn_gen) {
                        actions.push(CoreAction::TranscriptDelta(delta));
                    }
                    actions.push(CoreAction::CloseConnection {
                        conn_gen: timed_out.conn_gen,
                    });
                    actions.push(CoreAction::EmitAlert(AlertEvent {
                        code: "DETACHED_TAIL_TIMEOUT".into(),
                        severity: AlertSeverity::Warning,
                        message: "前一段翻译尾音超时，已自动结束该段播报".into(),
                    }));
                    if self.state == TransportState::Tail
                        && !self.active_tail_draining
                        && self.draining_tails.is_empty()
                        && self.pending_turn.is_none()
                    {
                        self.finish_to_idle_state(now, &mut actions);
                    }
                } else if self.state == TransportState::Tail
                    && self.active_conn_gen == Some(conn_gen)
                    && self.active_turn_gen == turn_gen
                {
                    self.safety_gate.sync_force_close_all();
                    self.active_conn_gen = None;
                    self.pending_primary_setup_conn_gen = None;
                    self.active_tail_draining = false;
                    self.go_away_pending = false;
                    self.latest_swap_deadline = None;
                    self.close_standby(&mut actions);
                    if self.pending_turn.take().is_some() {
                        self.pending_turn_safety_gen = None;
                        actions.push(CoreAction::DiscardPendingAudio);
                    }
                    while let Some(dt) = self.draining_tails.pop_front() {
                        if let Some(delta) = self.transcript.finalize_turn(dt.turn_gen) {
                            actions.push(CoreAction::TranscriptDelta(delta));
                        }
                        actions.push(CoreAction::CloseConnection {
                            conn_gen: dt.conn_gen,
                        });
                    }
                    if let Some(delta) = self.transcript.finalize_turn(turn_gen) {
                        actions.push(CoreAction::TranscriptDelta(delta));
                    }
                    let old_tg = self.active_turn_gen;
                    self.active_turn_gen += 1;
                    actions.push(CoreAction::AbortDownlinkTurn {
                        old_turn_gen: old_tg,
                        new_turn_gen: self.active_turn_gen,
                    });
                    actions.push(CoreAction::CloseConnection { conn_gen });
                    actions.push(CoreAction::EmitAlert(AlertEvent {
                        code: "TAIL_ABSOLUTE_TIMEOUT".into(),
                        severity: AlertSeverity::Error,
                        message: "翻译尾音超时，已静音".into(),
                    }));
                    self.transition_to(self.offline_idle());
                    actions.push(CoreAction::StateChanged(self.state_snapshot()));
                }
            }

            CoreEvent::GoAway {
                conn_gen,
                time_left,
            } => {
                if self.active_conn_gen != Some(conn_gen) {
                    return actions;
                }
                self.go_away_pending = true;
                if time_left <= GO_AWAY_IMMEDIATE_PREWARM_THRESHOLD {
                    self.latest_swap_deadline = Some(now);
                    self.ensure_standby_prewarm(&mut actions);
                } else {
                    self.latest_swap_deadline = Some(
                        now.saturating_add(time_left)
                            .saturating_sub(GO_AWAY_IMMEDIATE_PREWARM_THRESHOLD),
                    );
                }
            }

            CoreEvent::ConnectionLost { conn_gen, reason } => {
                self.handle_connection_lost(conn_gen, &reason, now, &mut actions);
            }

            CoreEvent::TranscriptionFragment {
                conn_gen,
                turn_gen,
                audio_offset_ms,
                is_input,
                text,
                language_code,
                finished,
            } => {
                let matches_active = matches!(
                    self.state,
                    TransportState::Translating | TransportState::Tail
                ) && self.active_conn_gen == Some(conn_gen)
                    && self.active_turn_gen == turn_gen;
                let matches_draining = self
                    .draining_tails
                    .iter()
                    .any(|t| t.conn_gen == conn_gen && t.turn_gen == turn_gen);
                if !matches_active && !matches_draining {
                    return actions;
                }
                if let Some(delta) = self.transcript.upsert_translation_fragment(
                    conn_gen,
                    turn_gen,
                    audio_offset_ms,
                    is_input,
                    &text,
                    language_code.as_deref(),
                    finished,
                ) {
                    actions.push(CoreAction::TranscriptDelta(delta));
                }
            }

            CoreEvent::PassthroughFirstNonZeroSample { turn_gen } => {
                if self.state == TransportState::PassthroughLive
                    && self.active_turn_gen == turn_gen
                    && self.safety_gate.is_capture_open()
                    && self.safety_gate.output_mode() == OutputGateMode::Passthrough
                {
                    if let Some(delta) = self
                        .transcript
                        .mark_passthrough_first_nonzero_sample(turn_gen)
                    {
                        actions.push(CoreAction::TranscriptDelta(delta));
                    }
                }
            }

            CoreEvent::DeviceStatusUpdated(preflight) => {
                let mic_lost = preflight.default_mic_loopback
                    || !preflight.physical_mic_valid
                    || preflight.physical_mic_count == 0;
                let virt_lost = !preflight.virtual_mic_ready;
                self.last_preflight = Some(preflight);
                if virt_lost {
                    actions
                        .extend(self.force_release_ptt(ForceReleaseReason::VirtualMicFailed, now));
                } else if mic_lost {
                    actions
                        .extend(self.force_release_ptt(ForceReleaseReason::MicDisconnected, now));
                }
            }

            CoreEvent::Tick => {
                self.expire_pending_turn(now, &mut actions);

                if let Some(deadline) = self.latest_swap_deadline {
                    if self.go_away_pending
                        && now >= deadline
                        && self.standby_retries <= MAX_STANDBY_RETRIES
                    {
                        self.ensure_standby_prewarm(&mut actions);
                    }
                }

                if let Some(expired) = self
                    .standby
                    .take_if(|s| s.expires_at.is_some_and(|exp| now >= exp))
                {
                    actions.push(CoreAction::CloseConnection {
                        conn_gen: expired.conn_gen,
                    });
                    if self.go_away_pending && self.standby_retries <= MAX_STANDBY_RETRIES {
                        self.ensure_standby_prewarm(&mut actions);
                    }
                }

                if let Some(expired_rd) = self
                    .ready_deferred
                    .take_if(|rd| rd.expires_at.is_some_and(|exp| now >= exp))
                {
                    actions.push(CoreAction::CloseConnection {
                        conn_gen: expired_rd.conn_gen,
                    });
                }
            }
        }
        actions
    }

    fn expire_pending_turn(&mut self, now: Duration, actions: &mut Vec<CoreAction>) {
        if let Some(pending) = self.pending_turn.take_if(|p| now >= p.wait_deadline) {
            self.require_key_zero_before_rearm |= self.physical_hotkey_pressed;
            self.active_press_id = None;
            self.active_press_gens = None;
            self.pending_turn_safety_gen = None;
            self.active_tail_draining = false;
            self.current_press_speech_confirmed = false;
            // Retrying on the stalled connection would reuse the same incomplete handshake.
            if let Some(stalled) = self
                .standby
                .take_if(|s| s.lang_ver == pending.locked_lang_ver && !s.ready)
            {
                actions.push(CoreAction::CloseConnection {
                    conn_gen: stalled.conn_gen,
                });
            }
            actions.push(CoreAction::DiscardPendingAudio);
            actions.push(CoreAction::EmitAlert(AlertEvent {
                code: "LANGUAGE_WAIT_TIMEOUT".into(),
                severity: AlertSeverity::Warning,
                message: "目标语言连接未就绪，请重试发言".into(),
            }));
            if !self.draining_tails.is_empty() {
                let _ = self.safety_gate.sync_on_ptt_up(false);
                self.transition_to(TransportState::Tail);
            } else if self.active_conn_gen.is_some() {
                let _ = self.safety_gate.sync_force_close_all();
                self.transition_to(TransportState::Ready);
            } else {
                let _ = self.safety_gate.sync_force_close_all();
                self.transition_to(self.offline_idle());
            }
            actions.push(CoreAction::StateChanged(self.state_snapshot()));
        }
    }

    fn commit_translating_turn(
        &mut self,
        press_id: u64,
        turn_gen: u64,
        safety_gen: u64,
        capture_gen: u64,
        actions: &mut Vec<CoreAction>,
    ) {
        self.active_press_id = Some(press_id);
        self.active_press_gens = Some((safety_gen, capture_gen));
        self.pending_turn_safety_gen = None;
        self.current_press_speech_confirmed = false;
        self.transition_to(TransportState::Translating);
        actions.push(CoreAction::StartCaptureTurn {
            press_id,
            turn_gen,
            safety_gen,
            capture_gen,
        });
        actions.push(CoreAction::SendAudioToPrimary);
        actions.push(CoreAction::StateChanged(self.state_snapshot()));
    }

    fn handle_standby_setup_complete(
        &mut self,
        conn_gen: u64,
        lang_ver: u64,
        now: Duration,
        actions: &mut Vec<CoreAction>,
    ) {
        let Some(standby) = &mut self.standby else {
            actions.push(CoreAction::CloseConnection { conn_gen });
            return;
        };
        if standby.conn_gen != conn_gen || standby.lang_ver != lang_ver {
            actions.push(CoreAction::CloseConnection { conn_gen });
            return;
        }
        if self
            .pending_turn
            .as_ref()
            .is_some_and(|p| now >= p.wait_deadline)
        {
            self.expire_pending_turn(now, actions);
            return;
        }
        standby.ready = true;
        standby.expires_at = Some(now.saturating_add(STANDBY_TTL));
        self.standby_retries = 0;

        // Late setup must not reopen output after the turn has left translation or playback.
        if matches!(
            self.state,
            TransportState::Translating | TransportState::Tail
        ) {
            if let Some(pending) = self.pending_turn.take_if(|p| p.locked_lang_ver == lang_ver) {
                let expected_safety_gen = self.pending_turn_safety_gen.take();
                if let Some(promoted) = self.standby.take() {
                    if let Some(old_c) = self.active_conn_gen.replace(promoted.conn_gen) {
                        actions.push(CoreAction::CloseConnection { conn_gen: old_c });
                    }
                    self.pending_primary_setup_conn_gen = None;
                    self.active_lang_ver = promoted.lang_ver;
                    self.active_target_language = Some(promoted.target_language);
                    if self.requested_lang_ver == self.active_lang_ver {
                        self.pending_target_language = None;
                    }

                    let gate_opened = if pending.released_at.is_some() {
                        // Normal release permits playback, but a concurrent forced close invalidates it.
                        let (cur_s, cur_c) = self.safety_gate.snapshot_gens();
                        let s_matches = expected_safety_gen.is_none_or(|exp| exp == cur_s);
                        s_matches
                            && self
                                .safety_gate
                                .try_open_gate(cur_s, cur_c, false, OutputGateMode::Translated)
                                .is_ok()
                    } else if let Some((s_gen, c_gen)) = self.active_press_gens {
                        self.safety_gate
                            .try_open_gate(s_gen, c_gen, true, OutputGateMode::Translated)
                            .is_ok()
                    } else {
                        false
                    };

                    if !gate_opened {
                        self.require_key_zero_before_rearm |= self.physical_hotkey_pressed;
                        self.active_press_id = None;
                        self.active_press_gens = None;
                        self.active_tail_draining = false;
                        self.current_press_speech_confirmed = false;
                        actions.push(CoreAction::DiscardPendingAudio);
                        self.finish_to_idle_state(now, actions);
                        return;
                    }

                    if pending.released_at.is_some() {
                        actions.push(CoreAction::FlushPendingTurnAndEnd {
                            conn_gen: promoted.conn_gen,
                            turn_gen: pending.turn_gen,
                        });
                    } else {
                        actions.push(CoreAction::FlushPendingTurnAndContinue {
                            conn_gen: promoted.conn_gen,
                            turn_gen: pending.turn_gen,
                        });
                    }
                    actions.push(CoreAction::StateChanged(self.state_snapshot()));
                    return;
                }
            }
        }

        if self.state == TransportState::Ready {
            self.maybe_promote_standby_in_ready(now, actions);
            return;
        }

        if self.state == self.offline_idle() {
            let preflight_ok = self
                .last_preflight
                .as_ref()
                .is_none_or(PreflightInput::is_valid_for_capture);
            if preflight_ok {
                if let Some(promoted) = self.standby.take() {
                    self.active_conn_gen = Some(promoted.conn_gen);
                    self.pending_primary_setup_conn_gen = None;
                    self.active_lang_ver = promoted.lang_ver;
                    self.active_target_language = Some(promoted.target_language);
                    if self.requested_lang_ver == self.active_lang_ver {
                        self.pending_target_language = None;
                    }
                    self.transition_to(TransportState::Ready);
                    actions.push(CoreAction::ClearAlerts);
                    actions.push(CoreAction::StateChanged(self.state_snapshot()));
                }
            }
            return;
        }

        if self.state == TransportState::PassthroughLive {
            if let Some(promoted) = self.standby.take() {
                if let Some(old_rd) = self.ready_deferred.replace(ReadyDeferred {
                    conn_gen: promoted.conn_gen,
                    lang_ver: promoted.lang_ver,
                    target_language: promoted.target_language,
                    expires_at: promoted.expires_at,
                }) {
                    actions.push(CoreAction::CloseConnection {
                        conn_gen: old_rd.conn_gen,
                    });
                }
            }
        }
    }

    fn has_ready_standby(&self, expected_lang_ver: u64, now: Duration) -> bool {
        self.standby.as_ref().is_some_and(|s| {
            s.ready && s.lang_ver == expected_lang_ver && s.expires_at.is_none_or(|exp| now < exp)
        })
    }

    fn finish_to_idle_state(&mut self, now: Duration, actions: &mut Vec<CoreAction>) {
        self.safety_gate.close_output_silence();
        if self.active_conn_gen.is_some() {
            self.transition_to(TransportState::Ready);
            actions.push(CoreAction::StateChanged(self.state_snapshot()));
            self.maybe_promote_standby_in_ready(now, actions);
        } else if let Some(promoted) = self.take_ready_standby(self.requested_lang_ver, now) {
            self.active_conn_gen = Some(promoted.conn_gen);
            self.pending_primary_setup_conn_gen = None;
            self.active_lang_ver = promoted.lang_ver;
            self.active_target_language = Some(promoted.target_language);
            if self.requested_lang_ver == self.active_lang_ver {
                self.pending_target_language = None;
            }
            self.go_away_pending = false;
            self.latest_swap_deadline = None;
            self.transition_to(TransportState::Ready);
            actions.push(CoreAction::StateChanged(self.state_snapshot()));
        } else {
            self.transition_to(self.offline_idle());
            actions.push(CoreAction::StateChanged(self.state_snapshot()));
        }
    }

    fn take_ready_standby(
        &mut self,
        expected_lang_ver: u64,
        now: Duration,
    ) -> Option<StandbyCandidate> {
        self.standby.take_if(|s| {
            s.ready && s.lang_ver == expected_lang_ver && s.expires_at.is_none_or(|exp| now < exp)
        })
    }

    fn maybe_promote_standby_in_ready(&mut self, now: Duration, actions: &mut Vec<CoreAction>) {
        let should_promote = self.go_away_pending
            || self.active_lang_ver != self.requested_lang_ver
            || self.active_conn_gen.is_none();
        if !should_promote {
            return;
        }
        if let Some(promoted) = self.take_ready_standby(self.requested_lang_ver, now) {
            if let Some(old_c) = self.active_conn_gen.replace(promoted.conn_gen) {
                actions.push(CoreAction::CloseConnection { conn_gen: old_c });
            }
            self.active_lang_ver = promoted.lang_ver;
            self.active_target_language = Some(promoted.target_language);
            if self.requested_lang_ver == self.active_lang_ver {
                self.pending_target_language = None;
            }
            self.go_away_pending = false;
            self.latest_swap_deadline = None;
            actions.push(CoreAction::StateChanged(self.state_snapshot()));
        }
    }

    fn handle_connection_lost(
        &mut self,
        conn_gen: u64,
        reason: &str,
        now: Duration,
        actions: &mut Vec<CoreAction>,
    ) {
        if let Some(lost) = self
            .draining_tails
            .iter()
            .position(|t| t.conn_gen == conn_gen)
            .and_then(|pos| self.draining_tails.remove(pos))
        {
            if let Some(delta) = self.transcript.finalize_turn(lost.turn_gen) {
                actions.push(CoreAction::TranscriptDelta(delta));
            }
            actions.push(CoreAction::EmitAlert(AlertEvent {
                code: "DETACHED_TAIL_DISCONNECTED".into(),
                severity: AlertSeverity::Warning,
                message: format!("前一段尾音连接提前断开：{reason}"),
            }));
            if self.state == TransportState::Tail
                && !self.active_tail_draining
                && self.draining_tails.is_empty()
                && self.pending_turn.is_none()
            {
                self.finish_to_idle_state(now, actions);
            }
            return;
        }

        if self
            .ready_deferred
            .as_ref()
            .is_some_and(|rd| rd.conn_gen == conn_gen)
        {
            self.ready_deferred = None;
            actions.push(CoreAction::EmitAlert(AlertEvent {
                code: "DEFERRED_CANDIDATE_LOST".into(),
                severity: AlertSeverity::Warning,
                message: format!("重连候选再次断开：{reason}"),
            }));
            return;
        }

        if let Some(dropped) = self.standby.take_if(|s| s.conn_gen == conn_gen) {
            if self
                .pending_turn
                .as_ref()
                .is_some_and(|p| p.locked_lang_ver == dropped.lang_ver)
            {
                self.require_key_zero_before_rearm |= self.physical_hotkey_pressed;
                self.pending_turn_safety_gen = None;
                self.pending_turn = None;
                self.active_press_id = None;
                self.active_press_gens = None;
                actions.push(CoreAction::DiscardPendingAudio);
                actions.push(CoreAction::EmitAlert(AlertEvent {
                    code: "LANGUAGE_CANDIDATE_FAILED".into(),
                    severity: AlertSeverity::Warning,
                    message: format!("目标语言连接失败：{reason}"),
                }));
                if !self.draining_tails.is_empty() {
                    self.active_tail_draining = false;
                    let _ = self.safety_gate.sync_on_ptt_up(false);
                    self.transition_to(TransportState::Tail);
                } else if self.active_conn_gen.is_some() {
                    let _ = self.safety_gate.sync_force_close_all();
                    self.transition_to(TransportState::Ready);
                } else {
                    let _ = self.safety_gate.sync_force_close_all();
                    self.transition_to(self.offline_idle());
                }
                actions.push(CoreAction::StateChanged(self.state_snapshot()));
                return;
            }

            if self.active_conn_gen.is_some() && self.go_away_pending {
                self.standby_retries += 1;
                if self.standby_retries <= MAX_STANDBY_RETRIES {
                    self.ensure_standby_prewarm(actions);
                } else {
                    self.latest_swap_deadline = None;
                    actions.push(CoreAction::EmitAlert(AlertEvent {
                        code: "STANDBY_PREWARM_EXHAUSTED".into(),
                        severity: AlertSeverity::Warning,
                        message: format!("后台续连预热失败（主连接仍正常）：{reason}"),
                    }));
                }
            } else if self.state == TransportState::Ready
                && self.active_conn_gen.is_some()
                && self.pending_turn.is_none()
                && dropped.lang_ver == self.requested_lang_ver
                && self.requested_lang_ver != self.active_lang_ver
            {
                self.ensure_standby_prewarm(actions);
            } else if matches!(
                self.state,
                TransportState::OfflineMuted
                    | TransportState::PassthroughIdle
                    | TransportState::PassthroughLive
            ) {
                actions.push(CoreAction::EmitAlert(AlertEvent {
                    code: "RECONNECT_FAILED".into(),
                    severity: AlertSeverity::Error,
                    message: format!("重连失败：{reason}"),
                }));
            }
            return;
        }

        if self.active_conn_gen != Some(conn_gen) {
            return;
        }
        self.active_conn_gen = None;
        self.pending_primary_setup_conn_gen = None;
        self.go_away_pending = false;
        self.latest_swap_deadline = None;

        match self.state {
            TransportState::Connecting => {
                self.transition_to(TransportState::Disconnected);
                actions.push(CoreAction::EmitAlert(AlertEvent {
                    code: "INITIAL_CONNECT_FAILED".into(),
                    severity: AlertSeverity::Error,
                    message: format!("连接失败：{reason}"),
                }));
                actions.push(CoreAction::StateChanged(self.state_snapshot()));
            }
            TransportState::Ready => {
                if let Some(promoted) = self.take_ready_standby(self.requested_lang_ver, now) {
                    self.active_conn_gen = Some(promoted.conn_gen);
                    self.active_lang_ver = promoted.lang_ver;
                    self.active_target_language = Some(promoted.target_language);
                    if self.requested_lang_ver == self.active_lang_ver {
                        self.pending_target_language = None;
                    }
                } else {
                    self.transition_to(self.offline_idle());
                    actions.push(CoreAction::EmitAlert(AlertEvent {
                        code: "PRIMARY_DISCONNECTED".into(),
                        severity: AlertSeverity::Error,
                        message: format!("翻译连接已断开，已静音：{reason}"),
                    }));
                }
                actions.push(CoreAction::StateChanged(self.state_snapshot()));
            }
            TransportState::Translating => {
                self.safety_gate.sync_force_close_all();
                self.require_key_zero_before_rearm |= self.physical_hotkey_pressed;
                self.active_press_id = None;
                self.active_press_gens = None;
                self.current_press_speech_confirmed = false;
                self.pending_turn = None;
                self.pending_turn_safety_gen = None;
                actions.push(CoreAction::DiscardPendingAudio);
                let old_turn_gen = self.active_turn_gen;
                self.active_turn_gen += 1;
                actions.push(CoreAction::AbortDownlinkTurn {
                    old_turn_gen,
                    new_turn_gen: self.active_turn_gen,
                });
                if let Some(delta) = self.transcript.finalize_turn(old_turn_gen) {
                    actions.push(CoreAction::TranscriptDelta(delta));
                }
                self.close_standby(actions);
                while let Some(tail) = self.draining_tails.pop_front() {
                    if let Some(delta) = self.transcript.finalize_turn(tail.turn_gen) {
                        actions.push(CoreAction::TranscriptDelta(delta));
                    }
                    actions.push(CoreAction::CloseConnection {
                        conn_gen: tail.conn_gen,
                    });
                }
                self.transition_to(self.offline_idle());
                actions.push(CoreAction::EmitAlert(AlertEvent {
                    code: "PRIMARY_DISCONNECTED_MID_TURN".into(),
                    severity: AlertSeverity::Error,
                    message: format!("连接中断，本次发言已停止，请松开发言键：{reason}"),
                }));
                actions.push(CoreAction::StateChanged(self.state_snapshot()));
            }
            TransportState::Tail => {
                self.safety_gate.close_output_silence();
                self.active_tail_draining = false;
                self.close_standby(actions);
                if self.pending_turn.take().is_some() {
                    self.pending_turn_safety_gen = None;
                    actions.push(CoreAction::DiscardPendingAudio);
                }
                while let Some(dt) = self.draining_tails.pop_front() {
                    if let Some(delta) = self.transcript.finalize_turn(dt.turn_gen) {
                        actions.push(CoreAction::TranscriptDelta(delta));
                    }
                    actions.push(CoreAction::CloseConnection {
                        conn_gen: dt.conn_gen,
                    });
                }
                let old_tg = self.active_turn_gen;
                self.active_turn_gen += 1;
                actions.push(CoreAction::AbortDownlinkTurn {
                    old_turn_gen: old_tg,
                    new_turn_gen: self.active_turn_gen,
                });
                if let Some(delta) = self.transcript.finalize_turn(old_tg) {
                    actions.push(CoreAction::TranscriptDelta(delta));
                }
                self.transition_to(self.offline_idle());
                actions.push(CoreAction::EmitAlert(AlertEvent {
                    code: "PRIMARY_DISCONNECTED_IN_TAIL".into(),
                    severity: AlertSeverity::Error,
                    message: format!("尾音播报期间连接断开，已静音：{reason}"),
                }));
                actions.push(CoreAction::StateChanged(self.state_snapshot()));
            }
            _ => {}
        }
    }

    fn finish_passthrough_release(
        &mut self,
        now: Duration,
        actions: &mut Vec<CoreAction>,
        allow_ready_recovery: bool,
    ) {
        let preflight_ok = self
            .last_preflight
            .as_ref()
            .is_none_or(PreflightInput::is_valid_for_capture);

        if let Some(rd) = self.ready_deferred.take() {
            let not_expired = rd.expires_at.is_none_or(|exp| now < exp);
            if allow_ready_recovery && preflight_ok && not_expired {
                self.active_conn_gen = Some(rd.conn_gen);
                self.pending_primary_setup_conn_gen = None;
                self.active_lang_ver = rd.lang_ver;
                self.active_target_language = Some(rd.target_language);
                if self.requested_lang_ver == self.active_lang_ver {
                    self.pending_target_language = None;
                }
                self.transition_to(TransportState::Ready);
                actions.push(CoreAction::ClearAlerts);
                actions.push(CoreAction::StateChanged(self.state_snapshot()));
                return;
            }
            // Rejected or expired connections can still incur charges until closed.
            actions.push(CoreAction::CloseConnection {
                conn_gen: rd.conn_gen,
            });
        }
        self.transition_to(self.offline_idle());
        actions.push(CoreAction::StateChanged(self.state_snapshot()));
    }

    fn close_standby(&mut self, actions: &mut Vec<CoreAction>) {
        if let Some(standby) = self.standby.take() {
            actions.push(CoreAction::CloseConnection {
                conn_gen: standby.conn_gen,
            });
        }
    }

    fn ensure_standby_prewarm(&mut self, actions: &mut Vec<CoreAction>) {
        let target_lang_ver = self.requested_lang_ver;
        if self
            .standby
            .as_ref()
            .is_some_and(|s| s.lang_ver == target_lang_ver)
        {
            return;
        }
        if let Some(old) = self.standby.take() {
            actions.push(CoreAction::CloseConnection {
                conn_gen: old.conn_gen,
            });
        }
        self.next_conn_gen += 1;
        let conn_gen = self.next_conn_gen;
        let target_language = self
            .pending_target_language
            .clone()
            .or_else(|| self.active_target_language.clone())
            .unwrap_or_else(|| "en".to_string());
        self.standby = Some(StandbyCandidate {
            conn_gen,
            lang_ver: target_lang_ver,
            target_language: target_language.clone(),
            ready: false,
            expires_at: None,
        });
        actions.push(CoreAction::PrewarmStandby {
            conn_gen,
            target_language,
            lang_ver: target_lang_ver,
        });
    }

    fn transition_to(&mut self, next: TransportState) {
        if !next.allows_audio_output() {
            let _ = self.safety_gate.sync_force_close_all();
        }
        debug_assert!(
            next.allows_audio_output()
                || (self.safety_gate.output_mode() == OutputGateMode::Silence
                    && !self.safety_gate.is_capture_open()),
            "TR19 invariant violated on transition to {next:?}"
        );
        if self.state != next {
            tracing::debug!(from = ?self.state, to = ?next, seq = self.state_seq + 1, "state transition");
            self.state = next;
            self.state_seq += 1;
        }
    }
}
