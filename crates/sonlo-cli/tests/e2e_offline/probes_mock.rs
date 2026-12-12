use std::process::Command;

use crate::common::{run_cli_json, run_cli_raw, TempDirGuard};

/// [TC-CLI-001] [P0-1]
#[test]
fn cli_p0_1_mock_local_verifies_both_endpointing_modes() {
    let report = run_cli_json(&["p0-1", "--mock-local", "--target-lang", "en"]);
    assert_eq!(report["probe"], "P0-1");
    assert_eq!(report["passed"], true);
    assert_eq!(report["modes"].as_array().unwrap().len(), 2);
}

/// [TC-CLI-025] Both pipelines retain the P0-1 endpointing comparison.
#[test]
fn cli_p0_1_pipeline_selection_reports_model_and_both_modes() {
    let tmp = TempDirGuard::new("p01_pipeline");
    let file = tmp.join(".env");
    std::fs::write(&file, "").expect("empty dotenv");
    for (flags, name, model) in [
        (&[][..], "live-prompt", "models/gemini-4-live"),
        (
            &["--pipeline", "live-prompt"][..],
            "live-prompt",
            "models/gemini-4-live",
        ),
        (
            &["--pipeline", "live-translate"][..],
            "live-translate",
            "models/gemini-4-live-translate",
        ),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_sonlo-cli"))
            .args(["p0-1", "--mock-local", "--env-file"])
            .arg(&file)
            .args(flags)
            .env_remove("SONLO_AI_MODEL")
            .env_remove("SONLO_AI_PIPELINE")
            .output()
            .expect("probe");
        assert!(out.status.success());
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).expect("report");
        assert_eq!(report["pipeline"], name);
        assert_eq!(report["model"], model);
        assert_eq!(report["modes"][0]["mode"], "ManualActivity");
        assert_eq!(report["modes"][1]["mode"], "AutomaticWithStreamEnd");
        assert_eq!(report["passed"], true);
    }
}

fn prompt_probe_command(file: &std::path::Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_sonlo-cli"));
    cmd.args([
        "p0-1",
        "--provider",
        "custom",
        "--pipeline",
        "live-prompt",
        "--model",
        "custom-model",
        "--env-file",
    ])
    .arg(file)
    .env("SONLO_CUSTOM_API_KEY", "mock")
    .env_remove("SONLO_AI_SYSTEM_PROMPT")
    .env_remove("SONLO_AI_TERMS_PROMPT");
    cmd
}

async fn check_probe_prompt(mut cmd: Command, expected: &str) -> serde_json::Value {
    use futures_util::{SinkExt, StreamExt};
    use serde_json::{json, Value};
    use tokio_tungstenite::tungstenite::Message;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let url = format!("ws://{}/ws", listener.local_addr().expect("address"));
    cmd.env("SONLO_AI_ENDPOINT_URL", &url);
    let child = tokio::task::spawn_blocking(move || cmd.output().expect("run probe"));
    let peer = async {
        let mut captured = Vec::new();
        for _ in 0..2 {
            let (stream, _) = listener.accept().await.expect("connect");
            let mut ws = tokio_tungstenite::accept_async(stream)
                .await
                .expect("upgrade");
            let first = ws.next().await.expect("setup").expect("frame");
            let payload: Value =
                serde_json::from_str(first.to_text().expect("text")).expect("json");
            captured.push(payload);
            ws.send(Message::Text(
                json!({"setupComplete":{}}).to_string().into(),
            ))
            .await
            .expect("ready");
            while let Some(Ok(Message::Text(text))) = ws.next().await {
                let msg: Value = serde_json::from_str(&text).expect("input");
                let ri = &msg["realtimeInput"];
                if ri.get("activityEnd").is_some() || ri.get("audioStreamEnd").is_some() {
                    ws.send(Message::Text(
                        json!({"serverContent":{"turnComplete":true}})
                            .to_string()
                            .into(),
                    ))
                    .await
                    .expect("finish");
                    break;
                }
            }
        }
        captured
    };
    let setups = tokio::time::timeout(std::time::Duration::from_secs(12), peer)
        .await
        .expect("probe deadline");
    let output = child.await.expect("probe task");
    assert!(output.status.success());
    for payload in setups {
        let setup = &payload["setup"];
        assert_eq!(setup["systemInstruction"]["parts"][0]["text"], expected);
        assert_eq!(setup["model"], "custom-model");
    }
    let report: Value = serde_json::from_slice(&output.stdout).expect("report");
    assert_eq!(report["model"], "custom-model");
    assert!(!report.to_string().contains(expected));
    for mode in report["modes"].as_array().expect("modes") {
        assert_eq!(mode["uplink_pcm_ms"], 600);
    }
    report
}

/// [TC-CLI-026] Check shared CLI prompt precedence on the wire without exposing text in reports.
#[tokio::test]
async fn cli_pipeline_prompt_flags_override_env_and_dotenv_on_wire() {
    let tmp = TempDirGuard::new("pipeline_prompt");
    let file = tmp.join(".env");
    std::fs::write(&file, "SONLO_AI_SYSTEM_PROMPT=file-text\n").expect("prompt file");
    for (env, flag, expected) in [
        (None, None, "file-text"),
        (Some("env-text"), None, "env-text"),
        (Some("env-text"), Some("flag-text"), "flag-text"),
    ] {
        let mut cmd = prompt_probe_command(&file);
        if let Some(text) = env {
            cmd.env("SONLO_AI_SYSTEM_PROMPT", text);
        }
        if let Some(text) = flag {
            cmd.args(["--system-prompt", text]);
        }
        check_probe_prompt(cmd, expected).await;
    }
}

/// [TC-CLI-027] Both endpointing modes use flag, environment, then file terminology.
#[tokio::test]
async fn cli_live_prompt_terms_follow_precedence_without_report_leaks() {
    let tmp = TempDirGuard::new("pipeline_terms");
    let file = tmp.join(".env");
    std::fs::write(
        &file,
        "SONLO_AI_SYSTEM_PROMPT=private-template {{to}} / {{terms_prompt}}\nSONLO_AI_TERMS_PROMPT=file-terms\n",
    ).expect("prompt file");
    for (env, flag, expected) in [
        (None, None, "file-terms"),
        (Some("env-terms"), None, "env-terms"),
        (Some("env-terms"), Some("cli-terms"), "cli-terms"),
    ] {
        let mut cmd = prompt_probe_command(&file);
        if let Some(text) = env {
            cmd.env("SONLO_AI_TERMS_PROMPT", text);
        }
        if let Some(text) = flag {
            cmd.args(["--terms-prompt", text]);
        }
        let rendered = format!("private-template English (en) / {expected}");
        let report = check_probe_prompt(cmd, &rendered).await.to_string();
        for secret in ["private-template", "file-terms", "env-terms", "cli-terms"] {
            assert!(!report.contains(secret));
        }
    }
}

/// [TC-CLI-002] [P0-2]
#[test]
fn cli_p0_2_mock_local_verifies_reconnect_and_fault_injections() {
    let report = run_cli_json(&["p0-2", "--mock-local"]);
    assert_eq!(report["probe"], "P0-2");
    assert_eq!(report["passed"], true);
    assert!(report["swaps_observed"].as_u64().unwrap() >= 1);
}

/// [TC-CLI-003] [P0-3]
#[test]
fn cli_p0_3_mock_local_verifies_seven_billing_groups() {
    let report = run_cli_json(&["p0-3", "--mock-local"]);
    assert_eq!(report["probe"], "P0-3");
    assert_eq!(report["passed"], true);
    assert_eq!(report["groups"].as_array().unwrap().len(), 7);
}

/// [TC-CLI-004] [P0-5]
#[test]
fn cli_p0_5_synthetic_suite_passes_all_cases() {
    let report = run_cli_json(&["p0-5", "--synthetic"]);
    assert_eq!(report["probe"], "P0-5");
    assert_eq!(report["passed"], true);
    assert!(report["cases"].as_array().unwrap().len() >= 6);
}

/// [TC-CLI-005] [P0-6]
#[test]
fn cli_p0_6_mock_local_verifies_half_open_and_safety_silence() {
    let report = run_cli_json(&["p0-6", "--mock-local"]);
    assert_eq!(report["probe"], "P0-6");
    assert_eq!(report["passed"], true);
    assert_eq!(report["half_open_detected"], true);
    assert_eq!(report["concurrent_lock_zero_leak"], true);
}

/// [TC-CLI-006] [F1-AC1] [TR24]
#[test]
fn cli_devices_reports_manifest_and_qualified_mics() {
    let report = run_cli_json(&["devices"]);
    assert_eq!(
        report["manifest"]["plugin_bundle_id"],
        "dev.sonlo.virtualmic.driver"
    );
    assert_eq!(report["manifest"]["duplex_fallback_allowed"], false);
}

/// [TC-CLI-019] [Output Route]
#[test]
fn cli_devices_reports_output_route_and_vpio_recommendation() {
    let report = run_cli_json(&["devices"]);
    let output = report
        .get("default_output_device")
        .expect("default output device field");
    let speaker_route = if output.is_null() {
        false
    } else {
        assert!(output["uid"].is_string());
        assert!(output["name"].is_string());
        match output["route_kind"].as_str() {
            Some("built_in_speaker" | "external_speaker") => true,
            Some("headphones" | "virtual" | "unknown") => false,
            route => panic!("unexpected output route: {route:?}"),
        }
    };

    assert_eq!(report["speaker_output_detected"], speaker_route);
    assert_eq!(
        report["vpio_aec_recommended"],
        cfg!(target_os = "macos") && speaker_route
    );
}

/// [TC-CLI-007] [P0-4] [TR24]
#[test]
fn cli_p0_4_inspect_only_outputs_structured_driver_report() {
    let report = run_cli_json(&["p0-4", "--inspect-only"]);
    assert_eq!(report["probe"], "P0-4");
    assert!(report["inspection"]["visible_mic_uid"].is_string());
    assert!(report["inspection"]["hidden_writer_uid"].is_string());
    assert!(report["inspection"]["tr24_isolation_passed"].is_boolean());
}

/// [TC-CLI-008] [F2-AC1] [Multi-Provider]
#[test]
fn cli_providers_reports_isolated_status_without_secret_leaks_and_rejects_unknown_provider() {
    let tmp = TempDirGuard::new("providers_env");
    let tmp_env = tmp.join("test.env");
    std::fs::write(
        &tmp_env,
        "SONLO_AI_PROVIDER=gemini\nGEMINI_API_KEY=secret-gemini-never-print\nMICROSOFT_API_KEY=secret-ms-never-print\nMICROSOFT_REGION=japaneast\n",
    )
    .expect("write temp .env");

    let bin = env!("CARGO_BIN_EXE_sonlo-cli");
    let out = Command::new(bin)
        .args(["providers", "--env-file", tmp_env.to_str().unwrap()])
        .env_remove("SONLO_AI_PROVIDER")
        .env_remove("SONLO_GEMINI_API_KEY")
        .env_remove("GEMINI_API_KEY")
        .env_remove("GOOGLE_API_KEY")
        .env_remove("SONLO_MICROSOFT_API_KEY")
        .env_remove("MICROSOFT_API_KEY")
        .env_remove("AZURE_SPEECH_KEY")
        .env_remove("SONLO_OPENAI_API_KEY")
        .env_remove("OPENAI_API_KEY")
        .output()
        .expect("execute sonlo-cli providers");

    assert!(out.status.success());
    let stdout = String::from_utf8(out.stdout).expect("utf8 stdout");
    let stderr = String::from_utf8(out.stderr).expect("utf8 stderr");
    assert!(!stdout.contains("secret-gemini-never-print"));
    assert!(!stdout.contains("secret-ms-never-print"));
    assert!(!stderr.contains("secret-gemini-never-print"));
    assert!(!stderr.contains("secret-ms-never-print"));

    let report: serde_json::Value = serde_json::from_str(&stdout).expect("valid JSON");
    assert_eq!(report["active_provider"], "gemini");
    assert_eq!(report["dotenv_exists"], true);
    let providers = report["providers"].as_array().expect("providers array");
    let gemini = providers
        .iter()
        .find(|p| p["provider"] == "gemini")
        .unwrap();
    let microsoft = providers
        .iter()
        .find(|p| p["provider"] == "microsoft")
        .unwrap();
    let openai = providers
        .iter()
        .find(|p| p["provider"] == "openai")
        .unwrap();

    assert_eq!(gemini["configured"], true);
    assert!(gemini["source"]
        .as_str()
        .unwrap()
        .contains("GEMINI_API_KEY"));
    assert_eq!(microsoft["configured"], true);
    assert_eq!(microsoft["region_configured"], true);
    assert!(microsoft["source"]
        .as_str()
        .unwrap()
        .contains("MICROSOFT_API_KEY"));
    assert_eq!(openai["configured"], false);

    // Invalid --provider flag fails cleanly with non-zero exit code
    let bad = run_cli_raw(&["p0-1", "--mock-local", "--provider", "unknown-vendor"]);
    assert!(!bad.status.success());
}

/// [TC-CLI-017] [Security] [Multi-Provider]
#[test]
fn cli_non_gemini_provider_refuses_default_google_endpoint_and_cleartext_ws() {
    let tmp = TempDirGuard::new("provider_endpoint_guard");
    let tmp_env = tmp.join("openai.env");
    std::fs::write(&tmp_env, "OPENAI_API_KEY=sk-test-never-send-to-google\n")
        .expect("write temp .env");

    let bin = env!("CARGO_BIN_EXE_sonlo-cli");
    // 1. Non-Gemini provider without explicit endpoint URL must fail fast (never default to Google).
    let out = Command::new(bin)
        .args([
            "ptt",
            "--provider",
            "openai",
            "--env-file",
            tmp_env.to_str().unwrap(),
        ])
        .env_remove("SONLO_AI_ENDPOINT_URL")
        .output()
        .expect("execute sonlo-cli ptt openai without endpoint");
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("refusing to default provider 'openai'"),
        "unexpected stderr: {stderr}"
    );
    assert!(!stderr.contains("sk-test-never-send-to-google"));

    // 2. Non-loopback cleartext ws:// endpoint must be rejected.
    let out_ws = Command::new(bin)
        .args([
            "ptt",
            "--provider",
            "openai",
            "--env-file",
            tmp_env.to_str().unwrap(),
            "--endpoint-url",
            "ws://attacker.example/realtime",
        ])
        .output()
        .expect("execute sonlo-cli ptt with cleartext ws://");
    assert!(!out_ws.status.success());
    let stderr_ws = String::from_utf8_lossy(&out_ws.stderr);
    assert!(
        stderr_ws.contains("refusing cleartext"),
        "unexpected stderr: {stderr_ws}"
    );
}
