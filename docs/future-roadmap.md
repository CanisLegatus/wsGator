# Future roadmap: after v0.17.0

![Two-track roadmap: A1 versioned regression gate, A2 repeatable CI, A3 actionable signals; B1 local scenario coverage and B2 measurement confidence; protocol expansion only after review.](assets/future-roadmap.svg)

[Product roadmap](../ROADMAP.md) · [Coverage matrix](test-coverage-matrix.md) · [Latest shipped baseline: v0.17.0](https://github.com/CanisLegatus/wsGator/releases/tag/v0.17.0)

**Status:** proposed, not implemented. The identifiers below mark sequencing,
not promised versions or dates. Prioritize A1 and A2. Track B can advance
independently in a controlled local lab, but protocol expansion is not a
prerequisite for shipping Track A.

## Starting point

v0.17.0 can inspect and gate saved WebSocket reports, compare a series against
a baseline, and export text, JSON, HTML, Prometheus metrics or JUnit (depending
on the command). The built-in lab and one-connection WSS probe are distinct
from the native workload engine. SSE and gRPC support are offline capture
inspection only. None of this ships an always-on monitor.

## Track A · Set up the regression gate once

### A1 · Versioned configuration and an explicit baseline · P0

- Define one checked-in configuration that references an existing gate policy,
  the expected report artifact, an explicit baseline and requested output
  formats. Reuse existing thresholds and comparison rules rather than
  introducing a second policy language. Include a version and reject unknown
  fields or unsupported versions.
- Require baseline promotion to be explicit and reviewable. Record the
  baseline's immutable artifact identifier, the revision it represents and the
  report schema. Never silently replace it with the newest successful run.
- Show three distinct outcomes: passed, a measured threshold failure, and
  unable to decide. Missing or malformed reports, incomplete measurements and
  incompatible settings must not produce a green CI check. Keep existing
  command exit contracts and document how the CI adapter maps them.

**Done when:** a synthetic acceptance set covers pass, fail, missing input,
malformed input and incompatible settings; rerunning identical inputs gives the
same verdict; promoting a baseline changes only a reviewed reference.

### A2 · Reusable CI job and useful artifacts · P0

- Publish a copyable GitHub Actions example first, based on reports already
  produced by the team's authorized test process. Keep collection and analysis
  separate: this job consumes stored artifacts and does not send traffic.
  Provide the equivalent GitLab example after the GitHub workflow is proven.
- Pin the diagnostic version. Verify that the current and baseline artifacts
  correspond to the expected revisions; flag missing, stale or incompatible
  inputs as a distinct outcome. Preserve the command's status after uploading
  artifacts.
- Save JUnit and a readable summary even when a measured gate fails; publish
  HTML for sharing and JSON only where its audience is appropriate. When input
  cannot be evaluated, show a status and reason instead of inventing a verdict.
  Do not include endpoint URLs, raw messages or secrets in shared summaries.

**Done when:** a fresh example repository can follow the README and show a green
check, a red regression with its report attached, and a clearly labeled missing
artifact. There is no manual re-entry of thresholds per run.

### A3 · Actionable signals and history · P1

- Surface four operator-facing states: healthy, confirmed regression, missing
  or stale evidence, and workflow error. Show the time of the last valid
  result and the baseline revision so that missing data cannot look healthy.
- Let the host CI or observability system own delivery. Notify once when the
  state changes, suppress repeated copies, and record recovery only after
  consecutive valid healthy results. Document who receives which alerts and
  how to silence or resume delivery.
- Make archive retention and export explicit; start with safe cleanup previews.
  Keep the local archive usable when one file is malformed or writing was
  interrupted. Consider offline OpenTelemetry export after the status contract
  is stable; require evidence of a real need before adding a long-running
  service.

**Done when:** a local replay of healthy → regression → repeated regression →
missing report → recovery yields one alert per meaningful transition, with a
link to the report and no misleading recovery. No external target is required
to test alert behavior.

## Track B · Broader test coverage, with evidence

### B1 · Representative application scenarios · P1

- Expand the coverage matrix along three separate axes: application behavior,
  workload shape and verdict. Distinguish cases that are implemented and tested,
  planned for a local fixture, or explicitly out of scope. Compare the existing
  steady, ramp and stepped profiles on paper before proposing new coverage.
- Start with deterministic scenarios against built-in or isolated fixtures:
  session acknowledgement, expected event, missing or duplicate event, orderly
  close and controlled interruption. Keep synthetic inputs and expected
  assertions versioned. Report application latency separately from heartbeat
  latency and distinguish timeouts from incorrect responses.
- Keep scenarios declarative and allowlisted. Keep the release diagnostic
  package separate from workload tooling; do not add remote scenario execution,
  arbitrary scripts, discovery of targets or changes to the existing probe.

**Done when:** every fixture proves both its success and deliberate failure
path, reproduces its verdict with the same input, explains the failed stage, and
runs without contacting external services.

#### Workload profile plan

A **shape** describes how a chosen quantity changes over time. A **scenario**
defines what we want to learn and how we decide if the result is usable.
These are proposals for bounded local fixtures and offline profile previews
or stored measurements, not new remote load modes. There is no universal
required set of curves: select the shape for the measurement question.
[Grafana k6 test types](https://grafana.com/docs/k6/latest/testing-guides/automated-performance-testing/)
and [Microsoft performance testing guidance](https://learn.microsoft.com/en-us/azure/well-architected/performance-efficiency/performance-test)
are references for the scenario categories, not standards mandating the curves.

| Profile or scenario | Priority and status | Measurement question / evidence |
| --- | --- | --- |
| Flat / steady plateau | Baseline; already supported | Establish a stable reference. Show planned and observed levels separately so an unreached plateau cannot pass. |
| Linear up / down | First; up exists, down proposed | Distinguish startup effects from the behavior during a controlled decrease. Render and validate both directions; do not equate normal shutdown with measured recovery. |
| Rising / falling steps | First; rising exists, falling proposed | Compare stable windows at different levels, including after a decrease. Report incomplete windows rather than silently comparing them. |
| Peak → return → recovery | First; proposed scenario; offline recovery analysis exists | Use synthetic evidence of a brief change followed by return to baseline. Mark recovery only after enough valid healthy windows; test a missing-window case too. |
| Soak / endurance | Second; proposed scenario built around a plateau | Detect gradual drift or resource growth. Compare early and late stable windows and flag incomplete evidence. This is not a new curve. |
| Logarithmic rise | Third; proposed | Evaluate cases with a faster change early and a slower change later. Verify the intended shape and boundaries in offline previews. |
| Exponential rise | Third; proposed | Evaluate cases with a slower change early and a faster change later. Verify the intended shape and boundaries in offline previews. |
| Periodic wave | Fourth; proposed | Study repeatability across rising and falling periods; separate transient behavior from cumulative drift with synthetic results. |

**Measurement contract:** label the quantity on every graph. Keep active
connections, new connections per unit time and messages per unit time as three
distinct quantities; one cannot stand in for another. Display planned versus
observed values and mark startup, stable windows, and recovery independently.
Compare repeated measurements only when the fixture, environment, settings
and measurement windows are equivalent. Mark unavailable or harness-limited
measurements without treating them as a service regression or a pass.

**Acceptance:** the local/offline examples demonstrate a known-good case, a
known regression, an interrupted case, and a case where the harness misses
the intended level. Curves alone are not success criteria. Document what the
result does and does not prove before expanding coverage.

#### Scenario builder and saved scenarios

**Proposed deliverable:** an offline editor for composing and sharing a
timeline of test phases. A scenario is reusable data, not a saved copy of
the application's last-used settings. It can describe a shape, a hold, an
end-of-session marker, a quiet gap, or a change in the expected client
behavior. The preview shows these as planned phases, not observed results.

1. **Create and edit.** Start from a blank scenario or a synthetic sample.
   Insert, reorder, duplicate and remove phases. Give each phase a label,
   duration and measurement intent. Preview the sequence as a timeline with
   clear boundaries; show validation errors on the affected phase.
2. **Save and load.** Store a named scenario in a human-readable, versioned
   JSON file. Support save, save as, import and export of individual files.
   Load in a preview before replacing the current draft; require an explicit
   choice before overwriting it. Refuse malformed files or unsupported schema
   versions without changing the draft. Preserve stable phase order and
   settings through a save/load cycle.
3. **Review and verify.** Compare planned phases with synthetic or already
   collected measurements offline. Keep gaps, incomplete evidence and
   recovery separate. The format contains no network destinations,
   credentials, executable scripts or automatic triggers. The editor and its
   import path do not start traffic or feed the native load runner.

**Done when:** create a sample with a rise, a hold, a session-end marker, a
quiet gap and a second rise; save it, reopen it from a clean session and see
the same phases and graph. An invalid import leaves the current draft
unchanged. Export and preview work without network access.

### B2 · Know what the measurement can and cannot prove · P1

- Add a measurement-confidence checklist for the local lab: fixed fixture
  version, environment metadata, clock behavior, fixture overhead, sufficient
  samples and reporter integrity. Compare results only under equivalent
  recorded conditions.
- Label interrupted, undersampled and harness-limited runs separately from
  service regressions. Surface a confidence reason in the report rather than
  treating missing evidence as success. Validate conclusions with synthetic
  reports and isolated fixtures, not with a production endpoint.
- Document the boundary between the fixture result and real deployment
  observations: a green local run proves the fixture scenario, not production
  throughput or capacity.

**Done when:** known-good, known-regressed, interrupted and deliberately
harness-limited fixtures cannot be confused; the report gives a reason the
operator can act on.

### B3 · Protocol decision gates, not a blanket promise · Later

- Check demand and operator feedback first. Require a real workflow that
  existing WebSocket tooling and offline capture readers cannot cover.
- Keep SSE and gRPC offline initially. Prefer improving fixtures, capture
  metadata and common report semantics before adding any live protocol support.
  Any live work needs a separate scope review, a controlled fixture and the
  same verification and data-handling standards. No live replay or remote
  orchestration is planned here.
- Keep distributed load, multi-target orchestration, unbounded traffic and
  arbitrary script execution out of scope. Do not market universal coverage
  until there is verified evidence for each supported protocol and behavior.

**Go/no-go:** publish a gap analysis and representative fixtures before choosing
a protocol. If the need is adequately covered by offline inspection, stop there.

## Shared release bar

- Use a new CLI installation from a release candidate to run the documented
  quick start and the staged pass/fail examples. Keep the current platform,
  container, Cargo-package and dependency-audit checks green.
- Update user-facing help, README, the coverage matrix and real interface
  visuals when a user workflow changes. State which paths or platforms were
  not verified.
- Keep releases on GitHub unless registry publication is authorized separately.
  The Cargo preflight is evidence that the package can be built and installed,
  not a crates.io publication.
