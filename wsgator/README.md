# wsGator

wsGator is a **WebSocket load and stress tester**. Open many connections,
send traffic at a controlled rate, and measure connection failures,
throughput, and Ping/Pong latency. Use the interactive terminal UI for
live telemetry or the CLI for repeatable tests and CI.

## Install

```sh
cargo install wsgator --locked
wsgator
```

The second command opens the terminal UI. Set the target, choose a mode and
press **F5** to start. Cargo builds from source and requires Rust 1.88+
and a C compiler. Ready-to-run archives are available from [GitHub Releases](https://github.com/CanisLegatus/wsGator/releases).

## Run a load test

With your WebSocket test service listening on `127.0.0.1:9001`:

```sh
wsgator flood --url ws://127.0.0.1:9001 --connections 100 --duration 30s \
  --rate 10 --message 'load-test' --progress --json report.json
```

This requests 100 clients for a 30-second test with up to 10 messages per
second per client. The terminal shows progress and a summary, and the JSON
report records achieved throughput, errors, and latency.

- **Silent** holds connections and reads incoming traffic.
- **Ping-pong** sends WebSocket Ping frames and measures the matching Pong round trips.
- **Flood** sends paced text or binary messages and counts responses.
- **Scenarios** combine holds and ramps, raise or lower the connection target,
  and change traffic modes during a run. Press **s** on Configure to build one.

Use Tools in the TUI to inspect saved runs, compare them with a baseline,
and check performance thresholds. See the [project README](https://github.com/CanisLegatus/wsGator/blob/v0.21.1/README.md)
for examples and screenshots. Test services you own or have permission to test.

License: GPL-3.0-or-later.
