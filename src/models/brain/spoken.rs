//! A brain that only writes still answers out loud. At the end of each turn
//! its reply is read by a voice on this computer and played like a spoken
//! model's audio, so the microphone, muted while audio plays, never hears the
//! answer as a new command.
use std::sync::Arc;

use futures::StreamExt;

use super::transport::output;
use crate::models::{Brain, BrainEvent, BrainInput, Ctx, Input, Output, Pcm};

/// Text in, 24 kHz mono samples out.
pub type Voice = Arc<dyn Fn(&str) -> Result<Pcm, String> + Send + Sync>;

const RATE: usize = 24_000;
/// The session refuses more than a minute of queued audio.
const LONGEST_AUDIO: usize = RATE * 55;
const LONGEST_TEXT: usize = 600;

pub struct Spoken {
    brain: Arc<dyn Brain>,
    voice: Voice,
}

impl Spoken {
    pub fn new(brain: Arc<dyn Brain>, voice: Voice) -> Self {
        Self { brain, voice }
    }
}

impl Brain for Spoken {
    fn open(&self, ctx: Ctx, input: Input<BrainInput>) -> Output<BrainEvent> {
        let mut inner = self.brain.open(ctx.clone(), input);
        let voice = self.voice.clone();
        output(ctx, move |events| async move {
            let mut reply = String::new();
            while let Some(event) = inner.next().await {
                let event = event?;
                match &event {
                    BrainEvent::TextDelta(text) => reply.push_str(text),
                    BrainEvent::Interrupted => reply.clear(),
                    BrainEvent::Finished => {
                        let text = speakable(&reply);
                        let voice = voice.clone();
                        let said = if text.is_empty() {
                            Ok(Vec::new())
                        } else {
                            tokio::task::spawn_blocking(move || voice(&text))
                                .await
                                .unwrap_or_else(|error| Err(error.to_string()))
                        };
                        match said {
                            Ok(mut pcm) => {
                                pcm.truncate(LONGEST_AUDIO);
                                for second in pcm.chunks(RATE) {
                                    events.emit(BrainEvent::Audio(second.to_vec())).await?;
                                }
                            }
                            // The written reply is still printed.
                            Err(error) => tracing::warn!("Could not read the reply aloud. {error}"),
                        }
                    }
                    _ => {}
                }
                let finished = matches!(event, BrainEvent::Finished);
                events.emit(event).await?;
                if finished {
                    // Leave no stream whose deadline could pass while the reply sounds.
                    break;
                }
            }
            Ok(())
        })
    }
}

/// Markdown marks read aloud are noise, and a long answer is cut.
fn speakable(text: &str) -> String {
    let plain: String = text
        .chars()
        .filter(|c| !matches!(c, '*' | '#' | '`'))
        .collect();
    plain.trim().chars().take(LONGEST_TEXT).collect()
}

/// The Windows voice of the display language, "Elsa" on Italian Windows.
#[cfg(windows)]
pub fn windows_voice() -> Voice {
    Arc::new(|text: &str| synthesize(text, RATE, None))
}

/// Read `text` through System.Speech, which every Windows has. `language`, as
/// in "it", asks for a voice of that language and no other.
// ponytail: one PowerShell per reply costs about a second; keep one running if that shows.
#[cfg(windows)]
pub fn synthesize(text: &str, rate: usize, language: Option<&str>) -> Result<Pcm, String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const SAY: &str = "Add-Type -AssemblyName System.Speech; \
        $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; \
        $l = $env:HANDSOFF_SAY_LANGUAGE; \
        $v = if ($l) { $s.GetInstalledVoices() | Where-Object { $_.VoiceInfo.Culture.TwoLetterISOLanguageName -eq $l } } \
            else { $s.GetInstalledVoices([Globalization.CultureInfo]::CurrentUICulture) }; \
        $v = $v | Where-Object { $_.Enabled } | Select-Object -First 1; \
        if ($v) { $s.SelectVoice($v.VoiceInfo.Name) } elseif ($l) { throw 'no voice for this language' }; \
        $m = New-Object IO.MemoryStream; \
        $f = New-Object System.Speech.AudioFormat.SpeechAudioFormatInfo([int]$env:HANDSOFF_SAY_RATE, [System.Speech.AudioFormat.AudioBitsPerSample]::Sixteen, [System.Speech.AudioFormat.AudioChannel]::Mono); \
        $s.SetOutputToAudioStream($m, $f); \
        $s.Speak($env:HANDSOFF_SAY); \
        $b = $m.ToArray(); \
        $o = [Console]::OpenStandardOutput(); \
        $o.Write($b, 0, $b.Length); \
        $o.Flush()";
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let shell = std::path::Path::new(&root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let said = std::process::Command::new(shell)
        .args(["-NoProfile", "-NonInteractive", "-Command", SAY])
        .env("HANDSOFF_SAY", text)
        .env("HANDSOFF_SAY_RATE", rate.to_string())
        .env("HANDSOFF_SAY_LANGUAGE", language.unwrap_or_default())
        .stdin(std::process::Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|error| error.to_string())?;
    if !said.status.success() {
        return Err(String::from_utf8_lossy(&said.stderr).trim().to_string());
    }
    let samples = said.stdout.as_chunks::<2>().0.iter();
    Ok(samples.map(|b| i16::from_le_bytes(*b)).collect())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use futures::{TryStreamExt, stream};
    use tokio::time::Instant;

    use super::*;
    use crate::models::ModelError;

    struct Script(Vec<BrainEvent>);

    impl Brain for Script {
        fn open(&self, _: Ctx, _: Input<BrainInput>) -> Output<BrainEvent> {
            stream::iter(self.0.clone().into_iter().map(Ok)).boxed()
        }
    }

    fn context() -> Ctx {
        Ctx {
            session_id: "s".into(),
            generation_id: 1,
            deadline: Instant::now() + Duration::from_secs(5),
            cancellation_token: Default::default(),
        }
    }

    async fn run(script: Vec<BrainEvent>, voice: Voice) -> Vec<BrainEvent> {
        Spoken::new(Arc::new(Script(script)), voice)
            .open(context(), stream::empty().boxed())
            .try_collect()
            .await
            .unwrap()
    }

    fn text(s: &str) -> BrainEvent {
        BrainEvent::TextDelta(s.into())
    }

    /// One sample per character, so the audio shows what was read.
    fn counting() -> Voice {
        Arc::new(|text: &str| Ok(vec![1; text.chars().count()]))
    }

    fn audio(events: &[BrainEvent]) -> Vec<usize> {
        events
            .iter()
            .filter_map(|event| match event {
                BrainEvent::Audio(pcm) => Some(pcm.len()),
                _ => None,
            })
            .collect()
    }

    #[tokio::test]
    async fn the_reply_is_read_before_the_turn_ends_and_still_printed() {
        let events = run(
            vec![text("Sono "), text("**le 13**."), BrainEvent::Finished],
            counting(),
        )
        .await;
        assert!(matches!(events[0], BrainEvent::TextDelta(_)));
        assert!(matches!(events[1], BrainEvent::TextDelta(_)));
        // "Sono le 13." without the stars.
        assert_eq!(audio(&events), [11]);
        assert!(matches!(events[2], BrainEvent::Audio(_)));
        assert!(matches!(events.last(), Some(BrainEvent::Finished)));
    }

    #[tokio::test]
    async fn words_withdrawn_by_an_interruption_are_not_read() {
        let events = run(
            vec![
                text("discarded"),
                BrainEvent::Interrupted,
                text("de"),
                BrainEvent::Finished,
            ],
            counting(),
        )
        .await;
        assert_eq!(audio(&events), [2]);

        // An action without words ends in silence.
        let events = run(vec![BrainEvent::Finished], counting()).await;
        assert_eq!(events, [BrainEvent::Finished]);
    }

    #[tokio::test]
    async fn long_audio_is_cut_into_seconds_and_a_failing_voice_only_stays_quiet() {
        let long: Voice = Arc::new(|_: &str| Ok(vec![1; RATE * 2 + 5]));
        let events = run(vec![text("x"), BrainEvent::Finished], long).await;
        assert_eq!(audio(&events), [RATE, RATE, 5]);

        let broken: Voice = Arc::new(|_: &str| Err("no voice".into()));
        let events = run(vec![text("x"), BrainEvent::Finished], broken).await;
        assert!(audio(&events).is_empty());
        assert!(matches!(events.last(), Some(BrainEvent::Finished)));
    }

    #[tokio::test]
    async fn an_error_from_the_brain_still_reaches_the_session() {
        struct Failing;
        impl Brain for Failing {
            fn open(&self, _: Ctx, _: Input<BrainInput>) -> Output<BrainEvent> {
                stream::once(async { Err(ModelError::Protocol("broken".into())) }).boxed()
            }
        }
        let result: Result<Vec<_>, _> = Spoken::new(Arc::new(Failing), counting())
            .open(context(), stream::empty().boxed())
            .try_collect()
            .await;
        assert!(result.is_err());
    }

    #[test]
    #[cfg(windows)]
    #[ignore = "needs a Windows text-to-speech voice"]
    fn windows_reads_a_sentence_aloud() {
        let pcm = windows_voice()("Sono le tredici e cinque.").unwrap();
        // Over half a second of sound that is not silence.
        assert!(pcm.len() > RATE / 2, "{} samples", pcm.len());
        assert!(pcm.iter().any(|&s| s.unsigned_abs() > 1000));
        assert!(synthesize("ciao", 16_000, Some("xx")).is_err());
    }
}
