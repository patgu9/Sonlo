# Offline Core ML process probe

Run from the repository root on macOS 14 or later with Swift 5.9 or later.
The package has no external dependencies. The integration test drains stdout
and enforces a 60-second deadline with Foundation and Darwin. It kills and
waits for the subprocess on timeout. No external timeout utility is needed.

```sh
# Unit and fault tests only
swift test --package-path scripts/local-inference -Xswiftc -warnings-as-errors --skip test_bench_transfer_reportsPairedRecovery
# Includes the transfer integration test
swift test --package-path scripts/local-inference
swift build -c release --package-path scripts/local-inference -Xswiftc -warnings-as-errors
cd scripts/local-inference
.build/release/LocalInference bench --transport-only > .build/transfer.json
# Set MODEL to the local .mlmodelc directory before running this command.
.build/release/LocalInference bench --model "$MODEL" > .build/model.json
```

Each invocation writes one JSON document. Check exit status and `errors` before
using any results. Failure returns nonzero and only an error code. No model
search, audio capture, or network access is required. The input is a fixed
120000-sample sine wave in native Float32, identified by SHA-256. CPU-only
Core ML must accept `waveform` [1,120000] and produce contiguous `logits`
[1,374,392], both Float32. Every response must be finite and match the full
output digest across calls, reloads, restarts and both sides.

## Reading the trials

The supervisor starts six pairs in AB, BA, AB, BA, AB, BA order. A runs the
engine in a fresh disposable host. B runs it in a child of a fresh host.
The pipes use a one-byte operation, big-endian UInt32 sequence and length,
and at most 586432 bytes of payload. A request has one deadline across
write and reply. Each subprocess monitors its parent for exit.

- `launchToFirstMs` runs from before host spawn to the first validated digest
  at the supervisor. It includes setup, the initial resource snapshot, model
  load, worker startup for B, and first prediction. OS caches can persist.
- `loadMs` and `firstMs` isolate the load and first call. Two further
  `warmupMs` calls precede ten sequential `warmMs` calls. Call time includes
  array conversion and result copying, plus pipe round trip for B. Validation,
  hashing and resource queries are outside those call timers.
- `engineMs` measures only Core ML prediction in the executing process, in
  first, two warmup, then ten timed call order. Compare corresponding samples.
  `summaryMs` pools each side separately using nearest rank, ceil(p × n).
  With 60 timed calls per side p99 is the maximum. Six start or recovery
  observations provide little evidence about tail latency.
- Each snapshot records current RSS in bytes and cumulative user plus system
  CPU milliseconds for the host and, on B, its worker. Compare the same PID
  across `before` (before load), `loaded` (after first), `beforeSampling` and
  `afterSampling` (ten calls including validation between samples),
  `beforeIdle` and `afterIdle` (one second). The latter also serves as
  `beforeUnload`. `released` follows unload immediately. These snapshots
  include measurement overhead. Immediate RSS cannot establish peak use,
  leaks or eventual reclamation. Caches can retain pages and summed RSS
  can double-count shared pages.
- `reloadMs` covers reload through validated output. Each trial then injects
  one SIGKILL into the loaded, idle engine process and confirms termination.
  A loses its host. B retains the host and replaces only its worker.
  The supervisor starts `recoveryMs` after confirmed reap (on B, after
  receiving the host report). It sends the same precomputed input to the
  replacement A host or surviving B host and stops after checking the full
  result for length, finite values and matching SHA-256. Both windows include
  replacement startup, load, prediction and supervisor pipe traffic. B also
  includes forwarding to its new worker. Neither window includes waveform
  generation, snapshots, PID reporting or shutdown.
  This measures process isolation at rest. It does not test in-flight recovery.
- `transfer-only` echoes 480000 bytes padded to 586432 bytes, with the same
  schedule. Load and unload are empty operations and engine samples are empty.
  Use this mode only to measure transfer and copying. It provides no inference
  measurements. Synthetic input cannot establish speech quality or app latency.

## Comparing runs

`pairedBMinusAMs` subtracts A from B within each pair, regardless of order.
Arrays match calls by position. Positive values mean B took longer. Keep the
raw trials for context. `timestampUTC` marks report creation. `loadBefore` and
`loadAfter` record 1, 5 and 15 minute system load averages around the schedule
(empty if unavailable). They cannot isolate competing work during a trial.

`localGit` describes the checkout at the build source path when the probe runs.
Git status includes untracked files and ignores submodules. Missing information
is marked unknown. This does not prove which source produced the binary.
`executableSHA256` identifies readable executable bytes. Only real model mode
includes `modelSHA256`. It hashes a depth-first traversal in UTF-8 filename
order, appending each relative path, NUL and lowercase SHA-256 hex of the
streamed file contents. Symlinks and special files fail closed. Absolute paths,
weights and Git filenames are omitted. Fingerprinting precedes all trials and
can warm filesystem caches. Keep the model unchanged throughout a run.
