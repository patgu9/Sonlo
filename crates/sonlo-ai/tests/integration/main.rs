//! L1 Integration Test Suite for `sonlo-ai`.
//!
//! Uses in-process loopback Mock WebSocket servers (`tokio-tungstenite`) to verify:
//! - Minimal `setup` contract, endpointing modes, `1007` automatic downgrade, and `P0-B` parsing
//! - Entry-level stale turn invalidation (`TR20` Step 1)
//! - Heartbeat Ping/Pong half-open detection (`TR10`/`P0-6`) and `goAway` single-candidate policy (`TR6`/`TR22`)
//! - Per-modality `LiveUsageMetadata` tracking and deduplication (`TR1`/`P0-3`)
//! - Provider-scoped credential isolation and WebSocket authentication headers

mod common;
mod handshake_and_protocol;
mod heartbeat_and_standby;
mod provider_credentials;
mod streaming_and_invalidation;
mod usage_accounting;
