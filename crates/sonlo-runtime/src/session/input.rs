use super::{
    capture_health, discard_input, flush_turn_to_output, input_format, pcm16_to_f32,
    qualify_input_devices, read_pcm16_wav, select_qualified_physical_mic, Actor, ActorInput,
    AecConfig, Capture, DeviceSource, Duration, InputBinding, MicInput, MicSelector, Output,
    PlaybackEnd, PreconnectReady, RuntimeError, SessionConfig, SessionEvent, SessionInputSource,
    SessionTranslator, StreamingMonoResampler, TransportState,
};

pub(super) async fn open_mic<D: DeviceSource>(
    devices: &D,
    selected: &sonlo_audio::devices::AudioDeviceInfo,
    follow_default: bool,
    manifest: &sonlo_core::types::DeviceManifest,
    config: AecConfig,
) -> Result<MicInput<ActorInput<D::Input>>, RuntimeError> {
    let mic = if D::SYSTEM_CAPTURE {
        let (opened, owner) = capture_health::start(
            selected.uid.clone(),
            follow_default,
            manifest.clone(),
            config,
        )
        .await?;
        ActorInput::system(opened, owner)
    } else {
        let (cap, cons) = devices.open_input(selected, follow_default, config)?;
        MicInput::new(ActorInput::Device(cap), cons)
    };
    if mic
        .source
        .as_ref()
        .is_none_or(|cap| cap.telemetry().device_uid != selected.uid)
        || mic.failed()
    {
        return Err(RuntimeError::Audio("input changed during startup".into()));
    }
    Ok(mic)
}

pub(super) struct PreparedInput<I> {
    pub(super) binding: InputBinding,
    pub(super) mic_capture: Option<MicInput<ActorInput<I>>>,
    pub(super) scripted_wavs_16k: Vec<Vec<f32>>,
    pub(super) effective_aec_config: AecConfig,
    pub(super) input_source_label: String,
}
pub(super) async fn prepare<D: DeviceSource>(
    config: &SessionConfig,
    devices: &D,
    qualified: &sonlo_audio::devices::QualifiedDevices,
    manifest: &sonlo_core::types::DeviceManifest,
    #[cfg(test)] fixture: &mut Option<super::capture_health_tests::Fixture>,
) -> Result<PreparedInput<D::Input>, RuntimeError> {
    let mut binding = InputBinding::Scripted;
    // Opening Bluetooth hands-free input can change the output sample rate.
    // Let the profile settle before the monitor queries the output configuration.
    let mut scripted_wavs_16k = Vec::<Vec<f32>>::new();
    let mut mic_capture = None;

    let mut effective_aec_config = config.aec_config;

    let input_source_label = match &config.input_source {
        SessionInputSource::WavPlaylist(paths) => {
            scripted_wavs_16k.reserve(paths.len());
            for wav_path in paths {
                let (sr, pcm16) = read_pcm16_wav(wav_path)?;
                let f32_samples = pcm16_to_f32(&pcm16);
                let resampled = if sr == 16_000 {
                    f32_samples
                } else {
                    let mut rs = StreamingMonoResampler::new(sr, 16_000);
                    let mut out = rs.push(&f32_samples);
                    out.extend(rs.flush());
                    out
                };
                scripted_wavs_16k.push(resampled);
            }
            if paths.len() == 1 {
                format!("WAV file ({})", paths[0].display())
            } else {
                format!("WAV playlist ({} files)", paths.len())
            }
        }
        SessionInputSource::PhysicalMic {
            selector,
            aec_config,
        } => {
            effective_aec_config = *aec_config;
            let open = async {
                let follow_default = matches!(selector, None | Some(MicSelector::SystemDefault));
                let selected = select_qualified_physical_mic(
                    qualified,
                    Some(selector.as_ref().unwrap_or(&MicSelector::SystemDefault)),
                )
                .map_err(|error| {
                    if follow_default {
                        RuntimeError::Audio(error.to_string())
                    } else {
                        RuntimeError::Core(error)
                    }
                })?;
                binding = if follow_default {
                    InputBinding::Default
                } else {
                    InputBinding::Fixed(selected.uid.clone())
                };
                let selected = binding
                    .resolve(qualified)
                    .ok()
                    .flatten()
                    .ok_or_else(|| RuntimeError::Audio("input unavailable".into()))?;
                open_mic(devices, selected, follow_default, manifest, *aec_config).await
            };
            #[cfg(test)]
            let mic = if let Some(f) = fixture {
                ActorInput::system(
                    f.initial.take().expect("initial mic"),
                    capture_health::Owner::new(f.requests.clone(), None),
                )
            } else {
                open.await?
            };
            #[cfg(not(test))]
            let mic = open.await?;
            let telemetry = mic.source.as_ref().expect("opened").telemetry();
            if telemetry.bluetooth_mic_warning {
                tokio::time::sleep(Duration::from_millis(180)).await;
            }
            let sample_rate = telemetry.sample_rate;
            let label = format!(
                "{} ({sample_rate} Hz -> 16 kHz rubato SincFixedIn, backend={})",
                telemetry.device_name,
                telemetry.active_backend.as_str(),
            );
            mic_capture = Some(mic);
            label
        }
        SessionInputSource::SyntheticMockVoice => "mock synthetic voice (16 kHz)".into(),
    };

    Ok(PreparedInput {
        binding,
        mic_capture,
        scripted_wavs_16k,
        effective_aec_config,
        input_source_label,
    })
}
impl<T: SessionTranslator, F: FnMut(SessionEvent), I: Capture> Actor<T, F, I> {
    pub(super) fn refresh_input(
        &mut self,
        held: bool,
        ready: Option<&PreconnectReady<T>>,
        playback: Option<&impl Output>,
        accumulate_conn_usage: &mut impl FnMut(&T),
    ) -> Option<bool> {
        let changed = match self
            .mic_capture
            .as_mut()
            .map(|mic| mic.refresh(held))
            .transpose()
        {
            Ok(value) => value.unwrap_or(false),
            Err(error) => {
                if let Some(ready) = ready {
                    ready.client.close_connection(ready.conn_gen);
                }
                // An unplug can reach the format probe before the next device observation.
                if self.system_capture {
                    let inputs = sonlo_audio::devices::enumerate_cpal_input_devices();
                    let qualified = qualify_input_devices(&inputs, &self.manifest);
                    let current = self
                        .mic_capture
                        .as_ref()
                        .and_then(|mic| mic.source.as_ref());
                    if self
                        .binding
                        .resolve(&qualified)
                        .ok()
                        .flatten()
                        .is_none_or(|target| {
                            current.is_some_and(|cap| cap.telemetry().device_uid != target.uid)
                        })
                    {
                        self.input_lost = true;
                        return None;
                    }
                }
                self.audio_error = Some(error);
                return None;
            }
        };
        if changed {
            let output_pipeline = playback?;
            if self.sm.state() == TransportState::PassthroughLive {
                output_pipeline.flush_barge_in();
            }
            discard_input(
                &mut self.preroll,
                &mut self.active_turn,
                &mut self.draining_turns,
                |mut turn| {
                    let turn_gen = turn.turn_gen;
                    flush_turn_to_output(
                        turn_gen,
                        PlaybackEnd::Cancel,
                        &mut self.timings,
                        self.window,
                        &mut self.playback_queue,
                        output_pipeline,
                        &mut self.on_event,
                    );
                    turn.cancel(accumulate_conn_usage);
                    input_format::discard_turn(
                        &mut self.sm,
                        turn_gen,
                        self.session_start.elapsed(),
                        &mut self.state_transitions,
                        &mut self.on_event,
                    );
                },
            );
        }
        Some(changed)
    }
}
