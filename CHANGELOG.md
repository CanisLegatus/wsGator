# Changelog

## 0.21.1

- Describe WebSocket load and stress testing first in the Cargo package and repository READMEs. Add an installation command and a local load-test example.

## 0.21.0

- Build and preview phased WebSocket scenarios with changing traffic modes.
- Inspect, check and export the selected run from Tools.

## 0.20.0

- Launch directly into the control deck. Retire Workbench and Bench, including WAV mode and benchmark plan replay.

- Open all diagnostic and reporting tools from tab 4 in the full control deck.
  Browse and Inspect share the terminal, session history and load controls.
- Pick local inputs, compare reports, and export results to new files.
  Configure automatic JSON output or disable future profile writes for a session.
- Exercise the integrated workflow in one PTY and check CLI option coverage.

## 0.19.0

- A common Workbench starts from the terminal in both the diagnostic and source builds.
- Run all nine local profiles, browse for WAV files or saved plans, watch live bass/target/actual graphs, stop a run, and replay or export from Sessions.
- Eleven diagnostic operations run in the same terminal interface. The full source build can open the existing native control deck from the Workbench.
- Add PTY and Windows ConPTY smoke tests. Preserve headless commands and the diagnostic package's external-load restriction.

## 0.18.0

- Built-in loopback benchmark profiles: flat, ramps and steps in both directions, peak recovery, wave, log, exp, soak and an intentional reconnect.
- Bass-only WAV mode with a live terminal chart, local playback via ffplay, reusable JSON rate plans and an original demo WAV in diagnostic archives.
- Report planned load not reached separately from transport errors, and tighten baseline compatibility using recorded settings.
- Break flat connection admission into cancellation-responsive batches.

## 0.17.0

- Export existing offline trend gates as JUnit XML with `wsgator trend --junit`.
- Report run health, baseline comparability, and p95 latency in CI with no
  copied input strings. Keep the text and JSON verdicts unchanged.

## 0.16.0

- Package the CLI with a standalone README, license and synthetic data needed
  by its integration tests.
- Require a Cargo-package preflight that checks the archive and installs the
  diagnostic CLI in a clean directory without a registry upload.

## 0.15.0

- Share a sequence of report aggregates as standalone HTML with
  `wsgator trend --html`, including the marked baseline and explicit
  unavailable comparisons. Open or print it without a web service.
- HTML omits destination URLs and other input strings by design. Text and JSON
  remain the CI gate formats.

## 0.14.0

- Add a real Windows ConPTY release gate for the offline archive and inspector:
  open a saved report, compare it with a baseline, switch tabs and quit by key.
- Document the difference between Windows CLI support and interactive terminal
  requirements.

## 0.13.0

- Compare ordered local reports with `wsgator trend`, including the earliest
  p95 regression beyond a threshold and the highest comparable result.
- Distinguish missing measurements and incompatible configurations from a
  clean result. The optional CI gate fails rather than treating them as passes.
- Document the preflight required before a first CLI crate publication.

## 0.12.0

- Check framing in saved raw gRPC envelope streams with `wsgator grpc`.
- See complete message totals, compression flags and stored body size; catch
  truncation, invalid flags or an unexpected count without exposing payloads.

## 0.11.0

- Inspect saved Server-Sent Events captures offline with `wsgator sse`.
  Reports contain aggregates only, with complete events and unfinished
  blocks distinguished. No SSE client, network replay or reconnect logic.

## 0.10.0

- Apply one absolute threshold policy to reports in a local archive. Find
  healthy-looking runs that break a gate with `catalog --problems` or
  `browse --problems`, and see a separate policy verdict.
- `catalog --json` exposes a versioned offline archive index for scripts. It
  excludes endpoint data and absolute report paths.

## 0.9.1

- The local lab can deliberately produce a wrong subscription acknowledgement
  or wrong event. The human and JSON results identify the failed stage
  without printing protocol payloads.
- Retired the separate unmaintained PEM reader, bounded user-supplied CA
  files and updated the futures stack to drop an unmaintained dependency.
- Clarified in the README which workflow uses the network and how.

## 0.9.0

- Single-connection `probe` for explicitly authorized WebSocket endpoints;
  verified TLS and hostname, independent stage results, no redirects or retries.
- `lab` with its own local fixture verifies heartbeat, subscription and expected
  event. It reports application latency separately from heartbeat latency.
- `check`, `metrics`, `digest` and `recovery` work offline on saved data.
  Versionable CI gates catch a regression even when an absolute limit passes.
- `inspect`, `catalog` and `browse` support an offline workflow for reviewing,
  filtering and comparing saved runs. Includes compact terminal layouts,
  keyboard shortcuts and screenshots.
- Diagnostic downloads for Linux, macOS and Windows, with SHA-256 files; one
  Containerfile verified with Docker and Podman. The diagnostic builds omit
  the load command path.
- Updated affected dependencies and added a RustSec release gate. Release CI
  uses Rust 1.100.1 and separately tests the 1.88.0 minimum.
- WebSocket transport loads still use the existing single-machine engine
  and profiles; this release does not add amplification or distribution.

## 0.4.0

Persistent terminal control deck and local demo, headless WebSocket modes,
report schema v1, pacing, linear ramp and increasing step profiles.
