# Security Policy

## Reporting a vulnerability

If you discover a security issue in HandsOff (for example, credential leakage in logs/diagnostics, bypass of the destructive confirmation gate, unintended input injection during paused/terminated states, or overlay spoofing), report it privately with **Report a vulnerability** under [Security → Advisories](https://github.com/iAlias/HandsOff/security/advisories). If that button is not there, open an issue that only asks for a private contact, without any detail of the problem.

## Security model and boundaries

HandsOff is a desktop automation tool that observes the screen and injects mouse/keyboard input under user supervision:
- **Credentials**: API keys are loaded strictly from process environment variables or `~/.config/handsoff/env` and are redacted from debug output, logs, and diagnostics. Never place literal secrets in TOML config files. The Windows settings window writes that same file, as plain text; it is protected only by your user profile.
- **Downloads**: the free voice fetches whisper.cpp's server and one model only when the user chooses it, from fixed URLs (a GitHub release and a pinned Hugging Face revision). Each file is checked against a SHA-256 compiled into the program before it is used, and deleted if it does not match. The server binds 127.0.0.1 and lives in a job object that ends it with the window.
- **Physical takeover & emergency stop**: Physical mouse movement over the deadband or keystrokes outside HandsOff immediately transition a running session to `Paused` and release held synthetic inputs. Pressing `Escape` twice or clicking `Stop` locks the session (`Terminated`).
- **Destructive action gate**: Potentially destructive intents or labels freeze execution in `Reviewing`, release held inputs, and require an explicit desktop click on `Confirm` before the deadline. Timeouts always discard the proposal cleanly. On Windows the gate also judges what an input would reach: the control under a clicked point, the focused control for Enter and Space, the control a name or number resolves to, and, for an "OK"-like button, the text of its window.
- **What the gate is not**: it matches words (English and Italian, a few Chinese phrases in instant commands). It does not understand an unlabeled icon, a question worded without those words, or a target only a vision model can find. It is a floor, not a guarantee: supervise the session.
- **No remote confirmation**: MCP tools and remote model responses cannot confirm, bypass, or clear a `Reviewing` gate.

## Release integrity

Release binaries are **not Authenticode-signed yet**, so Windows SmartScreen and Smart App Control treat them as unknown. What a release does carry:

- a [Sigstore](https://www.sigstore.dev/) build provenance attestation, signed keylessly by the release workflow, and an SPDX SBOM attestation. Verify a download with `gh attestation verify <file> --repo iAlias/HandsOff`;
- `SHA256SUMS` for every archive.

Dependencies are checked on every pull request with `cargo deny` (advisories, licences, sources). Release steps are in [docs/RELEASING.md](docs/RELEASING.md). Only artifacts built by `.github/workflows/release.yml` from public source are published.

### Privacy policy

This program will not transfer any information to other networked systems unless specifically requested by the user or the person installing or operating it.

In practice, HandsOff sends screenshots, audio, or text prompts strictly to the model endpoints explicitly configured by the user (local loopback/LAN servers or user-configured API providers). HandsOff collects no analytics, telemetry, or crash reports of its own.

