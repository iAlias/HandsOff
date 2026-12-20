---
name: handsoff
description: Install HandsOff, check desktop and model readiness, and wire HandsOff MCP tools into Claude Code, Codex, Cursor, or OpenCode without changing existing provider settings.
---

# HandsOff Setup and MCP Integration

Install the single-binary `handsoff` runtime, verify host readiness with `handsoff doctor --json`, and print a non-destructive stdio MCP configuration for your coding agent host.

## 1. Install the binary

Choose the command for the user's operating system:

- **Linux or macOS**:
  ```sh
  curl -fsSL https://raw.githubusercontent.com/iAlias/handsoff/main/scripts/install.sh | sh
  ```
- **Windows (PowerShell)**:
  ```powershell
  irm https://raw.githubusercontent.com/iAlias/handsoff/main/scripts/install.ps1 | iex
  ```
- **From source with Cargo**:
  ```sh
  cargo install --locked --git https://github.com/iAlias/handsoff
  ```

No release is published yet: on Windows use Cargo. The Linux/macOS script falls back to a Cargo build by itself.

After installation, ensure the install directory (`~/.local/bin` on Linux/macOS, `%LOCALAPPDATA%\HandsOff\bin` on Windows) is in `PATH`.

## 2. Check readiness

Run the JSON diagnostic check first so you can parse missing dependencies directly:

```sh
handsoff doctor --json
```

If any check fails, run the single-line `fix` command returned in that check entry (for example, installing `alsa-utils` for voice on Linux, or saving API keys to `~/.config/handsoff/env` with `chmod 600` rather than storing credentials in git or shell history).

## 3. Connect HandsOff as an MCP server (non-destructive)

Print the resolved local MCP snippet with the canonical binary path:

```sh
handsoff mcp --print-config
```

This outputs OpenCode's `mcp.servers.handsoff` JSON structure directly and shows the exact resolved executable path (`["/abs/path/to/handsoff", "mcp"]`). Add only the `"handsoff"` entry to your target host config:

- **OpenCode**: paste the printed `"handsoff"` entry under `"mcp": { "servers": ... }`
- **Claude Code (`.mcp.json`) / Cursor (`.cursor/mcp.json`)**: `"mcpServers": { "handsoff": { "command": "<printed_binary_path>", "args": ["mcp"] } }`
- **Codex (`~/.codex/config.toml`)**: `[mcp_servers.handsoff]` with `command = "<printed_binary_path>"` and `args = ["mcp"]`

Rules when editing host configs:
- Keep existing providers, models, and credentials untouched.
- Never overwrite global environment variables such as `ANTHROPIC_BASE_URL` or `OPENAI_BASE_URL`.
- Quote or array-encode the resolved binary path so directories containing spaces work cleanly.

## 4. Common workflows and safety behavior

- Interactive voice + screen session (uses Gemini Live if `GEMINI_API_KEY` is set): `handsoff run`
- Typed session without audio (uses DeepSeek if `DEEPSEEK_API_KEY` is set): `handsoff run --text-only`
- Custom model routes (including DeepSeek reasoning, local actions, or gateway routing): `handsoff run --config handsoff.example.toml`
- Capture and model benchmarks: `handsoff bench --output runs/bench --json`

HandsOff pauses immediately when physical mouse or keyboard input crosses the deadband, stops on double-Escape or clicking `Stop`, and blocks destructive actions (`Confirm action?`) until a user clicks `Confirm` on the desktop overlay.

To rehearse, start with `--dry-run`: nothing is clicked, typed or opened. Over MCP on Windows, `desktop_observe` returns a numbered `controls` list and `desktop_act` accepts `#3` as a query; when a name matches several controls, pick one of the numbers in the error.
