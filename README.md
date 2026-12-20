# HandsOff

**Use your computer by voice or text. HandsOff sees the screen and clicks for you.**

A single native Rust binary for Windows, Linux and macOS. No Electron, no account. It works with any model: DeepSeek, Gemini Live, Ollama, or any OpenAI-compatible API. And it plugs into Claude Code, Codex or Cursor through MCP.

HandsOff is a fork of [DeskDive](https://github.com/lymvista/DeskDive). It adds one thing that makes Windows work much better: **it clicks controls by name, not by guessing pixels.**

[Italiano](#italiano) · [Install](#install) · [Quick start](#quick-start) · [How it works](#how-it-works) · [Safety](#safety) · [MCP](#use-it-from-coding-agents-mcp) · [Credits](#credits)

---

## What HandsOff adds

**Click by name on Windows (UI Automation).** When the model asks to click "Save" or "Search field", HandsOff reads the foreground window's UI Automation tree and clicks the real control. It doesn't estimate coordinates from a downscaled screenshot. It is more precise and it costs no extra model call. When no control matches, it falls back to the vision grounder if you configured one. If you didn't, it says the control wasn't found. It never guesses.

- On by default for interactive and MCP sessions on Windows (`motor = "accessible"`).
- One cached tree walk per lookup, capped at 6,000 elements and 1.5 s.
- Password fields are never read. Only names, roles, positions and enabled state are collected.
- Matching is tested on every OS. An end-to-end test drives a real Win32 window on Windows CI.

**A ready Windows profile.** `handsoff.windows.toml` pairs DeepSeek with click-by-name.

Everything else comes from DeskDive: fast local capture and input, the click-through HUD, instant stop, the review gate for destructive actions, model routing and the MCP server.

## Install

### Windows (PowerShell)

```powershell
irm https://raw.githubusercontent.com/iAlias/handsoff/main/scripts/install.ps1 | iex
```

Binaries aren't Authenticode-signed yet. If SmartScreen asks, click **More info → Run anyway**.

### Linux or macOS

```sh
curl -fsSL https://raw.githubusercontent.com/iAlias/handsoff/main/scripts/install.sh | sh
```

On macOS, grant Screen Recording and Accessibility. See [docs/macos.md](docs/macos.md).

### From source (Rust 1.89+)

```sh
cargo install --locked --git https://github.com/iAlias/handsoff
```

Release binaries for every platform are on the [releases page](https://github.com/iAlias/handsoff/releases).

## Quick start

1. Check your setup. No key is needed.

   ```sh
   handsoff doctor
   ```

2. Save your key in `~/.config/handsoff/env`. On Windows that's `%USERPROFILE%\.config\handsoff\env`.

   ```text
   DEEPSEEK_API_KEY=sk-...
   ```

   For voice, add `GEMINI_API_KEY=...` too.

3. Run it.

   ```sh
   # Typed requests with DeepSeek (on Windows, click by name is on by default)
   handsoff run --text-only

   # Voice and screen (uses Gemini Live when GEMINI_API_KEY is set)
   handsoff run
   ```

To pick a specific model, download [`handsoff.windows.toml`](handsoff.windows.toml), set its API model id in `model =`, and run `handsoff run --text-only --config handsoff.windows.toml`.

## How it works

```
voice / text ─► brain (any LLM) ─► target ─► 1. explicit point
                     ▲                        2. UI Automation by name  (Windows)
                     │                        3. vision grounder        (optional)
                     │                                  │
              fresh screen ◄── verify ◄── safety gate ◄─┘ ─► mouse & keyboard
```

- **Brain**: plans the next action from the screen and your request.
- **Motor**: turns "click Save" into a position, trying the methods above in order.
- **Verify**: checks the screen changed as expected before the next step.

## Safety

- **Stop instantly**: touch the mouse or keyboard and HandsOff pauses.
- **Confirm before damage**: destructive clicks wait for a local **Confirm** button.
- **What leaves your computer**: screen frames and your request go only to the model you choose. With Ollama and local Whisper, nothing leaves your machine.

Start on a computer where a wrong click can't do harm, and watch the first sessions.

## Use it from coding agents (MCP)

```sh
handsoff mcp --print-config
```

Then add it to Claude Code (`.mcp.json`) or Cursor (`.cursor/mcp.json`):

```json
{ "mcpServers": { "handsoff": { "command": "/abs/path/to/handsoff", "args": ["mcp"] } } }
```

## Status

HandsOff is early software. It's tested by automated suites on Linux, macOS and Windows, but not yet on many real desktops. Please report problems in [Issues](https://github.com/iAlias/handsoff/issues).

Planned next: click by name on Linux (AT-SPI) and macOS (AX), a high-resolution zoom on the target for small controls, and replaying tasks that already worked without calling the model.

---

## Italiano

**Usa il computer a voce o scrivendo: HandsOff guarda lo schermo e clicca al posto tuo.**

È un fork di DeskDive. La novità principale è per Windows: **clicca i pulsanti per nome**, leggendo l'albero UI Automation della finestra, invece di indovinare la posizione da uno screenshot. È più preciso e non costa chiamate in più al modello. Se il pulsante non c'è, lo dice. Non tira a indovinare.

**Avvio rapido su Windows:**

1. Installa da PowerShell:
   ```powershell
   irm https://raw.githubusercontent.com/iAlias/handsoff/main/scripts/install.ps1 | iex
   ```
2. Crea il file `%USERPROFILE%\.config\handsoff\env` con dentro `DEEPSEEK_API_KEY=la-tua-chiave`.
3. Avvia:
   ```powershell
   handsoff run --text-only
   ```

Per scegliere un modello preciso, scarica [`handsoff.windows.toml`](handsoff.windows.toml), metti l'id del modello in `model =` e avvia con `--config handsoff.windows.toml`.

Per fermarlo basta muovere il mouse o premere un tasto. Le azioni distruttive chiedono sempre conferma.

---

## Credits

HandsOff is a fork of **[DeskDive](https://github.com/lymvista/DeskDive)** (MIT OR Apache-2.0). Its Windows UI Automation work follows **[Freefall](https://github.com/walidboulanouar/freefall)** (MIT). DeskDive's own credits (opendyv, open-skydive, OPENDIVE, Dexter) are kept in [NOTICE](NOTICE).

Neither HandsOff nor these projects contain code from OpenAI.

## License

MIT OR Apache-2.0, at your option. See [LICENSE-MIT](LICENSE-MIT) and [LICENSE-APACHE](LICENSE-APACHE).
