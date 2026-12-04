//! L3 Live AI Model Output Verification Suite (`sonlo-cli`).
//!
//! Strictly isolated from `e2e_offline`. Every test in this binary is marked `#[ignore]` because
//! it connects to real Live AI APIs and consumes API quota.
//!
//! Run manually when provider-scoped Gemini credentials (`GEMINI_API_KEY` / `.env`) are configured:
//! ```bash
//! cargo test -p sonlo-cli --test e2e_live -- --ignored --nocapture --test-threads=1
//! ```

#[path = "../common/mod.rs"]
mod common;
mod gemini_live_quality;
mod meeting_scenarios;
