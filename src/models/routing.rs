//! Resolve only active profiles. The parsed configuration never owns an API key.
use std::{collections::BTreeMap, env, fmt, fs, path::Path, sync::Arc};

use futures::{FutureExt, future::BoxFuture};
use url::Url;

use super::{
    Check, Ctx, ModelBundle, ModelCapabilities, ModelError, Verdict, Verify, aggregate, brain,
    motor, speech, verify,
};
pub use super::{ProfileConfig, Routes, RoutingConfig};

/// The folder of the voice engine, set by the settings window, or the address
/// of an OpenAI-compatible transcriber such as a local whisper.cpp server.
pub const TRANSCRIBER_ENV: &str = "HANDSOFF_STT_ENDPOINT";

/// Local observations, direct coordinates and OS checks work without credentials.
impl Default for RoutingConfig {
    fn default() -> Self {
        Self {
            routing: Routes {
                speech: "disabled".into(),
                brain: "disabled".into(),
                motor: "direct".into(),
                verify: "os".into(),
            },
            profiles: BTreeMap::new(),
            verify_roi: None,
        }
    }
}

impl RoutingConfig {
    /// No model at all, but named controls resolve where the OS can (Windows,
    /// through UI Automation).
    pub fn local() -> Self {
        let mut config = Self::default();
        if crate::desktop::accessibility::available() {
            config.routing.motor = "accessible".into();
        }
        config
    }

    /// Prefer duplex speech for voice sessions and fast chat for typed commands.
    pub fn interactive(text_only: bool) -> Self {
        let transcriber = env::var(TRANSCRIBER_ENV)
            .ok()
            .filter(|v| !v.trim().is_empty());
        Self::interactive_with(text_only, credential_present, transcriber.as_deref())
    }

    /// `interactive`, told which keys exist and where a transcriber listens.
    /// Typed commands use DeepSeek, and Gemini when that is the only key there
    /// is. With a transcriber, voice is turned into text for DeepSeek, which
    /// costs no Gemini credit.
    fn interactive_with(
        text_only: bool,
        present: impl Fn(&str) -> bool,
        transcriber: Option<&str>,
    ) -> Self {
        let mut config = Self::local();
        for (name, adapter) in [("fast", "deepseek-chat"), ("live", "gemini-live")] {
            let profile = ProfileConfig::new(adapter);
            if profile.credential_env().is_some_and(&present) {
                config.profiles.insert(name.into(), profile);
            }
        }
        if let Some(endpoint) = transcriber
            && !text_only
            && config.profiles.contains_key("fast")
        {
            let server = endpoint.contains("://");
            let adapter = if server { "whisper-server" } else { "parakeet" };
            let mut stt = ProfileConfig::new(adapter);
            stt.endpoint = Some(endpoint.into());
            stt.model = server.then(|| "whisper-1".into());
            config.profiles.insert("stt".into(), stt);
            config.routing.speech = "stt".into();
            config.routing.brain = "fast".into();
        } else if config.profiles.contains_key("live") && !text_only {
            config.routing.brain = "live".into();
            config.routing.speech = "passthrough".into();
        } else if config.profiles.contains_key("fast") {
            config.routing.brain = "fast".into();
        } else if config.profiles.contains_key("live") {
            config.routing.brain = "live".into();
        }
        config
    }

    pub fn from_toml_str(source: &str) -> Result<Self, ModelError> {
        // toml::de::Error includes the offending line, which may contain a literal key.
        let config: Self = toml::from_str(source).map_err(|error: toml::de::Error| {
            let line = error
                .span()
                .map_or(1, |s| source[..s.start].matches('\n').count() + 1);
            ModelError::Config(format!("Routing TOML error near line {line}"))
        })?;
        for profile in config.profiles.values() {
            validate(profile)?;
        }
        if config
            .verify_roi
            .is_some_and(|r| r.width == 0 || r.height == 0)
        {
            return Err(ModelError::Config(
                "Verification region must have positive dimensions".into(),
            ));
        }
        Ok(config)
    }

    pub fn from_file(path: impl AsRef<Path>) -> Result<Self, ModelError> {
        let source = fs::read_to_string(path)
            .map_err(|e| ModelError::Config(format!("Cannot read routing file ({})", e.kind())))?;
        Self::from_toml_str(&source)
    }

    fn profile(&self, name: &str) -> Result<ProfileConfig, ModelError> {
        match name {
            "disabled" | "passthrough" | "direct" | "accessible" | "os" => {
                Ok(ProfileConfig::new(name))
            }
            _ => self
                .profiles
                .get(name)
                .cloned()
                .ok_or_else(|| ModelError::Config(format!("Unknown model profile '{name}'"))),
        }
    }
}

fn validate(profile: &ProfileConfig) -> Result<(), ModelError> {
    if let Some(name) = &profile.api_key_env
        && (name.is_empty()
            || name.starts_with(|c: char| c.is_ascii_digit())
            || !name.bytes().all(|b| b == b'_' || b.is_ascii_alphanumeric()))
    {
        return Err(ModelError::Config(
            "Expected an environment variable name".into(),
        ));
    }
    // The voice engine's endpoint is a folder.
    if profile.adapter != "parakeet"
        && let Some(endpoint) = &profile.endpoint
    {
        brain::transport::parse_endpoint(endpoint)?;
    }
    Ok(())
}

struct Secret(String);

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

pub(crate) fn file_value(source: &str, variable: &str) -> Option<String> {
    source.lines().find_map(|line| {
        let line = line.trim();
        let line = line.strip_prefix("export ").unwrap_or(line);
        let (key, value) = line.split_once('=')?;
        if key.trim() != variable {
            return None;
        }
        let value = value.trim();
        let value = match value.chars().next()? {
            quote @ ('"' | '\'') => value[1..].strip_suffix(quote)?,
            _ => value,
        };
        (!value.trim().is_empty()).then(|| value.to_owned())
    })
}

impl ProfileConfig {
    fn new(adapter: &str) -> Self {
        Self {
            adapter: adapter.into(),
            model: None,
            endpoint: None,
            api_key_env: None,
            thinking: None,
            reasoning_effort: None,
        }
    }

    /// The same source name is used by the client and by diagnostics.
    pub fn credential_env(&self) -> Option<&str> {
        if let Some(variable) = self.api_key_env.as_deref() {
            return Some(variable);
        }
        Some(match self.adapter.as_str() {
            "deepseek-chat" => "DEEPSEEK_API_KEY",
            "gemini-live" => "GEMINI_API_KEY",
            "anthropic" => "ANTHROPIC_API_KEY",
            "cerebras" => "CEREBRAS_API_KEY",
            "aggregate" => "HANDSOFF_ROUTER_KEY",
            // Compatible local servers commonly run without authentication.
            // Never send the default OpenAI key to a custom compatible host.
            "openai-compat"
            | "openai-responses"
            | "openai-transcription"
            | "openai-transcribe"
            | "openai-stt"
                if self.endpoint.as_deref().is_none_or(|url| {
                    Url::parse(url).is_ok_and(|u| u.host_str() == Some("api.openai.com"))
                }) =>
            {
                "OPENAI_API_KEY"
            }
            _ => return None,
        })
    }

    pub fn endpoint_url(&self) -> Result<&str, ModelError> {
        self.endpoint
            .as_deref()
            .or(match self.adapter.as_str() {
                "deepseek-chat" => Some("https://api.deepseek.com"),
                "gemini-live" => Some("wss://generativelanguage.googleapis.com"),
                "openai-compat"
                | "openai-responses"
                | "openai-transcription"
                | "openai-transcribe"
                | "openai-stt" => Some("https://api.openai.com/v1"),
                "anthropic" => Some("https://api.anthropic.com/v1"),
                "cerebras" => Some("https://api.cerebras.ai/v1"),
                "ollama" => Some("http://127.0.0.1:11434"),
                "vla-msgpack" => Some("ws://127.0.0.1:8765/ws"),
                "systemone" | "os_then_vlx" => Some("http://127.0.0.1:8000/v1/systemone"),
                _ => None,
            })
            .ok_or_else(|| ModelError::Config("A model endpoint is required".into()))
    }
}

fn secret(variable: &str) -> Option<Secret> {
    env::var(variable)
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            let home = env::home_dir()?;
            let source = fs::read_to_string(home.join(".config/handsoff/env")).ok()?;
            file_value(&source, variable)
        })
        .map(Secret)
}

pub fn credential_present(variable: &str) -> bool {
    secret(variable).is_some()
}

/// Test the same network path as the WebSocket transport without sending a request.
pub async fn endpoint_reachable(url: &Url) -> bool {
    matches!(
        tokio::time::timeout(
            std::time::Duration::from_secs(3),
            brain::transport::connect_tcp(url)
        )
        .await,
        Ok(Ok(_))
    )
}

fn resolve_key(name: &str, profile: &ProfileConfig) -> Result<Option<Secret>, ModelError> {
    let Some(variable) = profile.credential_env() else {
        return Ok(None);
    };
    secret(variable)
        .map(Some)
        .ok_or_else(|| ModelError::MissingEnv {
            variable: variable.into(),
            profile: name.into(),
        })
}

struct DisabledVerify;

impl Verify for DisabledVerify {
    fn assess(&self, _ctx: Ctx, _check: Check) -> BoxFuture<'static, Result<Verdict, ModelError>> {
        async {
            Ok(Verdict::Uncertain {
                reason: "Verification disabled".into(),
            })
        }
        .boxed()
    }
}

struct Selected {
    profile: ProfileConfig,
    key: Option<Secret>,
    gateway: Option<ModelBundle>,
}

impl Selected {
    fn key(&self) -> Option<&str> {
        self.key.as_ref().map(|key| key.0.as_str())
    }
}

/// Resolve credentials and construct each selected gateway once. A caller
/// can build a replacement bundle before dropping the currently active one.
pub fn build_models(config: &RoutingConfig) -> Result<ModelBundle, ModelError> {
    let routes = &config.routing;
    let mut active = BTreeMap::new();
    for name in [&routes.speech, &routes.brain, &routes.motor, &routes.verify] {
        if active.contains_key(name) {
            continue;
        }
        let profile = config.profile(name)?;
        validate(&profile)?;
        let key = resolve_key(name, &profile)?;
        let gateway = if profile.adapter == "aggregate" {
            Some(aggregate::build(
                &profile,
                key.as_ref().map(|k| k.0.as_str()),
            )?)
        } else {
            None
        };
        active.insert(
            name,
            Selected {
                profile,
                key,
                gateway,
            },
        );
    }
    let speech_route = &active[&routes.speech];
    let brain_route = &active[&routes.brain];
    let motor_route = &active[&routes.motor];
    let verify_route = &active[&routes.verify];
    if config.verify_roi.is_some()
        && matches!(
            verify_route.profile.adapter.as_str(),
            "aggregate" | "disabled"
        )
    {
        return Err(ModelError::Config(
            "A verification region requires a local verification policy".into(),
        ));
    }

    let motor_mode = match motor_route.profile.adapter.as_str() {
        "direct" => brain::MotorMode::Direct,
        "accessible" => brain::MotorMode::Accessible,
        "openai-grounding" | "vla-msgpack" => brain::MotorMode::Grounded,
        _ => brain::MotorMode::Unspecified,
    };
    let live = matches!(
        brain_route.profile.adapter.as_str(),
        "gemini-live" | "aggregate"
    );
    Ok(ModelBundle {
        speech: match &speech_route.gateway {
            Some(g) => g.speech.clone(),
            // One duplex Live session must receive the actual microphone PCM.
            // A second Live socket would feed its spoken replies into the first.
            None if routes.speech == routes.brain
                && brain_route.profile.adapter == "gemini-live" =>
            {
                Arc::new(speech::Passthrough)
            }
            None => speech::build(&speech_route.profile, speech_route.key())?,
        },
        brain: match &brain_route.gateway {
            Some(g) => g.brain.clone(),
            None => brain::build_with_motor(&brain_route.profile, brain_route.key(), motor_mode)?,
        },
        motor: match &motor_route.gateway {
            Some(g) => g.motor.clone(),
            None => motor::build(&motor_route.profile, motor_route.key())?,
        },
        verify: match &verify_route.gateway {
            Some(g) => g.verify.clone(),
            None if verify_route.profile.adapter == "disabled" => Arc::new(DisabledVerify),
            None => {
                if let Some(roi) = config.verify_roi {
                    verify::build_with_roi(&verify_route.profile, verify_route.key(), roi)?
                } else {
                    verify::build(&verify_route.profile, verify_route.key())?
                }
            }
        },
        capabilities: ModelCapabilities {
            speech_input: speech_route.profile.adapter != "disabled",
            brain_audio_input: live,
            brain_audio_output: live,
            brain_video: live,
            continuous_motor: matches!(
                motor_route.profile.adapter.as_str(),
                "vla-msgpack" | "aggregate"
            ),
            visual_verification: !matches!(
                verify_route.profile.adapter.as_str(),
                "disabled" | "os"
            ),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config_for(
        text_only: bool,
        deepseek: bool,
        gemini: bool,
        transcriber: Option<&str>,
    ) -> RoutingConfig {
        let present = |variable: &str| match variable {
            "DEEPSEEK_API_KEY" => deepseek,
            "GEMINI_API_KEY" => gemini,
            other => panic!("unexpected {other}"),
        };
        RoutingConfig::interactive_with(text_only, present, transcriber)
    }

    fn chosen(text_only: bool, deepseek: bool, gemini: bool) -> (String, String) {
        let config = config_for(text_only, deepseek, gemini, None);
        (config.routing.brain, config.routing.speech)
    }

    #[test]
    fn a_local_transcriber_lets_voice_use_deepseek_instead_of_gemini() {
        let endpoint = "http://127.0.0.1:9000/v1";
        let config = config_for(false, true, true, Some(endpoint));
        assert_eq!(config.routing.speech, "stt");
        assert_eq!(config.routing.brain, "fast");
        let stt = config.profile("stt").unwrap();
        assert_eq!(stt.adapter, "whisper-server");
        assert_eq!(stt.endpoint.as_deref(), Some(endpoint));
        validate(&stt).unwrap();
        // A loopback server needs no key, and never receives the OpenAI one.
        assert_eq!(stt.credential_env(), None);

        // The engine of the settings window is a folder, not a server.
        let folder = r"C:\Users\me\.config\handsoff\voice";
        let config = config_for(false, true, true, Some(folder));
        assert_eq!(config.routing.speech, "stt");
        let stt = config.profile("stt").unwrap();
        assert_eq!(
            (stt.adapter.as_str(), stt.endpoint.as_deref()),
            ("parakeet", Some(folder))
        );
        validate(&stt).unwrap();
        assert_eq!(stt.credential_env(), None);
    }

    #[test]
    fn a_transcriber_changes_nothing_for_typing_or_without_a_text_brain() {
        let endpoint = Some("http://127.0.0.1:9000/v1");
        // Typed commands have no audio to transcribe.
        assert_eq!(
            config_for(true, true, true, endpoint).routing.speech,
            "disabled"
        );
        // Without DeepSeek there is no text brain: Gemini Live keeps the voice.
        let gemini_only = config_for(false, false, true, endpoint);
        assert_eq!(gemini_only.routing.brain, "live");
        assert!(gemini_only.profile("stt").is_err());
    }

    #[test]
    fn typed_commands_use_gemini_when_it_is_the_only_key() {
        assert_eq!(
            chosen(true, false, true),
            ("live".into(), "disabled".into())
        );
        assert_eq!(chosen(true, true, true).0, "fast");
        assert_eq!(chosen(true, true, false).0, "fast");
        assert_eq!(chosen(false, true, true).1, "passthrough");
    }

    #[test]
    fn resolved_credentials_are_redacted() {
        assert_eq!(format!("{:?}", Secret("hidden".into())), "[REDACTED]");
    }
}
