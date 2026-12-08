---
name: benchmark-checklist
description: "Audit any performance number across seven checks before you report or act on it. Inspect the limiter, production tuning, physical limits, error counts, repeat stability, end-to-end share, and verified work execution. Run /benchmark-checklist directly, or invoke this skill from perf-forensics or verify."
disable-model-invocation: true
---

# Benchmark checklist

Before you trust, report, or act on any performance number, complete this audit. Apply this audit to speedups, regressions, throughput, latency, benchmark scripts, and option comparisons.

Run `/benchmark-checklist` directly, or invoke this skill from `perf-forensics` or `verify`.

## Apply the quick ballpark exception

If the user asks for only a quick ballpark, record one timed run. Complete check 4 and check 7 on that run. Label the reported number as one run. If that run looks wrong, run the full checklist. Never use a ballpark to pick between competing options.

## Set up before you measure

Before you record any timed run, complete these setup steps:

- Write down the exact claim in the words you expect to ship.
- Name the decision, the result that changes that decision, and the noise floor.
- Inspect the benchmark script to see what the script times, counts, and excludes.
- Compare machine load from `uptime` against the core count.
- When the machine is busy, identify and stop background load if you can. If you cannot stop background load, interleave baseline and candidate runs. Note that background load in the report.

When you freeze a benchmark script for `perf-forensics`, vet the script with this checklist first. Make the frozen script print error counts and work counts so every run verifies check 4 and check 7.

## Run the seven checks

Answer every check from real runs, never from code guesses:

1. **Limiter.** Profile in a separate unreported run because profilers slow the work. Identify whether CPU, disk, network, syscalls, or a saturated load generator is the limiter. Map that limiter to the exact resource or source path. If a change does not move the number, find the limiter before you discard the change.

2. **Production tuning.** Run every side with release builds, production flags, batching, realistic caches, connection pools, and identical software versions and datasets. Never compare untuned defaults against tuned code. When the limiter is a setting such as a debug build or missing index, tune that side and measure again. If you cannot tune a side, do not pick a winner from that run. When the user chooses an option to adopt, a narrower claim about shipped code does not fix an untuned comparison. The user adopts the option, not today's settings.

3. **Physical limits.** Verify the math against bandwidth, core counts, and the runtime share of the changed component. If a number exceeds physical limits, investigate cache hits, no-ops, or bugs.

4. **Errors.** Count failed requests, non-success responses, timeouts, and retries. If the benchmark script omits error counts, add them before you trust the run. Verify that outputs match expected results. Do not treat a fast exit as a valid run.

5. **Repeatability.** Run at least 5 alternating pairs in `A, B, A, B` order. Report the median and the full range. If the gap does not exceed run-to-run noise, stop and report `no measurable difference`. When the call is close, run a rank-sum test or use the benchmark tool's built-in statistics.

6. **End-to-end relevance.** Alongside any microbenchmark, measure the full user-facing path under realistic data size and concurrency. State the microbenchmark's share of total latency.

7. **Work execution.** Verify that the timed code runs real work inside the measurement window. Confirm concrete outputs or side effects, such as requests served, rows written, or bytes read. Rule out unconsumed lazy iterators, unawaited promises, timeouts, and unused results that the compiler or JIT removes.

## Report the result

Include these five fields at the top of your report:

- **Verdict.** Lead with `faster`, `slower`, `no measurable difference`, or `inconclusive`.
- **Primary number.** Give the median and its exact unit. For a single ballpark run, give that measurement and its exact unit.
- **Run count.** State how many timed runs or alternating pairs you used.
- **Range.** Report the lowest and highest measurements across runs. For a single ballpark run, omit the range.
- **Limiter.** Name the resource or source path that bounded the separate profile run.

When a side runs untuned, or when you cannot verify the limiter, errors, or work execution, report `inconclusive`. Name the exact gap. For a microbenchmark, report its share of total latency.

Keep a PR body to one primary number. Put full runs, ranges, and limiter evidence in a linked artifact or notes file.
