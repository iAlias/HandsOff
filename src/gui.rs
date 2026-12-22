//! The window shown when HandsOff is opened with a double-click: the keys, how
//! to use it, Claude Code, and a button that starts a session. Everything it
//! decides goes through `handsoff::settings`; the session itself runs in a
//! child process (this program again, with `run`), so a crash or a Stop there
//! never takes the window with it.
use std::{
    cell::{Cell, RefCell},
    io::{BufRead, BufReader},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, ExitCode, Stdio},
    ptr::{null, null_mut},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use crate::whisper;
use handsoff::{
    models::routing::{TRANSCRIBER_ENV, credential_present},
    settings::{self, DEEPSEEK_KEY, Engine, GEMINI_KEY, Problem, Settings},
    ui_copy::STATUS_PAUSED,
};
use windows_sys::{
    Win32::{
        Foundation::{HWND, INVALID_HANDLE_VALUE, LPARAM, LRESULT, RECT, WPARAM},
        Globalization::GetUserDefaultUILanguage,
        Graphics::Gdi::{
            COLOR_BTNFACE, CreateFontW, DeleteObject, HFONT, InvalidateRect, UpdateWindow,
        },
        System::{
            ApplicationInstallationAndServicing::{ACTCTXW, ActivateActCtx, CreateActCtxW},
            Console::{FreeConsole, GetConsoleProcessList},
            DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData},
            LibraryLoader::GetModuleHandleW,
            Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
        },
        UI::{
            Controls::Dialogs::{GetOpenFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OPENFILENAMEW},
            HiDpi::{
                AdjustWindowRectExForDpi, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
                GetDpiForWindow, SetThreadDpiAwarenessContext,
            },
            Input::KeyboardAndMouse::{EnableWindow, SetFocus},
            Shell::ShellExecuteW,
            WindowsAndMessaging::*,
        },
    },
    core::w,
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const CF_UNICODETEXT: u32 = 13;
const LANG_ITALIAN: u16 = 0x10;
const BST_CHECKED: usize = 1;
const EM_SETSEL: u32 = 0x00b1;
const EM_SCROLLCARET: u32 = 0x00b7;
const EM_SETPASSWORDCHAR: u32 = 0x00cc;
const SS_LEFT: i32 = 0;
/// Posted by helper threads after they queue an `Event`.
const WM_EVENT: u32 = WM_APP + 1;
/// A session that is still alive after this long is really running, so the
/// window can step aside; one that fails fast stays to say why.
const STEP_ASIDE: Duration = Duration::from_millis(1500);

const ID_DEEPSEEK: i32 = 101;
const ID_GEMINI: i32 = 102;
const ID_SHOW_KEYS: i32 = 103;
const ID_GET_DEEPSEEK: i32 = 104;
const ID_GET_GEMINI: i32 = 105;
const ID_TYPING: i32 = 106;
const ID_VOICE: i32 = 107;
const ID_DRY_RUN: i32 = 108;
const ID_CLAUDE: i32 = 109;
const ID_COPY: i32 = 110;
const ID_CONFIG: i32 = 111;
const ID_BROWSE: i32 = 112;
const ID_LOG: i32 = 113;
const ID_START: i32 = 114;
const ID_STOP: i32 = 115;
const ID_VOICE_GEMINI: i32 = 116;
const ID_OK: i32 = 1;

struct Text {
    /// The system language as the voice engine names it.
    lang: &'static str,
    subtitle: &'static str,
    keys: &'static str,
    deepseek: &'static str,
    gemini: &'static str,
    get_key: &'static str,
    show_keys: &'static str,
    keys_note: &'static str,
    usage: &'static str,
    typing: &'static str,
    voice: &'static str,
    voice_gemini: &'static str,
    dry_run: &'static str,
    agents: &'static str,
    agents_note: &'static str,
    claude: &'static str,
    copy: &'static str,
    advanced: &'static str,
    config: &'static str,
    browse: &'static str,
    start: &'static str,
    stop: &'static str,
    autosave: &'static str,
    first_run: &'static str,
    need_key: &'static str,
    need_deepseek: &'static str,
    preparing: &'static str,
    downloading_engine: &'static str,
    downloading_model: &'static str,
    voice_failed: &'static str,
    cancelled: &'static str,
    need_gemini: &'static str,
    unreachable: &'static str,
    heard: &'static str,
    rehearsed: &'static str,
    paused: &'static str,
    dry_run_on: &'static str,
    started_typing: &'static str,
    started_voice: &'static str,
    ended: &'static str,
    failed: &'static str,
    claude_ok: &'static str,
    claude_missing: &'static str,
    claude_failed: &'static str,
    copied: &'static str,
    not_saved: &'static str,
    not_started: &'static str,
}

const ITALIAN: Text = Text {
    lang: "it",
    subtitle: "Usa il computer a voce o scrivendo. HandsOff guarda lo schermo e clicca per te.",
    keys: "Chiavi API",
    deepseek: "DeepSeek: comandi scritti e voce gratuita",
    gemini: "Gemini (facoltativa): voce a pagamento",
    get_key: "Ottieni una chiave",
    show_keys: "Mostra le chiavi",
    keys_note: "Restano su questo computer e vanno solo al modello che scegli.",
    usage: "Come lo usi",
    typing: "Scrivo i comandi",
    voice: "Parlo, gratis (Whisper sul computer + DeepSeek)",
    voice_gemini: "Parlo con Gemini Live (a pagamento)",
    dry_run: "Prova: mostra cosa farebbe, senza cliccare niente",
    agents: "Claude Code e altri agenti (MCP)",
    agents_note: "Lascia che Claude Code, Codex o Cursor usino il computer tramite HandsOff.",
    claude: "Collega a Claude Code",
    copy: "Copia la configurazione",
    advanced: "Avanzate",
    config: "File di configurazione dei modelli (facoltativo), per Ollama o altre API",
    browse: "Sfoglia…",
    start: "Avvia HandsOff",
    stop: "Ferma",
    autosave: "Le impostazioni si salvano da sole.",
    first_run: "Per iniziare inserisci la chiave DeepSeek, poi premi Avvia. Gemini serve solo per la voce a pagamento.",
    need_key: "Manca la chiave: per scrivere i comandi serve DeepSeek o Gemini. Inseriscine una qui sopra.",
    need_deepseek: "Manca la chiave DeepSeek: capisce i comandi, anche quelli a voce. Inseriscila qui sopra.",
    preparing: "Preparo la voce gratuita. La prima volta scarico circa 200 MB, poi parte subito.",
    downloading_engine: "Scarico il motore vocale: {}%",
    downloading_model: "Scarico il modello vocale: {}%",
    voice_failed: "Non sono riuscito a preparare la voce gratuita: {}",
    cancelled: "Annullato.",
    need_gemini: "Manca la chiave Gemini: serve per la voce. Inseriscila qui sopra.",
    unreachable: "Da questa rete non riesco a raggiungere {}: potrebbe essere bloccato dal provider, dal router o da una VPN. Prova un'altra rete, oppure usa una chiave Gemini, che funziona anche per scrivere.",
    heard: "Ho sentito: {}",
    rehearsed: "Prova, non eseguito: {}",
    paused: "In pausa: hai usato il mouse o la tastiera, oppure c'è stato un errore. Per continuare premi Resume, accanto al pallino in alto.",
    dry_run_on: "PROVA ATTIVA: non apro e non clicco niente, scrivo qui cosa farei. Per usarlo davvero premi Ferma, togli la spunta a Prova e riavvia.",
    started_typing: "In esecuzione. Clicca il pallino in alto sullo schermo per scrivere un comando. Per fermarlo premi Esc due volte.",
    started_voice: "In ascolto: parla. Clicca il pallino in alto se vuoi scrivere. Per fermarlo premi Esc due volte.",
    ended: "Sessione terminata.",
    failed: "La sessione si è interrotta (codice {}).",
    claude_ok: "Collegato a Claude Code. Se è aperto, riavvialo per vedere HandsOff.",
    claude_missing: "Non trovo Claude Code su questo computer. Ho copiato la configurazione: incollala nel file .mcp.json del tuo agente.",
    claude_failed: "Non sono riuscito a collegarlo: {}",
    copied: "Configurazione copiata. Incollala nel file .mcp.json di Claude Code, Cursor o Codex.",
    not_saved: "Non sono riuscito a salvare: {}",
    not_started: "Non sono riuscito ad avviare HandsOff: {}",
};

const ENGLISH: Text = Text {
    lang: "en",
    subtitle: "Use your computer by voice or text. HandsOff sees the screen and clicks for you.",
    keys: "API keys",
    deepseek: "DeepSeek: typed commands and free voice",
    gemini: "Gemini (optional): paid voice",
    get_key: "Get a key",
    show_keys: "Show the keys",
    keys_note: "They stay on this computer and go only to the model you choose.",
    usage: "How you use it",
    typing: "I type commands",
    voice: "I speak, free (Whisper on this computer + DeepSeek)",
    voice_gemini: "I speak with Gemini Live (paid)",
    dry_run: "Rehearsal: show what it would do, click nothing",
    agents: "Claude Code and other agents (MCP)",
    agents_note: "Let Claude Code, Codex or Cursor use the computer through HandsOff.",
    claude: "Connect to Claude Code",
    copy: "Copy the configuration",
    advanced: "Advanced",
    config: "Model configuration file (optional), for Ollama or other APIs",
    browse: "Browse…",
    start: "Start HandsOff",
    stop: "Stop",
    autosave: "Settings are saved automatically.",
    first_run: "To begin, enter your DeepSeek key, then press Start. Gemini is only for the paid voice.",
    need_key: "The key is missing: typing commands needs DeepSeek or Gemini. Enter one above.",
    need_deepseek: "The DeepSeek key is missing: it understands the commands, spoken ones too. Enter it above.",
    preparing: "Preparing the free voice. The first time it downloads about 200 MB, then it starts at once.",
    downloading_engine: "Downloading the voice engine: {}%",
    downloading_model: "Downloading the voice model: {}%",
    voice_failed: "Could not prepare the free voice: {}",
    cancelled: "Cancelled.",
    need_gemini: "The Gemini key is missing: it is needed for voice. Enter it above.",
    unreachable: "This network cannot reach {}: it may be blocked by the provider, the router or a VPN. Try another network, or use a Gemini key, which also works for typing.",
    heard: "Heard: {}",
    rehearsed: "Dry run, not done: {}",
    paused: "Paused: you used the mouse or keyboard, or something failed. To go on, press Resume beside the dot at the top.",
    dry_run_on: "DRY RUN IS ON: nothing is opened or clicked, what would happen is written here. To use it for real press Stop, untick the dry run and start again.",
    started_typing: "Running. Click the dot at the top of the screen to type a command. To stop, press Esc twice.",
    started_voice: "Listening: speak. Click the dot at the top to type instead. To stop, press Esc twice.",
    ended: "Session ended.",
    failed: "The session stopped (code {}).",
    claude_ok: "Connected to Claude Code. If it is open, restart it to see HandsOff.",
    claude_missing: "Claude Code was not found on this computer. The configuration is copied: paste it into your agent's .mcp.json file.",
    claude_failed: "Could not connect it: {}",
    copied: "Configuration copied. Paste it into the .mcp.json file of Claude Code, Cursor or Codex.",
    not_saved: "Could not save: {}",
    not_started: "Could not start HandsOff: {}",
};

fn text() -> &'static Text {
    // SAFETY: takes no arguments.
    if unsafe { GetUserDefaultUILanguage() } & 0x3ff == LANG_ITALIAN {
        &ITALIAN
    } else {
        &ENGLISH
    }
}

enum Event {
    Line(String),
    /// An error the session wrote: worth bringing the window back for.
    Problem(String),
    Running,
    Ended(Option<i32>),
    Claude(Result<String, String>),
    /// The free voice engine is up, or why it is not.
    Voice(Settings, Result<Prepared, String>),
}

/// A voice engine that is listening, and where.
struct Prepared {
    server: Child,
    port: u16,
}

type Queue = Arc<Mutex<Vec<Event>>>;

fn post(window: isize, queue: &Queue, event: Event) {
    queue.lock().unwrap().push(event);
    // SAFETY: posting to a window that has since closed just fails.
    unsafe { PostMessageW(window as HWND, WM_EVENT, 0, 0) };
}

struct Session {
    child: Arc<Mutex<Child>>,
    /// Held open: the session reads it, and quits when it closes.
    _stdin: ChildStdin,
    stopping: Arc<AtomicBool>,
    /// The free voice engine, which lives and dies with the session.
    server: Option<Arc<Mutex<Child>>>,
}

enum Kind {
    Label,
    Title,
    Group,
    Edit { secret: bool },
    Log,
    Check,
    Radio { first: bool },
    Button { default: bool },
}

struct Spec {
    id: i32,
    kind: Kind,
    text: &'static str,
    /// Logical pixels, at 96 dpi.
    rect: (i32, i32, i32, i32),
}

fn specs(t: &'static Text) -> Vec<Spec> {
    use Kind::*;
    let s = |id, kind, text, x, y, w, h| Spec {
        id,
        kind,
        text,
        rect: (x, y, w, h),
    };
    vec![
        s(0, Title, "HandsOff", 16, 10, 508, 26),
        s(0, Label, t.subtitle, 16, 38, 508, 18),
        s(0, Group, t.keys, 16, 64, 508, 148),
        s(0, Label, t.deepseek, 30, 84, 330, 16),
        s(ID_DEEPSEEK, Edit { secret: true }, "", 30, 102, 330, 22),
        s(
            ID_GET_DEEPSEEK,
            Button { default: false },
            t.get_key,
            370,
            101,
            142,
            24,
        ),
        s(0, Label, t.gemini, 30, 130, 330, 16),
        s(ID_GEMINI, Edit { secret: true }, "", 30, 148, 330, 22),
        s(
            ID_GET_GEMINI,
            Button { default: false },
            t.get_key,
            370,
            147,
            142,
            24,
        ),
        s(ID_SHOW_KEYS, Check, t.show_keys, 30, 176, 300, 18),
        s(0, Label, t.keys_note, 30, 194, 478, 16),
        s(0, Group, t.usage, 16, 220, 508, 108),
        s(ID_TYPING, Radio { first: true }, t.typing, 30, 240, 470, 20),
        s(ID_VOICE, Radio { first: false }, t.voice, 30, 262, 470, 20),
        s(
            ID_VOICE_GEMINI,
            Radio { first: false },
            t.voice_gemini,
            30,
            284,
            470,
            20,
        ),
        s(ID_DRY_RUN, Check, t.dry_run, 30, 306, 470, 18),
        s(0, Group, t.agents, 16, 336, 508, 86),
        s(0, Label, t.agents_note, 30, 356, 478, 30),
        s(
            ID_CLAUDE,
            Button { default: false },
            t.claude,
            30,
            388,
            230,
            26,
        ),
        s(
            ID_COPY,
            Button { default: false },
            t.copy,
            270,
            388,
            238,
            26,
        ),
        s(0, Group, t.advanced, 16, 430, 508, 66),
        s(0, Label, t.config, 30, 448, 478, 16),
        s(ID_CONFIG, Edit { secret: false }, "", 30, 466, 370, 22),
        s(
            ID_BROWSE,
            Button { default: false },
            t.browse,
            410,
            465,
            98,
            24,
        ),
        s(ID_LOG, Log, "", 16, 506, 508, 64),
        s(
            ID_START,
            Button { default: true },
            t.start,
            16,
            580,
            330,
            32,
        ),
        s(
            ID_STOP,
            Button { default: false },
            t.stop,
            356,
            580,
            168,
            32,
        ),
        s(0, Label, t.autosave, 16, 618, 508, 16),
    ]
}

const FRAME: WINDOW_STYLE = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;

/// Window size without the frame, in logical pixels.
const CLIENT: (i32, i32) = (540, 644);

/// What was last written, so closing an untouched window writes nothing.
#[derive(Default, PartialEq)]
struct Saved {
    settings: Settings,
    deepseek: String,
    gemini: String,
}

struct App {
    hwnd: Cell<HWND>,
    t: &'static Text,
    dir: PathBuf,
    controls: RefCell<Vec<HWND>>,
    fonts: RefCell<Vec<HFONT>>,
    saved: RefCell<Saved>,
    session: RefCell<Option<Session>>,
    log: RefCell<Vec<String>>,
    queue: Queue,
    steady: Cell<bool>,
    /// Set while the free voice is being fetched or started: Stop cancels it.
    preparing: RefCell<Option<Arc<AtomicBool>>>,
    /// Holds the voice engine, so a window that dies takes it along.
    job: Option<Arc<whisper::Job>>,
}

// Small safe wrappers. Each says why its one unsafe call is sound.

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn send(h: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: `h` is a control of this window, and the messages sent here carry plain integers.
    unsafe { SendMessageW(h, message, w, l) }
}

fn set_text(h: HWND, text: &str) {
    let text = wide(text);
    // SAFETY: `text` is NUL-terminated and outlives the call.
    unsafe { SetWindowTextW(h, text.as_ptr()) };
}

fn get_text(h: HWND) -> String {
    // SAFETY: the buffer is one unit longer than the text Windows reported, and is passed with its length.
    unsafe {
        let mut buffer = vec![0u16; GetWindowTextLengthW(h).max(0) as usize + 1];
        let n = GetWindowTextW(h, buffer.as_mut_ptr(), buffer.len() as i32);
        String::from_utf16_lossy(&buffer[..n.max(0) as usize])
    }
}

fn enable(h: HWND, on: bool) {
    // SAFETY: `h` is a control of this window.
    unsafe { EnableWindow(h, i32::from(on)) };
}

fn checked(h: HWND) -> bool {
    send(h, BM_GETCHECK, 0, 0) == BST_CHECKED as isize
}

/// Fetch what the free voice needs, start it, and wait until it listens.
fn start_voice(
    dir: &Path,
    language: &str,
    progress: &dyn Fn(whisper::Step, u8),
    cancel: &AtomicBool,
    job: Option<&whisper::Job>,
) -> Result<Prepared, String> {
    let engine = whisper::ensure(dir, progress, cancel)?;
    let port = whisper::free_port().map_err(|e| e.to_string())?;
    let mut server = whisper::serve(&engine, language, port).map_err(|e| e.to_string())?;
    if let Some(job) = job {
        let _ = job.adopt(&server);
    }
    match whisper::wait_ready(&mut server, port, Duration::from_secs(90), cancel) {
        Ok(()) => Ok(Prepared { server, port }),
        Err(error) => {
            let _ = server.kill();
            Err(error)
        }
    }
}

fn open(window: HWND, target: &str) {
    let (url, verb) = (wide(target), wide("open"));
    // SAFETY: both strings are NUL-terminated and outlive the call; the rest are null.
    unsafe {
        ShellExecuteW(
            window,
            verb.as_ptr(),
            url.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        );
    }
}

fn copy_to_clipboard(window: HWND, text: &str) -> bool {
    let units = wide(text);
    let bytes = units.len() * 2;
    // SAFETY: the global block is sized for `units`, locked only while it is
    // written, and handed to the clipboard, which owns it after SetClipboardData
    // succeeds; on failure it is left to the process, which is harmless here.
    unsafe {
        if OpenClipboard(window) == 0 {
            return false;
        }
        EmptyClipboard();
        let block = GlobalAlloc(GMEM_MOVEABLE, bytes);
        let mut ok = false;
        if !block.is_null() {
            let target = GlobalLock(block).cast::<u16>();
            if !target.is_null() {
                std::ptr::copy_nonoverlapping(units.as_ptr(), target, units.len());
                GlobalUnlock(block);
                ok = !SetClipboardData(CF_UNICODETEXT, block).is_null();
            }
        }
        CloseClipboard();
        ok
    }
}

/// A file chosen in the system's open dialog, or `None` if it was cancelled.
fn choose_file(owner: HWND) -> Option<String> {
    let filter = "TOML\0*.toml\0*.*\0*.*\0\0"
        .encode_utf16()
        .collect::<Vec<u16>>();
    let mut file = [0u16; 520];
    // SAFETY: the structure is zeroed and then given its size and the buffers
    // it points at, which all outlive the call.
    unsafe {
        let mut dialog: OPENFILENAMEW = std::mem::zeroed();
        dialog.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        dialog.hwndOwner = owner;
        dialog.lpstrFilter = filter.as_ptr();
        dialog.lpstrFile = file.as_mut_ptr();
        dialog.nMaxFile = file.len() as u32;
        dialog.Flags = OFN_EXPLORER | OFN_FILEMUSTEXIST;
        if GetOpenFileNameW(&mut dialog) == 0 {
            return None;
        }
    }
    let end = file.iter().position(|&c| c == 0)?;
    Some(String::from_utf16_lossy(&file[..end]))
}

/// Give the standard controls the current look (rounded buttons, themed boxes).
/// Without this they come out as in Windows 95, unless a manifest asks for it.
fn use_visual_styles() {
    const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0"><dependency><dependentAssembly><assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/></dependentAssembly></dependency></assembly>"#;
    let path = std::env::temp_dir().join(format!("handsoff-{}.manifest", std::process::id()));
    if std::fs::write(&path, MANIFEST).is_err() {
        return;
    }
    let source = wide(&path.display().to_string());
    // SAFETY: the structure is zeroed and then given its size and a NUL-terminated
    // path that outlives the call. The context stays active for the whole run.
    unsafe {
        let mut context: ACTCTXW = std::mem::zeroed();
        context.cbSize = std::mem::size_of::<ACTCTXW>() as u32;
        context.lpSource = source.as_ptr();
        let handle = CreateActCtxW(&context);
        if handle != INVALID_HANDLE_VALUE {
            let mut cookie = 0usize;
            ActivateActCtx(handle, &mut cookie);
        }
    }
    let _ = std::fs::remove_file(path);
}

fn find_claude() -> Option<PathBuf> {
    let mut places: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect())
        .unwrap_or_default();
    if let Some(home) = std::env::home_dir() {
        places.push(home.join(".local/bin"));
    }
    places
        .iter()
        .flat_map(|dir| ["claude.exe", "claude.cmd", "claude.bat"].map(|name| dir.join(name)))
        .find(|candidate| candidate.is_file())
}

fn run_claude(claude: &PathBuf, args: &[String]) -> Result<String, String> {
    let output = Command::new(claude)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| e.to_string())?;
    let mut said = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    said.push_str(String::from_utf8_lossy(&output.stderr).trim());
    if output.status.success() {
        Ok(said)
    } else {
        Err(said.chars().take(300).collect())
    }
}

impl App {
    fn control(&self, id: i32) -> HWND {
        // SAFETY: `hwnd` is this window; a missing id gives a null handle.
        unsafe { GetDlgItem(self.hwnd.get(), id) }
    }

    fn say(&self, line: &str) {
        let mut log = self.log.borrow_mut();
        log.push(line.to_owned());
        let excess = log.len().saturating_sub(200);
        log.drain(..excess);
        let shown = log.join("\r\n");
        drop(log);
        let h = self.control(ID_LOG);
        set_text(h, &shown);
        let end = shown.encode_utf16().count() as isize;
        send(h, EM_SETSEL, end as usize, end);
        send(h, EM_SCROLLCARET, 0, 0);
    }

    fn create(&self) {
        let mut made = Vec::new();
        for spec in specs(self.t) {
            let (class, mut style, ex) = match spec.kind {
                Kind::Label | Kind::Title => (w!("STATIC"), SS_LEFT as u32, 0),
                Kind::Group => (w!("BUTTON"), BS_GROUPBOX as u32, 0),
                Kind::Edit { secret } => (
                    w!("EDIT"),
                    (ES_AUTOHSCROLL | if secret { ES_PASSWORD } else { 0 }) as u32 | WS_TABSTOP,
                    WS_EX_CLIENTEDGE,
                ),
                Kind::Log => (
                    w!("EDIT"),
                    (ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL) as u32 | WS_VSCROLL | WS_TABSTOP,
                    WS_EX_CLIENTEDGE,
                ),
                Kind::Check => (w!("BUTTON"), BS_AUTOCHECKBOX as u32 | WS_TABSTOP, 0),
                Kind::Radio { first } => (
                    w!("BUTTON"),
                    BS_AUTORADIOBUTTON as u32 | WS_TABSTOP | if first { WS_GROUP } else { 0 },
                    0,
                ),
                Kind::Button { default } => (
                    w!("BUTTON"),
                    (if default {
                        BS_DEFPUSHBUTTON
                    } else {
                        BS_PUSHBUTTON
                    }) as u32
                        | WS_TABSTOP,
                    0,
                ),
            };
            style |= WS_CHILD | WS_VISIBLE;
            let label = wide(spec.text);
            // SAFETY: the class names are static, the text is NUL-terminated and
            // outlives the call, and `hwnd` is the parent created just before.
            let h = unsafe {
                CreateWindowExW(
                    ex,
                    class,
                    label.as_ptr(),
                    style,
                    0,
                    0,
                    0,
                    0,
                    self.hwnd.get(),
                    spec.id as usize as _,
                    GetModuleHandleW(null()),
                    null(),
                )
            };
            made.push(h);
        }
        *self.controls.borrow_mut() = made;
    }

    /// Place every control and size the window for this display's scale.
    fn layout(&self, dpi: u32) {
        let scale = |v: i32| (v as i64 * i64::from(dpi) / 96) as i32;
        let (normal, title) = self.make_fonts(dpi);
        for (h, spec) in self.controls.borrow().iter().zip(specs(self.t)) {
            let (x, y, w, height) = spec.rect;
            // SAFETY: `h` is a child of this window.
            unsafe { MoveWindow(*h, scale(x), scale(y), scale(w), scale(height), 1) };
            let font = if matches!(spec.kind, Kind::Title) {
                title
            } else {
                normal
            };
            send(*h, WM_SETFONT, font as usize, 1);
        }
        let mut frame = RECT {
            left: 0,
            top: 0,
            right: scale(CLIENT.0),
            bottom: scale(CLIENT.1),
        };
        // SAFETY: `frame` is a live RECT and the styles are the ones the window was made with.
        unsafe {
            AdjustWindowRectExForDpi(&mut frame, FRAME, 0, 0, dpi);
            SetWindowPos(
                self.hwnd.get(),
                null_mut(),
                0,
                0,
                frame.right - frame.left,
                frame.bottom - frame.top,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }

    fn make_fonts(&self, dpi: u32) -> (HFONT, HFONT) {
        let font = |points: i32, weight: i32| {
            let height = -(points * dpi as i32 / 72);
            // SAFETY: the face name is a static NUL-terminated string.
            unsafe {
                CreateFontW(
                    height,
                    0,
                    0,
                    0,
                    weight,
                    0,
                    0,
                    0,
                    1,
                    0,
                    0,
                    5,
                    0,
                    w!("Segoe UI"),
                )
            }
        };
        let fonts = (font(9, 400), font(15, 600));
        let mut old = self.fonts.borrow_mut();
        let previous = std::mem::replace(&mut *old, vec![fonts.0, fonts.1]);
        for f in previous {
            // SAFETY: the old fonts are replaced on every control before the next paint.
            unsafe { DeleteObject(f.cast()) };
        }
        fonts
    }

    fn load(&self) {
        let settings = Settings::load(&self.dir);
        let deepseek = settings::read_key(&self.dir, DEEPSEEK_KEY);
        let gemini = settings::read_key(&self.dir, GEMINI_KEY);
        set_text(self.control(ID_DEEPSEEK), &deepseek);
        set_text(self.control(ID_GEMINI), &gemini);
        set_text(self.control(ID_CONFIG), &settings.config);
        let radio = match (settings.voice, settings.engine) {
            (false, _) => ID_TYPING,
            (true, Engine::Local) => ID_VOICE,
            (true, Engine::Gemini) => ID_VOICE_GEMINI,
        };
        send(self.control(radio), BM_SETCHECK, BST_CHECKED, 0);
        let dry = usize::from(settings.dry_run) * BST_CHECKED;
        send(self.control(ID_DRY_RUN), BM_SETCHECK, dry, 0);
        *self.saved.borrow_mut() = Saved {
            settings,
            deepseek,
            gemini,
        };
    }

    fn current(&self) -> Saved {
        let (free, paid) = (
            checked(self.control(ID_VOICE)),
            checked(self.control(ID_VOICE_GEMINI)),
        );
        let saved = self.saved.borrow();
        Saved {
            settings: Settings {
                voice: free || paid,
                // Typing says nothing about the engine: keep the one chosen last.
                engine: if paid {
                    Engine::Gemini
                } else if free {
                    Engine::Local
                } else {
                    saved.settings.engine
                },
                // Not in the window: edit it in settings.toml.
                language: saved.settings.language.clone(),
                dry_run: checked(self.control(ID_DRY_RUN)),
                config: get_text(self.control(ID_CONFIG)).trim().to_owned(),
            },
            deepseek: get_text(self.control(ID_DEEPSEEK)).trim().to_owned(),
            gemini: get_text(self.control(ID_GEMINI)).trim().to_owned(),
        }
    }

    /// Write what changed. A failure is shown and nothing else is affected.
    fn save(&self) -> bool {
        let now = self.current();
        if now == *self.saved.borrow() {
            return true;
        }
        let result = now.settings.save(&self.dir).and_then(|()| {
            settings::write_keys(
                &self.dir,
                &[(DEEPSEEK_KEY, &now.deepseek), (GEMINI_KEY, &now.gemini)],
            )
        });
        match result {
            Ok(()) => {
                *self.saved.borrow_mut() = now;
                true
            }
            Err(error) => {
                self.say(&self.t.not_saved.replace("{}", &error.to_string()));
                false
            }
        }
    }

    fn running(&self) -> bool {
        self.session.borrow().is_some() || self.preparing.borrow().is_some()
    }

    fn refresh_buttons(&self) {
        let running = self.running();
        enable(self.control(ID_START), !running);
        enable(self.control(ID_STOP), running);
    }

    fn start(&self) {
        if self.running() || !self.save() {
            return;
        }
        let settings = self.current().settings;
        let problem = settings.problem(
            credential_present(DEEPSEEK_KEY),
            credential_present(GEMINI_KEY),
        );
        if let Some(problem) = problem {
            let (line, field) = match problem {
                Problem::NeedsKey => (self.t.need_key, ID_DEEPSEEK),
                Problem::NeedsDeepseek => (self.t.need_deepseek, ID_DEEPSEEK),
                Problem::NeedsGemini => (self.t.need_gemini, ID_GEMINI),
            };
            self.say(line);
            // SAFETY: the field is a control of this window.
            unsafe { SetFocus(self.control(field)) };
            return;
        }
        if settings.local_voice() {
            self.prepare(settings);
        } else {
            self.launch(settings, None);
        }
    }

    /// Fetch the free voice engine if it is missing and start it, off the
    /// window's thread. `Event::Voice` says how it went.
    fn prepare(&self, settings: Settings) {
        let cancel = Arc::new(AtomicBool::new(false));
        *self.preparing.borrow_mut() = Some(cancel.clone());
        self.say(self.t.preparing);
        self.refresh_buttons();
        let (window, queue, t, job) = (
            self.hwnd.get() as isize,
            self.queue.clone(),
            self.t,
            self.job.clone(),
        );
        let dir = whisper::dir_in(&self.dir);
        let language = settings.spoken_language(t.lang);
        std::thread::spawn(move || {
            let reported = Cell::new(None::<u8>);
            let progress = |step: whisper::Step, percent: u8| {
                // A line every fifth of each download, not one per chunk.
                let bucket = percent / 20;
                if reported
                    .replace(Some(bucket))
                    .is_some_and(|last| last == bucket)
                    && percent < 100
                {
                    return;
                }
                let line = match step {
                    whisper::Step::Engine => t.downloading_engine,
                    whisper::Step::Model => t.downloading_model,
                };
                post(
                    window,
                    &queue,
                    Event::Line(line.replace("{}", &percent.to_string())),
                );
            };
            let result = start_voice(&dir, &language, &progress, &cancel, job.as_deref());
            post(window, &queue, Event::Voice(settings, result));
        });
    }

    /// Run the session, with the free voice engine behind it when there is one.
    fn launch(&self, settings: Settings, voice: Option<Prepared>) {
        let endpoint = voice.as_ref().map(|v| whisper::endpoint(v.port));
        let mut server = voice.map(|v| v.server);
        let spawned = std::env::current_exe().and_then(|exe| {
            let mut command = Command::new(exe);
            command
                .args(settings.run_args())
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .creation_flags(CREATE_NO_WINDOW);
            if let Some(endpoint) = &endpoint {
                command.env(TRANSCRIBER_ENV, endpoint);
            }
            command.spawn()
        });
        let mut child = match spawned {
            Ok(child) => child,
            Err(error) => {
                if let Some(server) = &mut server {
                    let _ = server.kill();
                }
                self.say(&self.t.not_started.replace("{}", &error.to_string()));
                self.refresh_buttons();
                return;
            }
        };
        let window = self.hwnd.get() as isize;
        let stdin = child.stdin.take().expect("stdin was piped");
        for (reader, problems) in [
            (
                child
                    .stdout
                    .take()
                    .map(|r| Box::new(r) as Box<dyn std::io::Read + Send>),
                false,
            ),
            (
                child
                    .stderr
                    .take()
                    .map(|r| Box::new(r) as Box<dyn std::io::Read + Send>),
                true,
            ),
        ]
        .into_iter()
        .filter_map(|(reader, problems)| Some((reader?, problems)))
        {
            let queue = self.queue.clone();
            std::thread::spawn(move || {
                for line in BufReader::new(reader).lines().map_while(Result::ok) {
                    let event = if problems && settings::is_problem(&line) {
                        Event::Problem(line)
                    } else {
                        Event::Line(line)
                    };
                    post(window, &queue, event);
                }
            });
        }
        let child = Arc::new(Mutex::new(child));
        let (watched, queue) = (child.clone(), self.queue.clone());
        std::thread::spawn(move || {
            let begun = Instant::now();
            let mut announced = false;
            loop {
                std::thread::sleep(Duration::from_millis(200));
                match watched.lock().unwrap().try_wait() {
                    Ok(Some(status)) => break post(window, &queue, Event::Ended(status.code())),
                    Ok(None) if !announced && begun.elapsed() >= STEP_ASIDE => {
                        announced = true;
                        post(window, &queue, Event::Running);
                    }
                    Ok(None) => {}
                    Err(_) => break post(window, &queue, Event::Ended(None)),
                }
            }
        });
        self.say(if settings.voice {
            self.t.started_voice
        } else {
            self.t.started_typing
        });
        *self.session.borrow_mut() = Some(Session {
            child,
            _stdin: stdin,
            stopping: Arc::new(AtomicBool::new(false)),
            server: server.map(|s| Arc::new(Mutex::new(s))),
        });
        self.refresh_buttons();
    }

    fn stop(&self) {
        if let Some(cancel) = &*self.preparing.borrow() {
            cancel.store(true, Ordering::Relaxed);
        }
        if let Some(session) = &*self.session.borrow() {
            session.stopping.store(true, Ordering::Relaxed);
            let _ = session.child.lock().unwrap().kill();
            if let Some(server) = &session.server {
                let _ = server.lock().unwrap().kill();
            }
        }
    }

    fn connect_claude(&self) {
        if !self.save() {
            return;
        }
        let settings = self.current().settings;
        let Ok(exe) = std::env::current_exe() else {
            return;
        };
        let Some(claude) = find_claude() else {
            copy_to_clipboard(self.hwnd.get(), &settings.mcp_json(&exe));
            self.say(self.t.claude_missing);
            return;
        };
        let (window, queue) = (self.hwnd.get() as isize, self.queue.clone());
        std::thread::spawn(move || {
            // Connecting twice must replace, not fail: removing a server that
            // is not there is an error we do not care about.
            let _ = run_claude(&claude, &Settings::claude_remove());
            let result = run_claude(&claude, &settings.claude_add(&exe));
            post(window, &queue, Event::Claude(result));
        });
    }

    /// Open the page where a key is made, and say so if this network cannot
    /// reach it: the browser alone only shows an endless blank page.
    fn get_key(&self, url: &str, host: &'static str) {
        open(self.hwnd.get(), url);
        let (window, queue) = (self.hwnd.get() as isize, self.queue.clone());
        let note = self.t.unreachable.replace("{}", host);
        std::thread::spawn(move || {
            if !settings::reachable(host, 443, Duration::from_secs(5)) {
                post(window, &queue, Event::Line(note));
            }
        });
    }

    fn event(&self, event: Event) {
        match event {
            Event::Line(line) => {
                if let Some(text) = line.strip_prefix("Heard: ") {
                    self.say(&self.t.heard.replace("{}", text));
                } else if let Some(text) = line.strip_prefix("dry run: ") {
                    self.say(&self.t.rehearsed.replace("{}", text));
                } else if line == STATUS_PAUSED {
                    self.say(self.t.paused);
                } else {
                    self.say(&line);
                }
            }
            Event::Problem(line) => {
                self.say(&line);
                // The session keeps running, paused, behind a minimized window:
                // without this the reason is written where nobody looks.
                // SAFETY: this window.
                unsafe {
                    if IsIconic(self.hwnd.get()) != 0 {
                        ShowWindow(self.hwnd.get(), SW_RESTORE);
                    }
                }
            }
            Event::Running => {
                self.steady.set(true);
                // A rehearsal only writes, so what it writes must stay in sight.
                if self.saved.borrow().settings.dry_run {
                    self.say(self.t.dry_run_on);
                    return;
                }
                // SAFETY: this window.
                unsafe { ShowWindow(self.hwnd.get(), SW_MINIMIZE) };
            }
            Event::Ended(code) => {
                let session = self.session.borrow_mut().take();
                if let Some(server) = session.as_ref().and_then(|s| s.server.as_ref()) {
                    let _ = server.lock().unwrap().kill();
                }
                let stopped = session
                    .as_ref()
                    .is_some_and(|s| s.stopping.load(Ordering::Relaxed));
                drop(session);
                match code {
                    // A session we stopped ends with a failure code of its own.
                    Some(code) if code != 0 && !stopped => {
                        self.say(&self.t.failed.replace("{}", &code.to_string()))
                    }
                    _ => self.say(self.t.ended),
                }
                self.refresh_buttons();
                if self.steady.replace(false) {
                    // SAFETY: this window.
                    unsafe {
                        ShowWindow(self.hwnd.get(), SW_RESTORE);
                        SetForegroundWindow(self.hwnd.get());
                    }
                }
            }
            Event::Voice(settings, result) => {
                let cancelled = self
                    .preparing
                    .borrow_mut()
                    .take()
                    .is_some_and(|flag| flag.load(Ordering::Relaxed));
                match result {
                    Ok(mut voice) if cancelled => {
                        let _ = voice.server.kill();
                        self.say(self.t.cancelled);
                    }
                    Ok(voice) => return self.launch(settings, Some(voice)),
                    Err(_) if cancelled => self.say(self.t.cancelled),
                    Err(why) => self.say(&self.t.voice_failed.replace("{}", &why)),
                }
                self.refresh_buttons();
            }
            Event::Claude(Ok(_)) => self.say(self.t.claude_ok),
            Event::Claude(Err(why)) => self.say(&self.t.claude_failed.replace("{}", &why)),
        }
    }

    fn command(&self, id: i32) {
        match id {
            ID_START | ID_OK => self.start(),
            ID_STOP => self.stop(),
            ID_SHOW_KEYS => {
                let mark = if checked(self.control(ID_SHOW_KEYS)) {
                    0
                } else {
                    0x2022
                };
                for field in [ID_DEEPSEEK, ID_GEMINI] {
                    let h = self.control(field);
                    send(h, EM_SETPASSWORDCHAR, mark, 0);
                    // SAFETY: a control of this window.
                    unsafe { InvalidateRect(h, null(), 1) };
                }
            }
            ID_GET_DEEPSEEK => self.get_key(
                "https://platform.deepseek.com/api_keys",
                "platform.deepseek.com",
            ),
            ID_GET_GEMINI => {
                self.get_key("https://aistudio.google.com/apikey", "aistudio.google.com")
            }
            ID_BROWSE => {
                if let Some(file) = choose_file(self.hwnd.get()) {
                    set_text(self.control(ID_CONFIG), &file);
                }
            }
            ID_CLAUDE => self.connect_claude(),
            ID_COPY => {
                if let Ok(exe) = std::env::current_exe() {
                    let json = self.current().settings.mcp_json(&exe);
                    if copy_to_clipboard(self.hwnd.get(), &json) {
                        self.say(self.t.copied);
                    }
                }
            }
            _ => {}
        }
    }

    fn close(&self) {
        self.save();
        self.stop();
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        // SAFETY: for this message `lp` points at the CREATESTRUCTW, whose
        // `lpCreateParams` is the App pointer passed to CreateWindowExW.
        unsafe {
            let create = &*(lp as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
        }
    }
    // SAFETY: the pointer is the leaked App stored above, valid until WM_NCDESTROY clears it.
    let app = unsafe { (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const App).as_ref() };
    if let Some(app) = app {
        match msg {
            WM_COMMAND if (wp >> 16) & 0xffff == BN_CLICKED as usize => {
                app.command((wp & 0xffff) as i32);
                return 0;
            }
            WM_EVENT => {
                let events = std::mem::take(&mut *app.queue.lock().unwrap());
                for event in events {
                    app.event(event);
                }
                return 0;
            }
            WM_DPICHANGED => {
                app.layout((wp >> 16 & 0xffff) as u32);
                return 0;
            }
            WM_CLOSE => {
                app.close();
                // SAFETY: this window.
                unsafe { DestroyWindow(hwnd) };
                return 0;
            }
            _ => {}
        }
    }
    match msg {
        WM_DESTROY => {
            // SAFETY: takes no pointers.
            unsafe { PostQuitMessage(0) };
            0
        }
        WM_NCDESTROY => {
            // SAFETY: the App was leaked by `run` for exactly this window; after
            // clearing the pointer nothing can reach it again.
            unsafe {
                let app = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut App;
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                if !app.is_null() {
                    for font in (*app).fonts.borrow().iter() {
                        DeleteObject((*font).cast());
                    }
                    drop(Box::from_raw(app));
                }
                DefWindowProcW(hwnd, msg, wp, lp)
            }
        }
        // SAFETY: forwards the arguments this window procedure received.
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

/// Started by a double-click, this is the only process on its console: let it
/// go, so the window is not sitting on top of a black one.
fn hide_own_console() {
    let mut owners = [0u32; 2];
    // SAFETY: the buffer is passed with its length; FreeConsole takes nothing.
    unsafe {
        if GetConsoleProcessList(owners.as_mut_ptr(), 2) <= 1 {
            FreeConsole();
        }
    }
}

/// Open the settings window and run until it is closed.
pub fn run() -> ExitCode {
    hide_own_console();
    // SAFETY: changes this thread's DPI context only, and nothing else runs here yet.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    use_visual_styles();
    let Some(dir) = Settings::dir() else {
        return ExitCode::FAILURE;
    };
    let class = w!("HandsOff.Settings");
    // SAFETY: the structure is fully initialised, and the class name and
    // procedure are static.
    let hwnd = unsafe {
        let module = GetModuleHandleW(null());
        let class_info = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: Some(procedure),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: module,
            hIcon: LoadIconW(null_mut(), IDI_APPLICATION),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: (COLOR_BTNFACE + 1) as usize as _,
            lpszMenuName: null(),
            lpszClassName: class,
            hIconSm: null_mut(),
        };
        RegisterClassExW(&class_info);
        let t = text();
        let app = Box::into_raw(Box::new(App {
            hwnd: Cell::new(null_mut()),
            t,
            dir,
            controls: RefCell::default(),
            fonts: RefCell::default(),
            saved: RefCell::default(),
            session: RefCell::default(),
            log: RefCell::default(),
            queue: Queue::default(),
            steady: Cell::new(false),
            preparing: RefCell::new(None),
            job: whisper::Job::new().ok().map(Arc::new),
        }));
        let title = wide("HandsOff");
        let hwnd = CreateWindowExW(
            0,
            class,
            title.as_ptr(),
            FRAME,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            100,
            100,
            null_mut(),
            null_mut(),
            module,
            app.cast(),
        );
        if hwnd.is_null() {
            drop(Box::from_raw(app));
            return ExitCode::FAILURE;
        }
        hwnd
    };
    // SAFETY: the pointer set in WM_NCCREATE stays valid until the window is destroyed.
    let app = unsafe { &*(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const App) };
    // The App needs its own handle to make its controls.
    app.hwnd.set(hwnd);
    app.create();
    app.load();
    // SAFETY: this window.
    app.layout(unsafe { GetDpiForWindow(hwnd) });
    app.refresh_buttons();
    let saved = app.saved.borrow();
    let first = saved.deepseek.is_empty()
        && saved.gemini.is_empty()
        && !credential_present(DEEPSEEK_KEY)
        && !credential_present(GEMINI_KEY);
    drop(saved);
    if first {
        app.say(app.t.first_run);
    }
    // SAFETY: this window; the message loop below runs on the thread that made it.
    unsafe {
        ShowWindow(hwnd, SW_SHOW);
        UpdateWindow(hwnd);
        let mut message: MSG = std::mem::zeroed();
        while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
            // Tab, the arrows on the radio buttons and Enter on the default button.
            if IsDialogMessageW(hwnd, &message) == 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
    ExitCode::SUCCESS
}
