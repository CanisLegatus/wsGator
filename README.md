![wsGator — an alligator stress-testing a server](docs/assets/wsgator-hero.png)

# wsGator

A WebSocket load-testing control deck, written in Rust. Configure a mission, watch live telemetry, inspect results, and launch the next run without leaving the terminal. A headless CLI is included for scripts and CI.

[![CI](https://github.com/CanisLegatus/wsGator/actions/workflows/ci.yml/badge.svg)](https://github.com/CanisLegatus/wsGator/actions/workflows/ci.yml)
[![License: GPL-3.0-or-later](https://img.shields.io/badge/license-GPL--3.0--or--later-green)](LICENSE)

See [what shipped](CHANGELOG.md), the [product roadmap](ROADMAP.md) and the
[security policy](SECURITY.md). The [future roadmap](docs/future-roadmap.md)
shows what is proposed after v0.17.0.

## Choose a workflow

| Goal | Start here | Network behavior |
| --- | --- | --- |
| See the workflow on a known fixture | `wsgator lab` | One built-in loopback connection |
| Understand a saved run | `wsgator inspect report.json` | None |
| Find and compare saved runs | `wsgator browse ./reports` | None |
| Gate a regression in CI | `wsgator check report.json --policy ci-thresholds.json` | None |
| Check reachability from outside | `wsgator probe --url wss://your-service.example/ws` | One explicitly authorized connection |
| Run a planned workload | Full native build and agreed scope | Only on systems you own or have permission to test |

## Authorized use

Only test services you own or have explicit permission to test. Being able to
reach a public endpoint is not authorization. Do not use wsGator for attacks
or disruption. The local lab and report tools are safe ways to exercise the
workflow without touching a remote service. For production verification,
agree scope and limits with the operator; separate reachability checks from
load testing.

## Scope

The workspace includes a persistent Ratatui + Crossterm interface, a single-machine load engine, an offline report workbench, and a fixed loopback lab. The load engine supports flat, linear ramp and increasing stepped profiles. Each profile works with three client behaviors:

| Command | Behavior | Controls |
| --- | --- | --- |
| `silent` | Keeps the socket open, reads incoming messages, and answers server Ping frames. Sends no application messages. | Connection count, run duration, connection/write/close timeouts |
| `ping-pong` | Sends WebSocket Ping frames, waits for matching Pong payloads, and measures RTT. At most one Ping is outstanding per client. | `--interval`, `--timeout`, common connection controls |
| `flood` | Sends text or binary messages at a configured rate and reads incoming traffic. | `--rate`, `--message` or `--payload-file`, `--binary`, common connection controls |

All modes support `ws://`, verified `wss://`, custom HTTP headers, a WebSocket subprotocol, bounded shutdown, terminal summaries, and JSON reports. Each client owns its connection until shutdown completes; there are no detached reader or writer tasks.

## Unified terminal Workbench

Run `wsgator` in a terminal (or `wsgator tui`). No CLI subcommands are needed for
the interactive experience. Run `wsgator --help` for scriptable equivalents.

| View | What it does |
| --- | --- |
| **1 · Bench** | Pick any of the nine profiles or choose Music/Replay. Edit duration, browse a local WAV or JSON plan, and watch bass, plan and measured message rate update live. |
| **2 · Tools** | Inspect, browse/catalog, contract lab, policy checks, Prometheus metrics, Markdown digest, trend/regression gates, recovery, SSE/gRPC inspection, and the explicitly authorized one-connection probe. |
| **3 · Sessions** | Review results, export without overwriting an existing file, save a plan, or replay a benchmark directly without its original recording. |

Use **Tab** to focus, **Enter** to edit/select, **m** to change mode, **g** for the
tool list, **b** to browse the matching local files, **s** to start and **x** to
stop. The main buttons and tabs can also be clicked. Navigate Sessions with the
arrow keys and scroll the result with Page Up/Page Down. The recording never
becomes a payload; the bench sends only a bounded echo to its own loopback
fixture. The diagnostic build does not provide external load generation.

The full build has **d · Native deck**, which opens the original
authorized native load controls and returns to Workbench on quit. Launch that
deck directly with `wsgator tui --classic` (or any of its existing options).

## Local benchmark and music demo

The downloadable diagnostics build includes the built-in bench. The bench connects
only to its own numeric loopback listener: one connection and one in-flight 4-byte
echo, no configurable address, payload or concurrency. A run uses at most
20 scheduled messages/s and lasts at most 120 seconds. It is not a measurement
of production capacity. The native workload modes have their own settings.

```sh
wsgator bench profile steps --seconds 12
wsgator bench profile peak-recovery --json
wsgator bench profile reconnect --json
wsgator bench profile soak --seconds 60 --json
wsgator bench music bass-demo.wav --save-plan demo.json
wsgator bench replay demo.json --json
```

Profiles: `flat`, `ramp` (up then down), `steps` (rising then falling),
`peak-recovery`, `wave`, `log`, `exp`, `soak`, and `reconnect`.
The requested number is total **application messages per second**. Rows are
250 ms windows, so the actual sampled rate is the count in that window times
four. Overdue slots are recorded, not queued for a later burst. `--quiet`
hides the live chart; `--json` does not mix the chart into the JSON.

`bass-demo.wav` in the archive is an original four-second silence/bass/silence
fixture. For your own tracks, use mono/stereo 16-bit PCM WAV (8–48 kHz, up to 120 s).
The app extracts 44–156 Hz locally and normalizes bass levels across the track.
No song or file name is sent over the socket or written to the replay. Playback
requires `ffplay` from FFmpeg on PATH, with a working local audio device;
`--no-audio` works without FFmpeg. The graph starts against ffplay's initial audio
clock; it is not intended as sample-accurate synchronization. Music changes only
the rate, not the payload or connections. Incomplete final windows are ignored
rather than loaded past the track. `--save-plan` preserves the scheduled curve
for replay and refuses to overwrite an existing file.

A synthetic reconnect asks the built-in fixture to send a close frame once and
measures the next successful local handshake. Peak recovery reports the first
two complete healthy post-peak windows, not a remote outage. Soak measures
early and late loopback RTT and echoed throughput at a fixed rate over 30–120 s.
These are fixture results, not evidence about multi-hour server endurance.

Ctrl+C closes the fixture and stops playback (status 130). Saved reports
distinguish a pass, incomplete offered load, fixture errors and playback errors.
Legacy Flood also classifies missed send slots as unmet load. As before, only
compare recorded baseline settings and separately check that the environment,
credentials, headers and CA parameters were equivalent.

## Install

For reports, inspection, the local lab and a one-connection probe, download
the diagnostic archive for your OS from [GitHub Releases](https://github.com/CanisLegatus/wsGator/releases)
and verify its adjacent SHA-256 file. These unsigned builds are tested on the
release runners. They do not include external load generation; use the wsgator-full
build for authorized load tests and the integrated control deck.

Requires Rust **1.88+** and a native build toolchain (a C compiler is needed for the TLS dependency). Release CI pins Rust **1.100.1**; a separate job tests the 1.88.0 minimum.

```sh
git clone https://github.com/CanisLegatus/wsGator.git
cd wsGator
cargo install --path wsgator --locked
wsgator --help
```

Alternatively, run from the repository:

```sh
cargo run --release -- silent --url ws://127.0.0.1:9001 -c 100 -d 30s
```

## Check an authorized service from outside

```sh
wsgator probe --url wss://your-service.example/ws
wsgator probe --url wss://your-service.example/ws --json
```

Replace the example with a service that you own or have explicit permission
to check. This is a reachability check, not a workload: one connection,
verified TLS and hostname, one WebSocket Upgrade, one matching Ping/Pong,
then a Close frame. There is one shared five-second deadline, no redirects,
no retries and no application messages. The result shows TCP, TLS, Upgrade
and Pong separately; on failure it names the stage, without printing the
URL or the server's response.

The probe does not supply credentials or use query parameters. It is not a
business health check and does not prove that the service can handle load.
A plaintext `ws://` URL is accepted only for a literal loopback IP. Exit 0
means a matching Pong was received and Close was sent; exit 1 means a stage
failed; exit 2 means invalid input.

## Docker and Podman

The diagnostic image includes saved reports, the terminal inspector, the
built-in loopback lab and the one-connection probe. It does not contain
the load-generation command path. Use the normal native binary for
authorized load testing.

```sh
docker build -f Containerfile -t wsgator-diagnostics .
docker run --rm --network=none wsgator-diagnostics lab
docker run --rm -it --network=none \
  -v "$PWD/docs/examples:/reports:ro" wsgator-diagnostics \
  inspect /reports/regression-report.json --baseline /reports/reference-report.json
```

The same commands work with `podman` in place of `docker`. The image runs
as an unprivileged user and the example report mount is read-only. Use
`--network=none` for offline commands. For the one-connection check of
your authorized service, leave normal container networking enabled and run
`probe --url wss://your-service.example/ws` instead. On a
host with SELinux, use a dedicated sample directory and add `:Z` to that
mount if its policy requires relabeling.

## Inspect a saved SSE capture

```sh
wsgator sse docs/examples/sample-event-stream.sse
wsgator sse docs/examples/sample-event-stream.sse --json
wsgator sse docs/examples/sample-event-stream.sse --require-complete
```

This diagnostic reads a local `text/event-stream` capture up to 2 MiB.
It does not connect to a server, send messages, follow retry directives,
or replay anything. It reports aggregate event counts and payload sizes
without displaying the event names, IDs or data.

![Captured output showing an unfinished final SSE event block](docs/assets/sse-capture.svg)

### Verify the Cargo package locally

```sh
cargo fetch --locked
python3 scripts/crate_preflight.py
```

The preflight checks the archive's contents, tests the unpacked package,
installs the diagnostic CLI into a temporary directory and exercises offline
commands using its packaged fixtures. It needs a clean checkout, Python 3.11+
and Rust 1.88 or newer. It does not upload or log in to a registry.
See the [package README](wsgator/README.md) for the source-install quick start.
Continue to use GitHub Releases for current downloads.

### Windows terminal support

Run the Windows binary in a terminal, for example in a PowerShell tab in
Windows Terminal. The interactive browsers `browse` and `inspect` need a real
terminal; ordinary text and JSON commands do not. The Windows CI gate launches
the native executable under ConPTY, opens a synthetic saved report from the
archive, switches to the errors tab, and exits with `q`. It does not exercise
each terminal emulator or font configuration.

### Find the first regression across saved reports

```sh
wsgator trend docs/examples/reference-report.json docs/examples/regression-report.json docs/examples/trend/recovered-latency-report.json --max-ping-p95-increase-pct 25
```

Supply 2–32 local schema-v1 reports, baseline first, in the order you want to
compare. The command shows run status, connections, recorded errors and Ping
RTT p95, then compares measured latency only when the recorded settings match.
Missing measurements stay missing. The example catches the second run's
regression even though the third run recovered. Use `--json` for aggregate
output without input paths or URLs. With a threshold, an increase strictly
above it, a non-comparable run or a run that did not complete cleanly fails with
exit status 1. Invalid input exits with status 2. Nothing is sent over the
network.

![Recorded trend output: the second run regressed and the third recovered](docs/assets/report-trend.svg)

### Share a comparison as one offline HTML file

```sh
wsgator trend docs/examples/reference-report.json docs/examples/regression-report.json --html > comparison.html
```

Open the result in a browser or print it. The single file contains its styles and
a table of aggregate run statistics, with no application URLs, input paths,
error names or message bodies. It does not load external resources or run
scripts. Download the [generated example](docs/examples/trend/comparison.html) and open it locally.
Use text, JSON or JUnit output to apply a release gate.

### Export a trend gate as JUnit XML

```sh
wsgator trend --junit --max-ping-p95-increase-pct 30 \
  docs/examples/reference-report.json docs/examples/regression-report.json > trend.xml
```

The example passes because the p95 increase equals the threshold. Lower the
threshold to `25` to produce a failing check and exit status 1. Invalid input
exits with status 2 before producing XML. Without a threshold the checks are
marked skipped. `--junit` cannot be combined with `--json` or `--html`.

For GitLab CI, with `wsgator` already on `PATH`, upload the report on both pass
and failure while preserving the command's exit status. See the
[failing sample XML](docs/examples/trend/gate-failure.xml).

```yaml
trend-gate:
  script:
    - wsgator trend --junit --max-ping-p95-increase-pct 30 docs/examples/reference-report.json docs/examples/regression-report.json > trend.xml
  artifacts:
    when: always
    reports:
      junit: trend.xml
```

### Check a saved gRPC envelope stream

```sh
wsgator grpc docs/examples/sample-grpc-envelopes.bin
wsgator grpc capture.bin --expect-messages 12 --json
```

Pass a local stream of raw five-byte gRPC envelopes, in one direction, after
HTTP/2 DATA-frame reassembly. This command does not parse a PCAP or HTTP/2,
decode protobuf, decompress bodies, contact a server, or replay data. It reports
how many complete messages and compression flags it saw and how many bytes the
bodies used as stored. It never outputs payload content. A truncated envelope,
invalid compression flag, or requested count mismatch exits with status 1;
input errors exit with status 2. Input is capped at 2 MiB. The bundled
synthetic example ends with a deliberately incomplete envelope.

![Captured output showing a truncated gRPC envelope](docs/assets/grpc-capture.svg)


The included sample has two complete events and one unfinished block.
Use `--expect-events 2` for an event-count check or `--require-complete` to
make the unfinished final block a failure. A failed gate exits with code 1;
invalid input exits with code 2.
Only events terminated by a blank line count; data size includes LF separators
between data lines. See the [EventSource parsing specification](https://html.spec.whatwg.org/multipage/server-sent-events.html#parsing-an-event-stream).

## Check an application contract locally

```sh
wsgator lab
wsgator lab --json
wsgator lab --case wrong-event --json
wsgator lab --case wrong-ack
```

![Captured output of the fixed loopback lab](docs/assets/contract-lab.svg)

The lab starts its own server on a temporary loopback port and opens exactly
one connection. It checks a fixed subscription, confirmation and expected
event, then closes the session; the entire lab has a five-second deadline.
A failure prints a diagnostic and exits nonzero. No destination, concurrency
or arbitrary payload options exist for `lab`. The two negative cases use
fixed incorrect responses from the same local fixture. Expect exit code 1
and a stage of `event` or `subscription`; these failures show that the
contract checker recognized the mistake. No real service is contacted.

![Captured output of a deliberately wrong application event](docs/assets/contract-lab-failure.svg)

The result distinguishes Ping/Pong RTT, subscription acknowledgement latency
and time to the expected application event. Those are single-run fixture
observations, not a benchmark, and the lab JSON is separate from load report
schema v1. See the [coverage matrix](docs/test-coverage-matrix.md) for what the
modes and profiles do and do not verify.

## Native load control deck (full source build)

Choose **`d`** in Workbench to enter the native deck, or start it directly:

```sh
cd wsGator
cargo run --release -- tui --classic
# Or, after installation:
wsgator tui --classic
```

The native deck stays open after each mission. Press **`d`** inside it for a local demo: wsGator starts an owned loopback echo server and sends real WebSocket traffic through it. No second terminal or external service is needed. Demo settings do not replace your saved profile.

![wsGator live control deck](docs/assets/tui-telemetry.png)

- **Configure:** select Silent, Ping-pong, or Flood and edit the endpoint, connection count, duration, and behavior settings. Set **Load Profile** to `ramp:10s` or a sequence such as `100@5s,200@10s`. Leave it empty for flat load.
- **Telemetry:** compare planned and active connections on the same graph. Live telemetry includes interval TX/RX rates, handshake or Ping RTT, error counts, and events. Ping-pong displays control-frame rates. Flood displays application-message rates.
- **Sessions:** retain the last 20 reports and their charts while the app is open. Inspect or rerun a session with its original settings, or export JSON without overwriting an existing file.

| Key | Action |
| --- | --- |
| `1` / `2` / `3` / `4` | Configure / Telemetry / Sessions / Tools |
| `Tab`, `Shift+Tab`, `↑`, `↓` | Select a setting or session |
| `←`, `→`, `m` | Switch load behavior on the Configure screen |
| `Enter` | Edit a setting, accept an edit, or inspect a session |
| `Ctrl+U` / `Esc` | Clear the edited field / cancel the edit |
| `a` | Toggle advanced connection settings and automatic JSON export |
| `p` | Toggle future profile writes on Configure. A launch with `--no-profile` always disables profile access. |
| `F5`, `r` | Start or rerun a mission |
| `d` | Start a local demo |
| `x`, `F6` | Stop the current mission and drain its clients |
| `e` | Export selected results to `wsgator-report-<timestamp>.json` in the current directory |
| `?`, `F1` | Open the keymap |
| `q`, `Ctrl+C` | Drain active clients and exit |

### Using Tools in the control deck

From Workbench press **d**, then press **4** or click **Tools**. The menu, forms, archive and results share
the running application's terminal and session history. Click a tool or use
↑/↓ and Enter. In a form, Tab moves between fields, Enter edits a value or
cycles a choice, Ctrl+U clears an edit and Esc goes back. Press **F5** or
**r** to run. Press **?** for help. F6 stops a running load test from Tools.

| Group | Operations |
| --- | --- |
| Diagnostics | Probe one authorized endpoint or run a healthy, wrong-event or wrong-ack Lab case |
| Reports | Browse a directory, inspect a report against a baseline, or list a catalog with policy and problem filters |
| Analysis | Check thresholds, compare 2–32 reports with Trend, or verify Recovery windows |
| Protocols | Check saved SSE events and gRPC envelopes |
| Export | Save the selected session as JSON, summarize reports as Markdown or export Prometheus metrics |

Press **f** or **F2** on an input path to pick a file. Enter opens a
directory or selects a file. Space selects the current directory for Browse
or Catalog. In Browse, press **b** to mark a baseline, then Enter on another
report. Tab switches inspector views. Esc returns to the archive.

For Trend, pick files in order or type paths separated by `|`, baseline
first. Choose one format among JSON, HTML and JUnit, or leave all off for
text. HTML is descriptive and cannot be combined with a threshold.
Set **save as** to a new path to write the result, or leave it blank to
preview. A failed gate can still produce a report. Existing files are never
replaced. For automatic load reports, use **Configure → a → Auto export
JSON**. The destination is session-only. Choose a fresh name before rerunning.

See the [CLI and control deck matrix](docs/test-coverage-matrix.md#cli-and-control-deck).

Tabs, behavior cards, and fields are clickable. Mouse wheel navigation and bracketed paste are supported. Settings remain locked while a mission is running. The layout adapts to terminal resizing; minimum size is **72 × 24**, with **120 × 40** recommended for the full dashboard. Truecolor terminals display the dark neon theme; `NO_COLOR` is respected.

TLS settings, HTTP headers, subprotocols, and connection timeouts are available under advanced settings. For multiple HTTP headers, separate entries with literal `\n`, for example `Authorization: Bearer TOKEN\nX-Test: yes`.

Settings are restored from the operating system's user configuration directory (`wsgator/profile.json` under `$XDG_CONFIG_HOME` or `~/.config` on Linux). Header values, message text, and URL query parameters are session-only and excluded from the profile. Session history is in memory; export JSON for durable reports.

```sh
# Explicit interactive mode with connection settings supplied on launch.
wsgator tui --url wss://example.com/socket -c 200 -d 1m

# Start with defaults and leave local profiles untouched.
wsgator tui --no-profile
```

## Headless quick start

Start the included local echo server in another terminal:

```sh
cargo run --release -p ws-mini-server -- --bind 127.0.0.1:9001
```

Then choose a behavior:

```sh
# Keep 100 connections open for a 30-second observation window.
wsgator silent --url ws://127.0.0.1:9001 -c 100 -d 30s --progress

# Ping every second; fail a client if its matching Pong takes more than 3 seconds.
wsgator ping-pong --url ws://127.0.0.1:9001 -c 100 -d 30s \
  --interval 1s --timeout 3s

# Each of 50 clients sends up to 20 messages/second: nominal total 1,000/s.
wsgator flood --url ws://127.0.0.1:9001 -c 50 -d 30s \
  --rate 20 --message '{"event":"load-test"}' --json report.json

# Reuse the exact bytes from a file for every binary message.
wsgator flood --url ws://127.0.0.1:9001 -c 10 -d 1m \
  --rate 5 --payload-file payload.bin --binary
```

Use `wsgator <command> --help` for behavior options. Common options work before or after the command.

### Ramp and stepped loads

```sh
# Admit 100 clients evenly over 10 seconds, then hold for 30 seconds.
wsgator ping-pong --load-profile ramp:10s -c 100 -d 30s --json ramp.json

# Ask for 25 active clients for 5 seconds, then add 25 for the next 10 seconds.
wsgator silent --load-profile 25@5s,50@10s --json steps.json

# Open the TUI with the same stepped profile selected.
wsgator tui --load-profile 25@5s,50@10s
```

A ramp starts its first client immediately and schedules the remaining clients at evenly spaced intervals. With a ramp, `--duration` sets the hold time after the ramp. Each stepped target is cumulative and adds clients at the start of its step. A stepped profile supplies its own targets and durations, overriding `--connections` and `--duration`. Targets must increase. A stepped profile supports up to 64 steps and 7 days total. Ramp and hold can each last up to 7 days.

### TLS, authentication, and subprotocols

```sh
wsgator silent --url wss://example.com/socket -c 100 -d 1m \
  --header 'Authorization: Bearer YOUR_TOKEN' \
  --subprotocol example.v1

# Add a private CA without disabling certificate or hostname verification.
wsgator ping-pong --url wss://localhost:9443/socket --ca-cert local-ca.pem
```

Headers are repeatable. Reserved WebSocket handshake headers are generated by the client; use `--subprotocol` for protocol negotiation. The server must select the offered subprotocol. Public CA roots are bundled; `--ca-cert` adds PEM certificates from a regular file up to 2 MiB. HTTP redirects and automatic reconnection are not supported.

## Load and timing semantics

- For flat and ramp loads, `--connections` (`-c`, default `100`) sets the number of clients. Failed clients are not replaced in any profile.
- For flat load, `--duration` (`-d`, default `30s`) is the **whole observation window**, including connection setup. The observation window starts after local payload/CA preparation in all profiles.
- Profile phases advance on the clock. A client admitted in one phase may finish its handshake in the next. Compare the phase's target with `active_at_start` and `active_at_end` to see whether the requested load was reached.
- Handshakes run concurrently, limited by `--connect-concurrency` (default `256`). `--connect-timeout` (default `10s`) covers DNS, TCP, TLS, and WebSocket negotiation after a client gets a handshake slot.
- At the deadline, queued and connecting clients are cancelled; active clients perform a bounded close handshake. Shutdown drain time is reported separately from the load duration. A run that cannot attempt all clients or still has pending handshakes at its deadline is marked `load_incomplete`.
- The observation window remains open even if every client fails early, so failure runs use the same configured time window.
- Flood's `--rate` is **per connected client**, with the first message sent immediately. Scheduling and backpressure can reduce the achieved rate. Missed send slots are skipped and counted; the generator does not compensate with catch-up bursts.
- Ping-pong sends its first Ping immediately. If a Pong takes longer than the interval, the next Ping waits for it. Only a matching Pong completes an RTT sample; an unrelated Pong does not reset the timeout.
- `--write-timeout` defaults to `5s`; `--close-timeout` defaults to `2s`. Durations accept units such as `250ms`, `30s`, and `2m` (range: `1ms` to `7days`).
- Ctrl+C cancels connection setup, closes active clients, waits for their tasks, and writes a partial report.

The default incoming message/frame limit is 1 MiB (`--max-message-bytes`). Flood payloads are limited to 16 MiB, loaded once, and shared by clients. Text payload files must contain valid UTF-8. WebSocket read/write buffers start at 16 KiB per connection and can grow to accommodate messages.

## Reports and automation

The terminal summary includes successful and peak active connections, application message/byte counts, achieved rates, error categories, and handshake/Ping RTT percentiles. `--progress` prints one status update per second to stderr.

```sh
# Human summary on stdout; JSON in a file.
wsgator flood -c 20 -d 10s --rate 10 --json report.json

# JSON only on stdout; human summary on stderr.
wsgator ping-pong -c 20 -d 10s --json - > report.json
```

JSON has a versioned schema (`schema_version: 1`) and includes:

- Run settings: target, behavior, durations, timeouts, connection concurrency, message limit, payload size, rate, and heartbeat settings.
- Connection accounting: `attempted`, `connected`, `peak_active`, `completed`, `active_at_end`, `cancelled_connects`, and `not_attempted`.
- Application traffic: `messages_sent`, `messages_received`, `bytes_sent`, `bytes_received`, and rates over the load duration.
- Control traffic: Ping/Pong counters, `pending_pings_at_stop`, and `ping_rtt`.
- `handshake` and `ping_rtt`: sample count, min, mean, p50, p95, p99, and max in milliseconds. Empty measurements are `null`. Histograms use microsecond resolution, three significant digits, and bounded memory.
- `errors`: category-to-count mapping. Handshake failures, early server closes, protocol errors, missing Pongs, write/close timeouts, and incomplete load are failures.
- Profile runs add `load_profile` and `phases`. Each started phase records its target, planned and actual timing, active connections at both boundaries, and interval counts for handshakes, traffic, and errors. Latency samples are attributed to the phase in which they are recorded, including handshakes that complete after a boundary. The final `drain` phase covers graceful shutdown. Flat runs keep the same JSON fields as 0.3.

Message and byte counters cover completed application sends and received text/binary payloads during client sessions; they exclude protocol overhead and shutdown drain traffic. Pong counters include unsolicited Pongs; RTT samples only include matching responses. An in-flight Ping cancelled by the run deadline is counted separately and is not a Pong timeout. Ping RTT measures the WebSocket heartbeat, not application processing latency.

Header values, payload contents, and URL query strings are omitted from reports. Error categories do not include server response bodies. `target` retains the URL path; avoid putting secrets in path segments. Command-line secrets may still be visible in your shell history and process list.

| Exit code | Meaning |
| --- | --- |
| `0` | Completed observation window without recorded failures |
| `1` | Completed with connection, traffic, shutdown, or incomplete-load failures |
| `2` | Invalid arguments, local setup failure, or report output failure |
| `130` | Interrupted by Ctrl+C; partial report emitted if output succeeds |

### Offline CI gates

Check an existing schema-v1 JSON report without opening any network connections:

```sh
wsgator check report.json --min-connected 1 --max-errors 0 --max-ping-p95-ms 30
wsgator check report.json --baseline baseline.json --max-ping-p95-increase-pct 20
```

For a reproducible CI policy, check in a JSON file such as
`{"min_connected":1,"max_errors":0,"max_ping_p95_ms":30}` and run
`wsgator check report.json --policy ci-thresholds.json`. A policy may also set
`max_ping_p95_increase_pct`; provide the matching report with `--baseline`.
Do not mix `--policy` with individual threshold flags.

Supply at least one threshold; all supplied thresholds must pass. Exit codes: `0`
means pass, `1` means the run was interrupted, a threshold failed, or a requested
metric has no samples, and `2` means invalid arguments, invalid report, or
an unusable baseline. An equality passes. `--max-errors` sums recorded error
categories. Ping p95 is WebSocket heartbeat latency, not application latency.

Use a healthy baseline from the same controlled experiment. For regression
checks, the two reports must use matching Ping/Pong schedules, requested
connection counts, durations, intervals and timeouts. The baseline p95 must
be positive. Choose a baseline with enough samples to be meaningful. The
command intentionally does not print the report's target.

### Verify recovery from saved observations

```sh
wsgator recovery docs/examples/recovery-observations.json --json
```

This offline command only analyzes a saved time series. It reports the end
of the first streak of consecutive healthy windows after an event. A
missing window breaks a streak, insufficient observations never count as
healthy, and out-of-order data is invalid. The example uses synthetic
samples and confirms recovery at 3000 ms. Exit codes: `0` confirmed,
`1` not observed, `2` invalid input.

### Find runs in a local report directory

```sh
wsgator catalog ./reports
wsgator catalog ./reports --problems
wsgator catalog docs/examples --policy docs/examples/archive-thresholds.json --problems
```

The catalog lists status, connection coverage, recorded errors and heartbeat
p95. It checks up to 100 JSON candidates in filename order without recursing,
following links or writing to the archive. Files over 1 MiB and invalid or
unsupported reports are skipped. The limit applies before filtering.

A policy applies the same absolute thresholds to each report. A run can
complete normally and still fail its gate. `--problems` includes both run
failures and policy failures. The catalog exits successfully when it can
read the index; use `check` for a CI failure exit code. `--json` emits the
versioned index, including a decimal string for the exact aggregate error
count. For relative thresholds, compare two individual reports instead.

### Browse the archive interactively

```sh
wsgator browse docs/examples
wsgator browse ./reports --problems
wsgator browse docs/examples --policy docs/examples/archive-thresholds.json
```

[![Archive picker highlighting a completed run over its gate](docs/assets/report-archive-policy.svg)](docs/assets/report-archive-policy.svg)

Use ↑/↓ to select a report, `b` to mark the baseline and Enter to open
the selection. `q` or Esc returns to the shell. The picker reads the same
bounded local archive as `catalog` and sends no traffic.

### Inspect saved runs in the terminal

```sh
wsgator inspect docs/examples/regression-report.json \
  --baseline docs/examples/reference-report.json
```

[![Offline inspector comparing two saved sample reports](docs/assets/report-inspector.svg)](docs/assets/report-inspector.svg)

The example is synthetic; it does not start a server or send traffic. The
inspector shows coverage, errors, handshake p95 and heartbeat p95. Tab or
`1`/`2` changes the view; arrow keys scroll; `q` or Esc returns to the shell.
Narrow terminals use a compact layout, and `NO_COLOR=1` keeps text status
indicators. The comparison column shows raw differences; use a matching
baseline and `check` for a CI decision. Targets and free-form report values
are intentionally hidden.

### Review a run in CI

Send a Markdown summary of a saved report to the GitHub Actions job summary,
then use the independent threshold check to set the job result:

```sh
wsgator digest report.json --baseline baseline.json >> "$GITHUB_STEP_SUMMARY"
wsgator check report.json --policy ci-thresholds.json --baseline baseline.json
```

Omit the baseline argument when you only want a standalone summary. Baseline
deltas appear only when recorded settings match and neither run was
interrupted. Matching settings do not prove matching test conditions.
No endpoint or raw application data is included in the Markdown.

Try a full offline example from the repository after `cargo build --workspace --locked`:

```sh
bash scripts/demo-report-workflow.sh
```

The sample reports are synthetic: p95 goes from 40 to 52 ms (+30%). An
absolute limit of 60 ms would pass, but the configured +20% regression gate
fails as intended.

### Prometheus export

`wsgator metrics report.json > run.prom` converts schema-v1 JSON to Prometheus
text exposition offline. The fixed series are gauges for one completed or
partial run. Latency is expressed in seconds; absent measurements are omitted.
Targets, paths, error labels and other free-form strings never appear in the
export. It does not host a metrics endpoint or provide live OpenTelemetry.

After `cargo build --workspace --locked`, run
`python3 -m unittest discover -s scripts -p 'test_qa_*.py'` to verify
that the CLI handles success, refusal and wrong application response fixtures. These fixtures
are synthetic reports used to test the CI contract, not benchmark results.

## Limits

Supported schedules are flat load, linear ramps, and increasing steps. Application login/subscription scripts, protocol adapters such as Socket.IO and WAMP, automatic reconnects, and distributed workers are outside the current scope.

Achievable concurrency and traffic depend on the generator's CPU, memory, network, file descriptor limits, and available local ports. A requested rate is a scheduling target, not a throughput guarantee. No fixed connection-capacity or latency claims are made without a reproducible benchmark.

## Development

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked

# Unix: exercise the actual terminal application against a local echo server.
cargo build --workspace --locked
python3 -m pip install pyte==0.8.2
python3 scripts/tui_smoke.py
```

Integration tests use local servers to exercise all three behaviors, heartbeat correlation and timeouts, text/binary payloads, HTTP authentication, subprotocol negotiation, verified TLS, handshake failures, message limits, early disconnects, bounded shutdown, JSON output, and process exit codes. Unix tests also exercise Ctrl+C. TUI tests cover shared validation, Unicode editing, profiles, bounded histories, reruns, and layouts at multiple sizes. A real PTY smoke test exercises the default launch, keyboard editing, live traffic, export, history, stop/rerun, the built-in demo, OS interrupts, and terminal restoration. CI runs on Linux, macOS, and Windows, with a separate minimum-Rust-version job and a Linux PTY check.

`wsgator` contains the CLI and load engine. `ws-mini-server` is a local echo utility: it echoes text/binary messages, answers Ping frames, and completes close handshakes without per-message logging.

### Local performance comparison

On Linux, build with `cargo build --release --workspace --locked`, then run:

```sh
python3 scripts/bench_loopback.py --connections 100 --seconds 4 --repeats 3
```

Repeat `--client PATH` to compare release binaries against the same local echo server. The script records the kernel, CPU, file descriptor limit, peak active connections, generator CPU time and sampled peak RSS, and achieved traffic rates for all three behaviors. Run it on an idle host for a comparable baseline.

## Roadmap

See [the product roadmap](ROADMAP.md) for milestones and release gates.

- [x] Persistent interactive control deck, live charts, session logbook, and local demo
- [x] Settings profiles and JSON export from the TUI
- [x] Integrated diagnostics, report browsing, analysis, saved captures and export
- [x] Flat-load CLI with Silent, Ping-pong, and paced Flood behaviors
- [x] Verified TLS, headers, subprotocols, timeouts, and owned client tasks
- [x] Terminal/JSON reporting and local integration tests
- [x] Reproducible loopback benchmarks and generator resource measurements
- [x] Linear ramp and stepped profiles with phase reporting and bounded drain
- [ ] Bounded application contract checks on a bundled local reference fixture
- [ ] Application-level response correlation and latency measurements
- [x] Offline CI gates for error counts, successful connections and Ping p95, including baseline regression
- [x] Offline Prometheus export from saved reports
- [ ] Live Prometheus/OpenTelemetry integration

## License

[GPL-3.0-or-later](LICENSE).
