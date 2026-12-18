# Linux Wayland and X11 Guide

On Linux, HandsOff detects your display server automatically and checks that it actually answers, so a Wayland desktop that also exposes XWayland is recognized cleanly. Run `handsoff doctor` to inspect what was detected and why.

## Session selection and prompts

In rare ambiguous cases (such as a nested compositor), an interactive terminal asks once and remembers your choice if you answer `y` to `"Remember this choice?"`. In non-interactive contexts (pipes, or `handsoff mcp` where stdin carries JSON-RPC), HandsOff uses what the session declares and logs the chosen backend and override options.

Passing an unrecognized value in `HANDSOFF_SESSION`, or naming a session with `--session` or `HANDSOFF_SESSION` that cannot start, returns an explicit error. `handsoff mcp` and `handsoff run --headless` can still start without desktop actions when no display backend is usable, logging why desktop control is unavailable.

```sh
handsoff run --session wayland                  # choose explicitly (also: --session x11)
HANDSOFF_SESSION=x11 handsoff run               # override from environment
handsoff run --forget-session                   # clear a remembered choice
handsoff mcp --print-config --session wayland   # keep --session in the printed MCP command
```

## Native Wayland status (`--features wayland`)

Native Wayland support is in active development behind the `wayland` Cargo feature:

```sh
cargo install --locked --features wayland --git https://github.com/iAlias/handsoff
```

Current native Wayland capabilities:

- **Screen capture**: Supported via `grim` on wlroots compositors (such as Sway and Hyprland) and via KWin's `org.kde.KWin.ScreenShot2` interface on KDE Plasma (with `spectacle` as a startup or runtime fallback). KDE captures each output at its native pixel resolution and reports its real scale factor.
- **KDE Plasma registration**: Run `handsoff register` once (or `handsoff register --overwrite` to update an existing entry while keeping unrelated keys) so KWin authorizes `ScreenShot2` in `~/.local/share/applications/handsoff.desktop`. `handsoff doctor` checks whether the entry is present without modifying it.
- **Read-only safety guardrail**: Native Wayland pointer/keyboard injection and native Wayland HUD rendering are not merged on `main` yet (slated for `v0.4.0`). Because HandsOff cannot show a local `Confirm` overlay or let physical input take back control on native Wayland without input control, sessions without input support refuse desktop-mutating actions (clicks, typing, opening URLs, launching apps, and focusing windows) and allow only screen observation, annotation, waiting, and stopping.

Until native Wayland HUD and input support ship, Wayland desktops that provide XWayland continue to use XWayland by default (`handsoff doctor` reports which path is active). Pass `--session wayland` to test native Wayland capture directly.
