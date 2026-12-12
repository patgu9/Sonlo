//! L1 Integration Test Suite for `sonlo-ai`.
//!
//! In-process WebSocket servers (`tokio-tungstenite`) exercise the following behavior.
//! - Minimal `setup`, endpointing modes, fallback on close code 1007, and transcription parsing
//! - Filtering stale events and outbound audio after turn invalidation
//! - Ping/Pong detection of half-open connections and single-standby handling of `goAway`
//! - Per-modality `LiveUsageMetadata` tracking and deduplication
//! - Provider-scoped credential isolation and WebSocket authentication headers

mod common;
mod handshake_and_protocol;
mod heartbeat_and_standby;
mod provider_credentials;
mod streaming_and_invalidation;
mod usage_accounting;
