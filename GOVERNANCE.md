# HandsOff Governance

HandsOff is maintained by [iAlias](https://github.com/iAlias), who develops and tests on Windows 11. It has a single maintainer today. The project uses an **open intake, strict merge bar** model: contributors can open pull requests directly without waiting for pre-approval, while merge standards for local safety gates, the ~17 MB single-binary footprint, `MIT OR Apache-2.0` licensing, and automated and real-hardware verification stay strict.

## Where collaborators help most

**Wanted: a second maintainer for Windows**, the platform with the most specific code.

Because one workstation cannot cover every desktop stack, real-hardware help and code review are especially valuable in these areas:

- **macOS**: ScreenCaptureKit multi-display capture, Retina / HiDPI HUD scaling, and Accessibility or input handling on macOS 14+.
- **Linux Wayland**: Hyprland, KDE Plasma, GNOME / portal capture, `wlr-layer-shell` HUD surfaces, and Wayland input backends (`--features wayland`).
- **Windows**: UI Automation across applications, multi-monitor DPI and active-monitor capture, WASAPI audio and headset microphones, Win32 input injection, and `handsoff doctor` checks.
- **Linux X11**: capture, XInput takeover and HUD behaviour.
- **Model routing and local inference**: OpenAI-compatible and Responses adapters, Ollama and local vision/motor pipelines, and real-world latency or protocol testing.

## Testing and reviews count as core contributions

Checking out an open PR on your own machine, running `handsoff doctor --json` and desktop checks, and posting concrete before/after observations in the PR thread is just as valuable as writing Rust code. Verified real-hardware reports directly unblock merges across macOS, Wayland compositors, and multi-monitor Windows setups.

## Contributor roles

### Triage Collaborator

Granted via GitHub's native `Triage` repository role:

- **Scope**: Label issues and PRs, help reproduce bug reports, close clear duplicates, and review or test open PRs. Does not grant push access to `main`, merge permissions, or access to release secrets.
- **Path**: Open to contributors with 2+ well-verified merged PRs or consistent, high-signal hardware testing and code reviews.

### Platform Maintainer

- **Scope**: Helps review, test, and guide PRs in a dedicated platform or subsystem area (such as macOS, Wayland/KDE/Hyprland, or Windows) after collaborating smoothly over a few weeks.
- **Safeguards**: changes reach `main` through pull requests with green cross-platform CI. Release publishing, release credentials, core safety invariants (local `Confirm` gate and physical takeover), licensing, and final roadmap decisions remain with the repository owner.

## How to get involved

Open an [issue](https://github.com/iAlias/HandsOff/issues) with your platform setup and what you would like to look after, or comment on a pull request you have tested.
