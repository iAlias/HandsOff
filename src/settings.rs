//! What the settings window decides, and how that reaches the program: a small
//! settings file, the API keys in `~/.config/handsoff/env`, the arguments of a
//! session and the command that connects Claude Code. No window code lives
//! here, so it is tested on every platform.
use std::{
    fs, io,
    net::{TcpStream, ToSocketAddrs},
    path::{Path, PathBuf},
    time::Duration,
};

use serde::{Deserialize, Serialize};

pub const DEEPSEEK_KEY: &str = "DEEPSEEK_API_KEY";
pub const GEMINI_KEY: &str = "GEMINI_API_KEY";

const SETTINGS_FILE: &str = "settings.toml";
const ENV_FILE: &str = "env";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Speak to it (voice and screen) instead of typing commands.
    pub voice: bool,
    /// Who listens when `voice` is on.
    pub engine: Engine,
    /// Language spoken to the free engine: `it`, `en`..., or `auto`. Empty
    /// follows the system. Short commands are heard better in a fixed language.
    pub language: String,
    /// Show what would be clicked and typed, and send nothing.
    pub dry_run: bool,
    /// Optional TOML file with model routes, for any model but the two built in.
    pub config: String,
}

/// Who turns the voice into commands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Engine {
    /// Parakeet on this computer, free. DeepSeek understands the text.
    #[default]
    Local,
    /// Gemini Live, which listens and answers aloud. Google bills for it.
    Gemini,
}

/// A session writes on its error output both what it is doing and what went
/// wrong. Only the second is worth bringing a minimized window back for.
pub fn is_problem(line: &str) -> bool {
    use crate::ui_copy::*;
    let status = [
        STATUS_READY,
        STATUS_LISTENING,
        STATUS_RUNNING,
        STATUS_PAUSED,
        STATUS_EDITING,
        STATUS_REVIEWING,
        STATUS_TERMINATED,
        TAKEN_OVER,
    ];
    !(status.contains(&line)
        || line.starts_with("Dry run:")
        || line.starts_with("dry run:")
        || line.starts_with("Heard:")
        || line.starts_with("Type a command,")
        // The model is told, and corrects itself.
        || line.contains("Rejected desktop tool call"))
}

/// Something that must be fixed before a session can start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    /// Typed commands need DeepSeek or Gemini, and have neither.
    NeedsKey,
    /// The free voice is understood by DeepSeek.
    NeedsDeepseek,
    /// Gemini Live needs Gemini.
    NeedsGemini,
}

impl Settings {
    /// `~/.config/handsoff`, where the keys already live.
    pub fn dir() -> Option<PathBuf> {
        Some(std::env::home_dir()?.join(".config/handsoff"))
    }

    /// A missing or unreadable file means the defaults, never an error.
    pub fn load(dir: &Path) -> Self {
        fs::read_to_string(dir.join(SETTINGS_FILE))
            .ok()
            .and_then(|text| toml::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, dir: &Path) -> io::Result<()> {
        let text = toml::to_string_pretty(self).map_err(io::Error::other)?;
        write_private(&dir.join(SETTINGS_FILE), &text)
    }

    fn config(&self) -> Option<&str> {
        Some(self.config.trim()).filter(|path| !path.is_empty())
    }

    /// The command line of a session, flags first so they read as options of
    /// the program and not of `run`.
    pub fn run_args(&self) -> Vec<String> {
        let mut args = Vec::new();
        if self.dry_run {
            args.push("--dry-run".to_owned());
        }
        if let Some(path) = self.config() {
            args.extend(["--config".to_owned(), path.to_owned()]);
        }
        args.push("run".to_owned());
        if !self.voice {
            args.push("--text-only".to_owned());
        }
        args
    }

    /// Whether this session listens through the free engine on this computer.
    /// A configuration file picks its own speech route instead.
    pub fn local_voice(&self) -> bool {
        self.voice && self.engine == Engine::Local && self.config().is_none()
    }

    /// The language to tell the free engine: the one chosen, else the system's.
    pub fn spoken_language(&self, system: &str) -> String {
        match self.language.trim() {
            "" => system.to_owned(),
            chosen => chosen.to_owned(),
        }
    }

    /// What is missing for a session. A configuration file chooses its own
    /// models, and says what it needs when it is loaded. Typed commands use
    /// DeepSeek, and fall back to Gemini when that is the only key there is.
    pub fn problem(&self, deepseek: bool, gemini: bool) -> Option<Problem> {
        if self.config().is_some() {
            return None;
        }
        match (self.voice, self.engine) {
            (true, Engine::Gemini) if !gemini => Some(Problem::NeedsGemini),
            (true, Engine::Local) if !deepseek => Some(Problem::NeedsDeepseek),
            (false, _) if !deepseek && !gemini => Some(Problem::NeedsKey),
            _ => None,
        }
    }

    /// The server's arguments for an agent that starts it later, rehearsal
    /// included.
    fn mcp_args(&self) -> Vec<String> {
        let mut args = Vec::new();
        if self.dry_run {
            args.push("--dry-run".to_owned());
        }
        args.push("mcp".to_owned());
        if let Some(path) = self.config() {
            args.extend(["--config".to_owned(), path.to_owned()]);
        }
        args
    }

    /// `claude mcp add`, for the current user in every folder.
    pub fn claude_add(&self, exe: &Path) -> Vec<String> {
        let mut args: Vec<String> = ["mcp", "add", "--scope", "user", "handsoff", "--"]
            .map(str::to_owned)
            .into();
        args.push(exe.display().to_string());
        args.extend(self.mcp_args());
        args
    }

    /// Run before `claude_add`, so connecting twice replaces and never fails.
    pub fn claude_remove() -> Vec<String> {
        ["mcp", "remove", "handsoff", "--scope", "user"]
            .map(str::to_owned)
            .into()
    }

    /// The same server for `.mcp.json`, Cursor or any host that takes this shape.
    pub fn mcp_json(&self, exe: &Path) -> String {
        serde_json::to_string_pretty(&serde_json::json!({
            "mcpServers": {"handsoff": {
                "command": exe.display().to_string(),
                "args": self.mcp_args(),
            }}
        }))
        .expect("a JSON value always serializes")
    }
}

/// Whether a TCP connection to `host:port` opens within `within`. Tells "this
/// network cannot reach that site" apart from "the program is broken".
pub fn reachable(host: &str, port: u16, within: Duration) -> bool {
    (host, port).to_socket_addrs().is_ok_and(|mut found| {
        found.any(|address| TcpStream::connect_timeout(&address, within).is_ok())
    })
}

/// The key as written in the env file, parsed exactly as the program parses
/// it. Empty when it is not there.
pub fn read_key(dir: &Path, name: &str) -> String {
    let source = fs::read_to_string(dir.join(ENV_FILE)).unwrap_or_default();
    crate::models::routing::file_value(&source, name).unwrap_or_default()
}

/// Set (or, when empty, remove) keys in the env file. Other lines, comments
/// and the file's line endings stay as they were.
pub fn write_keys(dir: &Path, keys: &[(&str, &str)]) -> io::Result<()> {
    let path = dir.join(ENV_FILE);
    let mut text = fs::read_to_string(&path).unwrap_or_default();
    for (name, value) in keys {
        text = edit_env(&text, name, value);
    }
    write_private(&path, &text)
}

fn edit_env(source: &str, name: &str, value: &str) -> String {
    let eol = if source.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    // A key is a single line; a pasted newline would start another setting.
    let value: String = value.chars().filter(|c| !c.is_control()).collect();
    let value = value.trim();
    let mut written = false;
    let mut lines: Vec<String> = Vec::new();
    for line in source.lines() {
        let bare = line.trim();
        let bare = bare.strip_prefix("export ").unwrap_or(bare);
        if bare
            .split_once('=')
            .is_some_and(|(key, _)| key.trim() == name)
        {
            if !value.is_empty() && !written {
                lines.push(format!("{name}={value}"));
                written = true;
            }
        } else {
            lines.push(line.to_owned());
        }
    }
    if !value.is_empty() && !written {
        lines.push(format!("{name}={value}"));
    }
    if lines.is_empty() {
        return String::new();
    }
    lines.join(eol) + eol
}

/// Write through a temporary file, so a crash never leaves half a key file,
/// and keep it to the user where the system has such a thing.
fn write_private(path: &Path, text: &str) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let temporary = path.with_extension("tmp");
    fs::write(&temporary, text)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&temporary, fs::Permissions::from_mode(0o600))?;
    }
    fs::rename(&temporary, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_real_problem_brings_the_window_back() {
        // What `handsoff run` writes on its error output as it goes.
        for line in [
            "Dry run: nothing will be clicked, typed or opened.",
            "Type a command, /resume or quit. Double-Esc to stop.",
            "Listening",
            "Running",
            "Paused — you have control",
            "Confirm action?",
            "Stopped",
            "dry run: launch_app browser",
            "Heard: Apri un browser.",
            "Stopped: you used the mouse or the keyboard. Still listening.",
            r#" WARN handsoff::models::brain::tools: Rejected desktop tool call tool="click""#,
        ] {
            assert!(!is_problem(line), "{line}");
        }
        for line in [
            "HTTP 401: the provider rejected the key, check the API key",
            "Microphone stopped. no device",
            "Running out of credit",
        ] {
            assert!(is_problem(line), "{line}");
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("handsoff-settings-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn settings_survive_a_round_trip_and_a_missing_file_means_defaults() {
        let dir = scratch("settings");
        assert_eq!(Settings::load(&dir), Settings::default());
        let chosen = Settings {
            voice: true,
            engine: Engine::Gemini,
            language: "it".into(),
            dry_run: true,
            config: r"C:\Users\me\routes.toml".into(),
        };
        chosen.save(&dir).unwrap();
        assert_eq!(Settings::load(&dir), chosen);
        fs::write(dir.join("settings.toml"), "voice = [").unwrap();
        assert_eq!(
            Settings::load(&dir),
            Settings::default(),
            "a broken file is not fatal"
        );
        fs::write(
            dir.join("settings.toml"),
            "voice = true\nfuture_option = 3\n",
        )
        .unwrap();
        assert!(Settings::load(&dir).voice, "unknown keys are ignored");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_session_starts_with_the_options_that_were_chosen() {
        let args = |s: Settings| s.run_args();
        assert_eq!(args(Settings::default()), ["run", "--text-only"]);
        let voice = Settings {
            voice: true,
            ..Settings::default()
        };
        assert_eq!(args(voice.clone()), ["run"]);
        let all = Settings {
            dry_run: true,
            config: "  routes.toml ".into(),
            ..voice
        };
        assert_eq!(args(all), ["--dry-run", "--config", "routes.toml", "run"]);
    }

    #[test]
    fn a_session_waits_for_the_key_it_needs() {
        let typing = Settings::default();
        let paid_voice = Settings {
            voice: true,
            engine: Engine::Gemini,
            ..Settings::default()
        };
        let free_voice = Settings {
            voice: true,
            ..Settings::default()
        };
        // Typed commands use DeepSeek, or Gemini when that is the only key.
        assert_eq!(typing.problem(false, false), Some(Problem::NeedsKey));
        assert_eq!(typing.problem(false, true), None);
        assert_eq!(typing.problem(true, false), None);
        assert_eq!(paid_voice.problem(true, false), Some(Problem::NeedsGemini));
        assert_eq!(paid_voice.problem(false, true), None);
        // The free voice is understood by DeepSeek and never touches Gemini.
        assert_eq!(
            free_voice.problem(false, true),
            Some(Problem::NeedsDeepseek)
        );
        assert_eq!(free_voice.problem(true, false), None);
        let routed = Settings {
            config: "routes.toml".into(),
            ..typing
        };
        assert_eq!(
            routed.problem(false, false),
            None,
            "a config file picks its own models"
        );
    }

    #[test]
    fn free_voice_is_the_default_and_only_a_plain_voice_session_uses_it() {
        let voice = Settings {
            voice: true,
            ..Settings::default()
        };
        assert_eq!(voice.engine, Engine::Local);
        assert!(voice.local_voice());
        assert!(
            !Settings::default().local_voice(),
            "typing needs no transcriber"
        );
        let paid = Settings {
            engine: Engine::Gemini,
            ..voice.clone()
        };
        assert!(!paid.local_voice());
        let routed = Settings {
            config: "routes.toml".into(),
            ..voice.clone()
        };
        assert!(
            !routed.local_voice(),
            "a config file picks its own speech route"
        );
        // An old settings file has no engine: it reads as the free one.
        let old: Settings = toml::from_str("voice = true\n").unwrap();
        assert!(old.local_voice());
    }

    #[test]
    fn the_spoken_language_follows_the_system_unless_one_is_chosen() {
        let follows = Settings::default();
        assert_eq!(follows.spoken_language("it"), "it");
        let chosen = Settings {
            language: " en ".into(),
            ..Settings::default()
        };
        assert_eq!(chosen.spoken_language("it"), "en");
    }

    #[test]
    fn an_open_address_is_reachable_and_a_closed_one_is_not() {
        let open = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = open.local_addr().unwrap().port();
        assert!(reachable("127.0.0.1", port, Duration::from_secs(2)));
        drop(open);
        // Not timed: how fast a refusal comes back depends on the system
        // (Windows retries for about two seconds), and a name lookup on the
        // network the test happens to run on.
        assert!(!reachable("127.0.0.1", port, Duration::from_secs(5)));
    }

    #[test]
    fn editing_the_env_file_touches_only_the_key() {
        let before =
            "# my keys\nGEMINI_API_KEY=old-g\nexport DEEPSEEK_API_KEY=\"old-d\"\nOTHER=1\n";
        let after = edit_env(before, "DEEPSEEK_API_KEY", "  sk-new\r\n");
        assert_eq!(
            after,
            "# my keys\nGEMINI_API_KEY=old-g\nDEEPSEEK_API_KEY=sk-new\nOTHER=1\n"
        );
        // New key appended, no blank line invented.
        assert_eq!(
            edit_env("OTHER=1", "GEMINI_API_KEY", "g"),
            "OTHER=1\nGEMINI_API_KEY=g\n"
        );
        assert_eq!(edit_env("", "GEMINI_API_KEY", "g"), "GEMINI_API_KEY=g\n");
        // Empty removes it, whatever the spelling, and keeps the rest.
        assert_eq!(
            edit_env(before, "DEEPSEEK_API_KEY", ""),
            "# my keys\nGEMINI_API_KEY=old-g\nOTHER=1\n"
        );
        assert_eq!(edit_env("GEMINI_API_KEY=g\n", "GEMINI_API_KEY", " "), "");
        // A duplicate does not linger and win later.
        assert_eq!(edit_env("A=1\nA=2\nB=3\n", "A", "9"), "A=9\nB=3\n");
        // A paste with a newline cannot smuggle in another setting.
        assert_eq!(edit_env("", "A", "x\nB=1"), "A=xB=1\n");
        // Windows line endings stay Windows line endings.
        assert_eq!(edit_env("A=1\r\nB=2\r\n", "B", "3"), "A=1\r\nB=3\r\n");
    }

    #[test]
    fn keys_written_by_the_window_are_the_keys_the_program_reads() {
        let dir = scratch("keys");
        assert_eq!(read_key(&dir, GEMINI_KEY), "");
        write_keys(&dir, &[(DEEPSEEK_KEY, "sk-d"), (GEMINI_KEY, "g-key")]).unwrap();
        assert_eq!(read_key(&dir, DEEPSEEK_KEY), "sk-d");
        assert_eq!(read_key(&dir, GEMINI_KEY), "g-key");
        write_keys(&dir, &[(GEMINI_KEY, "")]).unwrap();
        assert_eq!(read_key(&dir, GEMINI_KEY), "");
        assert_eq!(read_key(&dir, DEEPSEEK_KEY), "sk-d");
        assert!(
            !dir.join("env.tmp").exists(),
            "no temporary file is left behind"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_window_reads_keys_the_way_the_program_does() {
        let dir = scratch("quoted");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("env"),
            "export DEEPSEEK_API_KEY=\"sk-quoted\"\nGEMINI_API_KEY='g'\n",
        )
        .unwrap();
        assert_eq!(read_key(&dir, DEEPSEEK_KEY), "sk-quoted");
        assert_eq!(read_key(&dir, GEMINI_KEY), "g");
        fs::write(dir.join("env"), "DEEPSEEK_API_KEY=\"sk-broken\n").unwrap();
        assert_eq!(
            read_key(&dir, DEEPSEEK_KEY),
            "",
            "an unbalanced quote hides the key from the program and the window alike"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn claude_code_is_connected_with_this_executable() {
        let exe = Path::new(r"C:\Program Files\HandsOff\handsoff.exe");
        let plain = Settings::default();
        assert_eq!(
            plain.claude_add(exe),
            [
                "mcp",
                "add",
                "--scope",
                "user",
                "handsoff",
                "--",
                r"C:\Program Files\HandsOff\handsoff.exe",
                "mcp"
            ]
        );
        assert_eq!(
            Settings::claude_remove(),
            ["mcp", "remove", "handsoff", "--scope", "user"]
        );
        let rehearsal = Settings {
            dry_run: true,
            ..Settings::default()
        };
        assert_eq!(
            rehearsal.claude_add(exe).split_off(6),
            [
                r"C:\Program Files\HandsOff\handsoff.exe",
                "--dry-run",
                "mcp"
            ]
        );
        let routed = Settings {
            config: "routes.toml".into(),
            ..plain
        };
        assert_eq!(
            routed.claude_add(exe).split_off(6),
            [
                r"C:\Program Files\HandsOff\handsoff.exe",
                "mcp",
                "--config",
                "routes.toml"
            ]
        );
    }

    #[test]
    fn the_pasteable_mcp_configuration_escapes_a_windows_path() {
        let json = Settings::default().mcp_json(Path::new(r"C:\Tools\handsoff.exe"));
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        let server = &value["mcpServers"]["handsoff"];
        assert_eq!(server["command"], r"C:\Tools\handsoff.exe");
        assert_eq!(server["args"], serde_json::json!(["mcp"]));
        let rehearsal = Settings {
            dry_run: true,
            ..Settings::default()
        };
        let rehearsed: serde_json::Value =
            serde_json::from_str(&rehearsal.mcp_json(Path::new("handsoff.exe"))).unwrap();
        assert_eq!(
            rehearsed["mcpServers"]["handsoff"]["args"],
            serde_json::json!(["--dry-run", "mcp"])
        );
    }
}
