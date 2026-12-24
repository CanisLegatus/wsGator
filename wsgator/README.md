# wsGator CLI

Inspect and compare saved WebSocket reports from a terminal. The diagnostic
build can check saved Server-Sent Events and raw gRPC envelope streams without
reaching a server. This package is primarily an application, not a commitment
to a stable Rust library API.

- [Project README and screenshots](https://github.com/CanisLegatus/wsGator#readme)
- [Diagnostic downloads for Linux, macOS and Windows](https://github.com/CanisLegatus/wsGator/releases)
- [Roadmap and Cargo publication checklist](https://github.com/CanisLegatus/wsGator/blob/master/ROADMAP.md#prepare-the-cli-crate-for-cratesio)

From the unpacked source package, with Rust 1.88 or newer:

```sh
cargo install --path . --locked --features diagnostic-container
wsgator --version
wsgator trend tests/fixtures/reference-report.json tests/fixtures/regression-report.json
wsgator trend --junit --max-ping-p95-increase-pct 30 tests/fixtures/reference-report.json tests/fixtures/regression-report.json > trend.xml
wsgator grpc tests/fixtures/sample-grpc-envelopes.bin
```

The gRPC sample intentionally ends with an incomplete message, so it returns a
nonzero verdict. The fixtures contain synthetic data. The diagnostic build does
not include traffic generation commands. See LICENSE for GPL-3.0-or-later.

## Full interactive build

Install with `cargo install --path . --locked` and run `wsgator` in a terminal.
Press **d** in Workbench and choose **4 Tools** for diagnostics, archive browsing, inspection, analysis,
capture checks and export in the same control deck. Press **?** for help.
Load testing requires permission from the service operator.
