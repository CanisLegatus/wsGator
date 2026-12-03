# wsGator product roadmap

**Product promise:** turn an authorized WebSocket check into a reproducible,
reviewable result. A developer should be able to run the local demo, compare
two reports and explain a regression without reading raw JSON.

See the [coverage matrix](docs/test-coverage-matrix.md) for existing client
behaviors, workload shapes, assertions, and the next gaps worth closing.

## 0.5: make reports useful outside the terminal

- Policy as code: versionable thresholds for errors, connections and heartbeat
  latency. An unsuitable baseline or malformed input must never silently pass.
- Report portability: stable JSON schema, Prometheus text export and no
  destination strings or ad-hoc labels in exported metrics.
- Release gate: Linux, macOS and Windows checks; the documented Linux quick
  start must go from a clean checkout to a local result and a CI verdict.

## 0.6: build a report workbench

- Implemented for the prerelease: offline terminal inspector, compact layout,
  raw baseline comparison and CI-ready Markdown summaries.
- A read-only local catalog and terminal picker now connect saved runs to
  the inspector. Next: a local report library with search, retention and
  recovery from partial writes, without silently deleting reports.
- Release gate: inspect a clean run, a refused connection and a degraded
  baseline in a real terminal and in screen-buffer tests. No network activity
  while inspecting a report. Include real visual documentation.

## 0.7: verify application behavior in a controlled environment

- Implemented for the prerelease: a packaged, loopback-only reference fixture
  for heartbeat, subscription acknowledgement and the expected event. A
  separate dummy-authentication fixture is a follow-up.
- Distinguish application response time from WebSocket heartbeat latency.
  Track sample counts, mismatches and timeouts in separate report fields.
- Include a complete deterministic sample project, strict per-check time
  bounds and a clear cancellation path. Keep transport extensions out of the
  release until this one path is reliable.

## 0.8: field diagnostics and safe packaging

- A one-connection probe of an authorized TLS WebSocket endpoint. It reports
  DNS/TCP/TLS/Upgrade/Pong failures discretely, without becoming a load runner.
- One restricted Containerfile tested with Docker and Podman, suitable for
  offline reports or one explicitly authorized diagnostic probe.
- Recovery evidence from already measured windows. Missing data is not
  successful data, and the analyzer cannot create or send traffic.

## 0.9: make the workflow easy to install and navigate

- Tested diagnostic downloads and checksums for Windows, Linux and macOS.
- Choose baseline and current directly in the terminal archive; no repeated
  path typing and no network traffic from the archive or inspector.

## 0.13: compare a series of saved runs

- Summarize a sequence against its first run. Report the worst
  p95 and find the first regression even if the final run recovered.
- Keep missing measurements and incomparable settings visible; a requested
  gate must not silently pass when it cannot compare the full sequence.

## Beyond WebSocket

- SSE now has an offline capture reader with aggregate-only output. Live
  clients and replay are outside this scope. Saved raw gRPC envelope streams
  also have offline aggregate counts and strict framing checks; neither tool
  needs a live server.
- Explore OpenTelemetry export for aggregate results; start with offline
  artifacts and avoid attaching sensitive endpoints or raw messages.
- Scale the number of reports that can be compared, not the breadth of targets
  a single run can reach. Unbounded amplification, distributed traffic,
  arbitrary scripting and reconnect storms are outside this roadmap.

## 0.14: validate the interactive workflow on Windows

- Use a real Windows ConPTY for the offline archive and inspector smoke test.
  Check screen content and navigation keys, not just process exit.
- Keep ordinary CLI tests and the existing Linux pseudo-terminal tests; this
  gate measures a different part of platform compatibility.

## 0.15: share offline comparisons

- Export a standalone HTML comparison for sharing and printing, with no
  external resources and no copied identifiers, message bodies or secrets.
- Keep the machine-readable JSON and CLI threshold behavior independent of the
  document view.

## Prepare the CLI crate for crates.io

- Publish as an installable command-line application, not as a promise of a
  stable Rust library API. Document `cargo install wsgator --locked` as the
  registry install command only after the first successful upload.
- Shipped: make the crate README stand alone: use working links for screenshots and
  include the license and representative fixtures that packaged tests need.
  Keep generated builds and unrelated repository files out of the crate.
- CI preflight: verify the final file list with `cargo package --list`; build the extracted
  package, test it on the declared minimum Rust version, and run the offline
  quick start from a clean local install of that package.
- Before the first upload, run `cargo publish --dry-run --locked`. Check the
  crate name and registry ownership before the first upload. Keep the upload
  itself a separate, explicit release decision; never put credentials in the
  repository.

## 0.17: make offline trend gates visible in CI

- Ship JUnit XML with the same checks and exit codes as text and JSON.
- Document pass and fail examples and upload the report even on gate failure.

## Future roadmap · after v0.17.0

[![Future roadmap: test functionality first; regression automation follows](docs/assets/future-roadmap.svg)](docs/future-roadmap.md)

**Next priority: improve the tests themselves.** First build saved, repeatable
scenarios with a real run on the bundled fixture and a report per phase.
Then extend profile coverage and verify that the reported measurements are
trustworthy. Automating analysis of saved results in CI comes after that,
not instead of it. Protocol expansion is a later decision.

For flat, ramp, step, peak/recovery, soak and nonlinear shapes, see the
[workload-profile plan](docs/future-roadmap.md#workload-profile-plan).

See the [detailed future roadmap](docs/future-roadmap.md) for prerequisites,
acceptance criteria and explicit non-goals. Everything in that document is
proposed; the latest shipped baseline is v0.17.0.

## Definition of done

Every release has a version, GitHub release notes, a working install/demo,
updated README and interface visuals where relevant, and a visible test record.
Record platforms and cases not tested. Ship a prerelease instead of claiming
stable status before the release gate passes.
