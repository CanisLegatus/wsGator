# Security policy

## Authorized testing only

Run network diagnostics only against systems you own or have explicit
permission to test. Agree the endpoint, timing and acceptable impact with
the operator before a load run. Public reachability is not permission.
Do not use wsGator for attacks or disruption.

For production reachability, prefer `wsgator probe`: one explicitly chosen
endpoint, verified TLS, one Ping/Pong, and a single bounded deadline.
An accepted diagnostic probe is not permission to increase traffic.
The diagnostic downloads and container image omit load-generation commands.

## Sensitive report data

Do not put credentials in URL paths or shell arguments. Even when a report
omits a query string, the source report and terminal history may still include
sensitive information. The inspect, digest, metrics and recovery outputs
avoid including the endpoint or payload data. Review raw report files before
sharing them. Report readers run offline and do not send report contents
to third parties.

## Reporting a vulnerability

Please contact the maintainers privately. Use GitHub private vulnerability
reporting if the repository offers it. Include the affected version, what
was observed, and any redacted diagnostic output; remove tokens and customer
data. Do not test unrelated services to substantiate a report.

## Acceptance and release integrity

Release CI verifies the native workspace across Linux, macOS and Windows,
tests the Rust version floor, and checks both Docker and Podman packaging.
Diagnostic downloads include SHA-256 files for integrity verification.
These hashes do not replace a code-signing certificate.
