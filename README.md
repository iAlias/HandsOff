# HandsOff

**Use your computer by voice or text. HandsOff sees the screen and clicks for you.**

[![Platform](https://img.shields.io/badge/platform-Windows%20%7C%20Linux%20%7C%20macOS-0078d4)](#install)
[![Rust](https://img.shields.io/badge/Rust-1.89%2B-dea584)](https://www.rust-lang.org/)
[![Version](https://img.shields.io/badge/version-0.4.0-orange)](Cargo.toml)
[![CI](https://github.com/iAlias/HandsOff/actions/workflows/ci.yml/badge.svg)](https://github.com/iAlias/HandsOff/actions/workflows/ci.yml)
[![License](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-green)](#license)

[![Buy me a coffee](https://ko-fi.com/img/githubbutton_sm.svg)](https://ko-fi.com/ialias)

🇮🇹 [Leggi in italiano](README.it.md)

A single native Rust binary. No Electron, no account. It works with any model
(DeepSeek, Gemini Live, Ollama, any OpenAI-compatible API) and plugs into
Claude Code, Codex or Cursor through MCP.

HandsOff is a fork of [DeskDive](https://github.com/lymvista/DeskDive). Its
focus is Windows: **it clicks controls by name instead of guessing pixels**,
and it judges what a click would really press before doing it.

> [!IMPORTANT]
> Early software that moves your mouse and types on your keyboard. Start on a
> computer where a wrong click can't do harm, try [`--dry-run`](#dry-run) first,
> and watch the sessions.

---

## Contents

- [What HandsOff adds](#what-handsoff-adds)
- [Install](#install)
- [Quick start](#quick-start)
- [Free voice](#free-voice)
- [How it works](#how-it-works)
- [Instant commands](#instant-commands)
- [Safety](#safety)
- [Dry run](#dry-run)
- [Use it from coding agents (MCP)](#use-it-from-coding-agents-mcp)
- [Known limitations](#known-limitations)
- [Development](#development)
- [Credits](#credits)
- [License](#license)

---

## What HandsOff adds

The first five rows read the UI Automation tree and the settings window is a
Windows window, so those are for **Windows**. The rest works everywhere.

| Feature | What it does |
|---|---|
| **Click by name** | "Save" or "Search field" clicks the real control of the foreground window. No coordinate guessing, no extra model call. |
| **No guessing** | Two controls called "Search"? Nothing is clicked: you get the numbered candidates, and "Search button" or `#3` picks one. |
| **Forgiving names** | A one-letter typo ("Impostazoni") or a skipped "the"/"con" still matches. Short words and numbers must be exact, so "Turn on" never becomes "Turn off". |
| **Numbered controls** | Agents get a `controls` list such as `#1 button “Salva” (0.11,0.06)` and can answer with just `#1`. |
| **Contextual gate** | "OK" inside a "Delete the file?" dialog is held for **Confirm**, whether it is clicked by name, by point or with Enter. |
| **Dry run** | See what would be clicked and typed. Nothing is sent. |
| **Italian** | Destructive words, instant commands and `apri <url>`. |
| **Windows by name** | "Go back to Word" brings the open window forward, even when it is covered or minimized. If there is none, it opens the program. |
| **Settings window** | Double-click `handsoff.exe`: API keys, typing or voice, Claude Code, all in a window. No terminal. |
| **Free voice** | Speak without paying for Gemini: Parakeet transcribes on your computer and DeepSeek understands. Fetched once, about 420 MB. It keeps listening until you close the session. |
| **Status orb** | A dot at the top of the screen and nothing else: warm while it listens, cool while it works, still when it waits. Click it to type or to stop. |

Password fields are never read: only names, roles, positions and the enabled
state are collected.

`handsoff.windows.toml` is a ready profile that pairs DeepSeek with click by
name. Everything else comes from DeskDive: fast local capture and input, the
click-through HUD, instant stop, the review gate, model routing and the MCP
server.

## Install

There is **no published release yet**, so install from source. You need
[Rust 1.89+](https://rustup.rs/) (on Windows, with the Visual Studio C++ build
tools that rustup offers to install).

```sh
cargo install --locked --git https://github.com/iAlias/HandsOff
```

On Linux, voice needs `alsa-utils`; on macOS, grant Screen Recording and
Accessibility (see [docs/macos.md](docs/macos.md)).
Wayland is a build feature, see [docs/wayland.md](docs/wayland.md).

The install scripts in [`scripts/`](scripts) download a release archive and
check its SHA-256. They will work from the first release on; until then the
Linux/macOS one falls back to building with Cargo and the Windows one stops.

> [!NOTE]
> Windows **Smart App Control** blocks unsigned programs, including the ones you
> build yourself (`os error 4551`). HandsOff is not Authenticode-signed yet.

## Quick start

**On Windows, double-click `handsoff.exe`.** A window opens where you paste an API
key and choose how to talk to it: typing, speaking for free on this computer,
or speaking with Gemini Live. You can also connect Claude Code there. Nothing to type in a terminal. **Start HandsOff** then shows a
small dot at the top of the screen. In voice mode, just speak. To type, click
the dot: it opens into a bar with a text box and **Stop**, and goes back to a dot
when you press Enter. Closing the window ends the session. If your network cannot
reach the model, the window says so as soon as you press Start.

![HandsOff on screen: ready, listening, working, typing, waiting for Confirm, paused](docs/hud.png)

From a terminal, on any system:

1. Check your setup. No key is needed.

   ```sh
   handsoff doctor
   ```

2. Save your key in `~/.config/handsoff/env` (on Windows,
   `%USERPROFILE%\.config\handsoff\env`).

   ```text
   DEEPSEEK_API_KEY=sk-...
   ```

   For voice, add `GEMINI_API_KEY=...` too. With only a Gemini key, typed
   requests use Gemini as well. That helps where DeepSeek's sites are blocked
   by the network: the settings window tells you when it cannot reach one.

3. Run it.

   ```sh
   # Typed requests with DeepSeek, or Gemini if that is the only key
   # (click by name is on by default on Windows)
   handsoff run --text-only

   # Voice and screen (uses Gemini Live when GEMINI_API_KEY is set)
   handsoff run
   ```

**"Paused — you have control"** appears when you type your commands or speak with
Gemini Live, and has two causes. You touched the mouse or keyboard while it was
working, which is meant to pause it: press Resume. Or the model failed, and the
reason is printed just before: `HTTP 401` or "check the API key" is a key the
provider rejects, "out of credit" is an account with no balance (Gemini Live and
DeepSeek both bill ahead), "cannot be reached" is a network that blocks the
provider: turn your VPN on, or off. In the settings window the reason appears in
the log box, and the window comes back if it was minimized. With the
[free voice](#free-voice) a session does not pause: it says why and keeps listening.

To pick a specific model, download
[`handsoff.windows.toml`](handsoff.windows.toml), set its API model id in
`model =`, and run `handsoff run --text-only --config handsoff.windows.toml`.

## Free voice

**I speak, free** in the settings window needs only the DeepSeek key. The first
time you press Start, it downloads whisper.cpp's program (9 MB, from its GitHub
release) and NVIDIA's Parakeet model (416 MB, from Hugging Face) into
`~/.config/handsoff/voice`. Both are checked against a SHA-256 written into the
program before anything runs, and a file that does not match is deleted. There is
no server: the program reads one sentence at a time and ends with the session.
Your voice stays on the computer: DeepSeek gets the text, as it does for typed
commands.

**The session listens until you close it.** An error, an unplugged microphone or a
hand on the mouse does not make it deaf: it says what happened and goes on.

| You say | What happens |
|---|---|
| `never mind`, `stop it` (`fermati`, `basta`, `lascia stare`) | It drops what it is doing. `stop` and `cancel` do the same while it works. |
| `yes`, `confirm` | It does what it asked you to confirm, if the window and the control are still the same. |
| `no`, `cancel`, or another request | It does not. |
| "Go to the…" and a pause | It waits for the rest of the sentence. |
| "Open YouTube", then "and search for Queen" | One request, if it had not begun yet. |

While it is thinking you can use the mouse and the keyboard. If you touch them once
it has begun to act, it stops, says so in the log and goes back to listening. Knocks
and hums are dropped, and a sound that is not words does not interrupt the work in
progress. A site or name heard wrong is corrected by DeepSeek from its sound, so
"fatto cotidiano punto it" still opens `ilfattoquotidiano.it`. Answers are read aloud
by the Windows voice of your display language. The microphone is off while an answer
plays and for half a second after it, so HandsOff does not take its own voice for a
command.

> [!NOTE]
> There is no wake word: while the session is open, any sentence said in the room is
> a command, another person's or the TV's too.

It listens for the language of Windows, Italian or English. Parakeet knows 25
European languages: for another one put `language = "es"`, or `auto`, in
`~/.config/handsoff/settings.toml`. For a language it does not know, or from a
terminal, point the session at any OpenAI-compatible transcriber, such as
whisper.cpp's server:
`HANDSOFF_STT_ENDPOINT=http://127.0.0.1:8080/v1 handsoff run`.

## How it works

```mermaid
flowchart LR
    A[voice / text / MCP] --> B[brain: any LLM]
    B --> C{target}
    C -->|point| D
    C -->|name or #number| U[UI Automation<br/>Windows] --> D
    C -->|name, not in the tree| V[vision grounder<br/>optional] --> D
    D[safety gate] -->|held| H[Confirm on the HUD] --> E
    D -->|allowed| E[mouse and keyboard]
    E --> F[verify on a fresh screen] --> B
```

- **Brain** plans the next action from the screen and your request.
- **Motor** turns "click Save" into a position. If nothing matches and no vision
  grounder is configured, it says so. It never guesses.
- **Verify** checks that the screen changed as expected before the next step.

## Instant commands

These run locally, without calling a model. Tabs, history, reload, select all,
find, top and bottom of the page and full screen act only when a browser is
focused (Edge, Chrome, Firefox, Brave, Opera, Vivaldi). The Italian phrases are
recognized even when heard a little wrong: "Scorin basso" is `scorri in basso`.

| English | Italiano |
|---|---|
| `scroll up` / `scroll down` | `scorri su` / `scorri giù` (also with a number: `scorri giù 5`), `scorri in basso` |
| `page up` / `page down` | `pagina su` / `pagina giù` |
| `top of the page` / `bottom of the page` | `vai in cima` / `vai in fondo` |
| `next tab` / `previous tab` | `scheda successiva` / `scheda precedente` |
| `new tab` / `close tab` / `reopen tab` | `nuova scheda` / `chiudi la scheda` / `riapri la scheda` |
| `back` / `forward` | `indietro` / `avanti` |
| `reload` | `ricarica`, `aggiorna la pagina` |
| `select all` | `seleziona tutto` |
| `find` | `cerca nella pagina` |
| `clear screen` | `pulisci lo schermo` |
| `open https://…` | `apri https://…` |
| `open the browser` (the default one) | `apri il browser` |
| `full screen` / `exit full screen` | `metti a schermo intero` / `esci dallo schermo intero` |

## Safety

- **Stop instantly**: touch the mouse or keyboard while it acts and HandsOff stops.
  With the free voice, "never mind" does it too. Escape twice, or the dot and then **Stop**, ends the session, and the dot leaves the
  screen. Escape twice stops every HandsOff session, Claude Code's included.
- **Confirm before damage**: a held action waits for a physical click on
  **Confirm** on the HUD, and is dropped after 10 seconds. With the free voice a
  "yes" said to the microphone counts too, within 20 seconds. No MCP request or
  model reply can confirm it.

| Held for Confirm | Where |
|---|---|
| The request or the target label says delete, send, pay, publish, uninstall, overwrite… (or elimina, invia, paga, pubblica, disinstalla, sovrascrivi…) | Everywhere |
| The control under a clicked point, or the one a name or `#number` resolves to, is destructive | Windows |
| Enter or Space on a focused destructive control | Windows |
| OK, Yes, Continue, Sì, Procedi… in a window whose text is destructive or says it cannot be undone | Windows |

- **What leaves your computer**: screen frames and your request go only to the
  model you choose. With Ollama and the free voice, nothing leaves your machine.

The gate matches words. It is a floor, not a guarantee: see
[Known limitations](#known-limitations).

## Dry run

```sh
handsoff --dry-run run --text-only
handsoff mcp --dry-run
```

Planned actions show on the HUD and on stderr, and nothing is sent:

```text
dry run: Left click x1 at (801, 504) on button “Salva”
```

Typed text is logged only as its length. Applications and links are not opened:
the attempt is written down and the model is told that nothing opened. In the
settings window, a rehearsal keeps the window in sight and lists what it would
have done. **If HandsOff understands you but nothing opens, check that the dry
run is not ticked.**

## Use it from coding agents (MCP)

```sh
handsoff mcp --print-config
```

Then add it to Claude Code (`.mcp.json`) or Cursor (`.cursor/mcp.json`):

```json
{ "mcpServers": { "handsoff": { "command": "/abs/path/to/handsoff", "args": ["mcp"] } } }
```

On Windows, `desktop_observe` returns the numbered `controls` of the foreground
window along with the screenshot, and `desktop_act` accepts `#3` as a query. A
number is refused if that control has moved or gone.

## Known limitations

- Click by name, numbered controls and the control-aware rows of the gate work
  on Windows only. On Linux and macOS the gate judges the words of the request.
- The gate knows English and Italian words. An icon with no name, a question
  worded another way ("Are you really sure?") or a target only the vision
  grounder can find is judged on less.
- The gate reads the window when the action is requested. If UI Automation fails
  or takes longer than 1.5 s, the action is judged on what the request says.
- The window text is read for the whole foreground window, so an "OK" may be
  held because of an unrelated line. That errs on the side of asking.
- A lookup takes tens to a couple of hundred milliseconds in ordinary apps, and
  can reach the 1.5 s limit on very large web pages.
- The numbered list is given to MCP clients. The built-in `run` brain sees
  numbers only when a name is ambiguous.
- The settings window is Windows only. Elsewhere, use the command line.
- API keys are kept as plain text in `~/.config/handsoff/env`, protected only
  by your user profile, as before. The window edits that same file.
- "Connect to Claude Code" runs `claude mcp add --scope user` for you. It needs
  the `claude` command, and it records the path of this `handsoff.exe`: connect
  again if you move it.
- The window is about 640 logical pixels tall, which does not fit a 1080p
  screen scaled above 150%.
- The free voice is set up by the Windows window only. It transcribes on the
  CPU, and a noisy room or a one-word command can be misheard. It holds about
  420 MB of memory while it listens.
- The dot cannot be dragged yet: move it down with `--hud-top-offset`. It does not
  follow your voice level.
- Not yet tried on many real desktops. Binaries are not Authenticode-signed.

Planned: click by name on Linux (AT-SPI) and macOS (AX), and replaying tasks
that already worked without calling the model.

## Development

```sh
cargo fmt --all --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo deny check
```

The matcher is tested on trees recorded from Explorer, Edge, Calculator and Word
(names, roles and positions only) and with property tests; on Windows CI a test
drives a real Win32 window. Every `unsafe` block says why it is sound.

See [CONTRIBUTING.md](CONTRIBUTING.md), [docs/RELEASING.md](docs/RELEASING.md)
and [SECURITY.md](SECURITY.md). A second maintainer for Windows is very welcome:
see [GOVERNANCE.md](GOVERNANCE.md).

## Credits

HandsOff is a fork of **[DeskDive](https://github.com/lymvista/DeskDive)**
(MIT OR Apache-2.0). Its Windows UI Automation, numbered controls and dry run
follow ideas from **[Freefall](https://github.com/walidboulanouar/freefall)**
(MIT). DeskDive's own credits (opendyv, open-skydive, OPENDIVE, Dexter) are kept
in [NOTICE](NOTICE). Neither HandsOff nor these projects contain code from
OpenAI.

The free voice uses **[whisper.cpp](https://github.com/ggml-org/whisper.cpp)** (MIT)
and NVIDIA's **[Parakeet TDT 0.6b v3](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3)**
(CC-BY-4.0), [converted by ggml-org](https://huggingface.co/ggml-org/parakeet-GGUF).

## License

[MIT](LICENSE-MIT) OR [Apache-2.0](LICENSE-APACHE), at your option © 2026 iAlias
and the DeskDive contributors.
