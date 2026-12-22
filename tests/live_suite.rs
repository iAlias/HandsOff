//! Opt-in live smoke tests. Never send the desktop, microphone or tool output from the host.
#[path = "../src/bench/live.rs"]
mod grounder;

use std::{process::Command, time::Duration};

use futures::{StreamExt, TryStreamExt, stream};
use handsoff::{
    control::{Action, ResultMsg, Timings, Update},
    desktop::Receipt,
    models::{
        BrainEvent, BrainInput, Ctx, ModelBundle, SpeechEvent,
        routing::{RoutingConfig, build_models},
    },
};
use tokio::time::Instant;

fn context() -> Ctx {
    Ctx {
        session_id: uuid::Uuid::new_v4().to_string(),
        generation_id: 1,
        deadline: Instant::now() + Duration::from_secs(60),
        cancellation_token: Default::default(),
    }
}

fn models(profile: &str) -> ModelBundle {
    let config = RoutingConfig::from_toml_str(&format!(
        r#"
        [routing]
        speech = "disabled"
        brain = "cloud"
        motor = "direct"
        verify = "os"
        [profiles.cloud]
        {profile}"#
    ))
    .unwrap();
    build_models(&config).unwrap()
}

fn ms(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1000.
}

fn executed(started_at: Instant) -> ResultMsg {
    ResultMsg::Executed {
        receipt: Receipt {
            observation_id: 0,
            started_at,
            completed_at: Instant::now(),
        },
        timings: Timings {
            queued: Duration::ZERO,
            grounding: None,
            execution: started_at.elapsed(),
        },
    }
}

#[tokio::test]
#[ignore = "requires a live DeepSeek account"]
async fn deepseek_fast_and_reasoning_tool_round_trip() {
    for thinking in [false, true] {
        let models = models(&format!(
            "adapter='deepseek-chat'\nmodel='deepseek-chat'\nthinking={thinking}\nreasoning_effort='low'"
        ));
        let prompt = if thinking {
            "Call the wait tool exactly once with ms=1. After receiving its result, reply with just the word ready. Do not call any other tool."
        } else {
            "Reply with just the word ready. Do not call any tools."
        };
        let (tx, mut rx) = tokio::sync::mpsc::channel(2);
        tx.send(BrainInput::Text(prompt.into())).await.unwrap();
        let start = Instant::now();
        let mut output = models.brain.open(
            context(),
            stream::poll_fn(move |cx| rx.poll_recv(cx)).boxed(),
        );
        let mut first_text = None;
        let mut text = String::new();
        let mut tool_ms = None;
        loop {
            match output
                .try_next()
                .await
                .unwrap()
                .expect("expected a finished turn")
            {
                BrainEvent::TextDelta(delta) => {
                    first_text.get_or_insert_with(|| ms(start));
                    text.push_str(&delta);
                }
                BrainEvent::Update {
                    envelope,
                    update: Update::Ready(Action::Wait(delay)),
                } => {
                    assert!(thinking && tool_ms.is_none());
                    assert_eq!(delay, Duration::from_millis(1));
                    tool_ms = Some(ms(start));
                    let started_at = Instant::now();
                    tokio::time::sleep(delay).await;
                    tx.send(BrainInput::ToolResult {
                        command_id: envelope.command_id,
                        result: executed(started_at),
                    })
                    .await
                    .unwrap();
                }
                BrainEvent::Finished => break,
                _ => panic!("Unexpected model action"),
            }
        }
        assert_eq!(tool_ms.is_some(), thinking);
        assert!(text.to_ascii_lowercase().contains("ready"));
        println!(
            "DeepSeek thinking={thinking} tool_ms={tool_ms:.2?} ttft_ms={:.2} total_ms={:.2}",
            first_text.unwrap(),
            ms(start)
        );
    }
}

/// Sends only the sentence and the tool list: no screen, no window titles.
#[tokio::test]
#[ignore = "requires a live DeepSeek account"]
async fn deepseek_opens_what_an_italian_sentence_asks_for() {
    let models = models("adapter='deepseek-chat'");
    for (sentence, wanted) in [
        ("Apri un browser.", "browser"),
        ("Aprimi il blocco note.", "note"),
        ("Vai su wikipedia.org", "wikipedia.org"),
        // As whisper really wrote them.
        (
            "Ok, adesso vai su il fatto quotidiano.it",
            "https://www.ilfattoquotidiano.it",
        ),
        ("la repubblica punto it", "repubblica.it"),
        ("Vai su cognere.it", "corriere.it"),
        ("Vai sulla gazetta dello sport.it.", "gazzetta.it"),
        ("Apri fatto cotidiano punto it", "ilfattoquotidiano.it"),
        ("Vai su digitstudio.it", "digitstudio.it"),
        ("Ho il browser davanti, mettilo a schermo intero.", "f11"),
        // Two sentences to the ear, one request.
        ("Apri YouTube. E cerca Ligabue.", "youtube.com/results"),
        (
            "Cerca le previsioni del tempo di Roma.",
            "google.com/search",
        ),
        ("Alza un po' il volume.", "volumeup"),
        ("Che ore sono?", ""),
        // A fragment: to be asked about, not acted on.
        ("Ma è che non so che parla, so che da...", ""),
    ] {
        let (tx, mut rx) = tokio::sync::mpsc::channel(2);
        tx.send(BrainInput::Text(sentence.into())).await.unwrap();
        let start = Instant::now();
        let mut output = models.brain.open(
            context(),
            stream::poll_fn(move |cx| rx.poll_recv(cx)).boxed(),
        );
        let mut said = String::new();
        let opened = loop {
            match output.try_next().await.unwrap() {
                Some(BrainEvent::TextDelta(delta)) => said.push_str(&delta),
                Some(BrainEvent::Update { update, envelope }) => {
                    if matches!(update, Update::SemanticAction { .. }) {
                        // Opening it was all there was to do.
                        tx.send(BrainInput::ToolResult {
                            command_id: envelope.command_id,
                            result: executed(Instant::now()),
                        })
                        .await
                        .unwrap();
                        let next = output.try_next().await.unwrap();
                        assert_eq!(next, Some(BrainEvent::Finished), "{sentence}");
                    }
                    break format!("{update:?}");
                }
                Some(BrainEvent::Finished) if wanted.is_empty() => break String::new(),
                other => panic!("{sentence}: said {said:?}, then {other:?}"),
            }
        };
        println!(
            "{sentence} -> {opened} ({:.0} ms), said {said:?}",
            ms(start)
        );
        assert!(!said.contains(" you"), "answered in English: {said}");
        assert!(
            opened.to_lowercase().contains(wanted) && opened.is_empty() == wanted.is_empty(),
            "{opened}"
        );
    }
}

/// The free voice path: audio through the real adapter to a real whisper.cpp
/// server. `whisper-server -m MODEL -l it --port 8080 --inference-path
/// /v1/audio/transcriptions`, a 16 kHz mono WAV, then:
/// `HANDSOFF_STT_ENDPOINT=http://127.0.0.1:8080/v1 HANDSOFF_STT_WAV=it.wav
///  HANDSOFF_STT_EXPECT=impostazioni cargo test --test live_suite local_transcriber -- --ignored`
#[tokio::test]
#[ignore = "requires a transcriber server and a 16 kHz mono WAV file"]
async fn a_local_transcriber_hears_a_spoken_command() {
    let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("set {name}"));
    let wav = std::fs::read(var("HANDSOFF_STT_WAV")).unwrap();
    let expected = var("HANDSOFF_STT_EXPECT").to_lowercase();
    let config = RoutingConfig::from_toml_str(&format!(
        r#"
        [routing]
        speech = "stt"
        brain = "disabled"
        motor = "direct"
        verify = "os"
        [profiles.stt]
        adapter = "whisper-server"
        model = "whisper-1"
        endpoint = "{}""#,
        var("HANDSOFF_STT_ENDPOINT")
    ))
    .unwrap();
    let models = build_models(&config).unwrap();
    // 16-bit little-endian samples after the "data" chunk header, then a second
    // of silence: the pause is what ends an utterance.
    let start = wav.windows(4).position(|w| w == b"data").unwrap() + 8;
    let samples: Vec<i16> = wav[start..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| i16::from_le_bytes(*b))
        .chain(std::iter::repeat_n(0, 16_000))
        .collect();
    let blocks: Vec<Vec<i16>> = samples.chunks(320).map(<[i16]>::to_vec).collect();
    let mut events = models.speech.open(context(), stream::iter(blocks).boxed());
    let mut heard = None;
    while let Some(event) = events.try_next().await.unwrap() {
        if let SpeechEvent::Final(text) = event {
            heard = Some(text);
            break;
        }
    }
    let heard = heard.expect("the transcriber never produced a final text");
    println!("heard: {heard:?}");
    assert!(heard.to_lowercase().contains(&expected), "heard {heard:?}");
}

#[tokio::test]
#[ignore = "requires a live Gemini account and ffmpeg with flite"]
async fn gemini_live_text_and_spoken_turns() {
    let models = models("adapter='gemini-live'\nmodel='gemini-4-live'");
    let speech = Command::new("ffmpeg")
        .args([
            "-loglevel",
            "error",
            "-nostdin",
            "-f",
            "lavfi",
            "-i",
            "flite=text=Please say the word ready and nothing else.:voice=slt",
            "-ac",
            "1",
            "-ar",
            "16000",
            "-f",
            "s16le",
            "-",
        ])
        .output()
        .unwrap();
    assert!(speech.status.success() && !speech.stdout.is_empty());
    let pcm: Vec<i16> = speech
        .stdout
        .as_chunks::<2>()
        .0
        .iter()
        .map(|p| i16::from_le_bytes(*p))
        .collect();
    for spoken in [false, true] {
        let inputs = if spoken {
            pcm.chunks(1600)
                .map(|chunk| BrainInput::Audio(chunk.to_vec()))
                .collect()
        } else {
            vec![BrainInput::Text(
                "Say only the word ready. Do not use tools.".into(),
            )]
        };
        let start = Instant::now();
        // The Live adapter polls the input stream only after setupComplete.
        let input = stream::iter(inputs.into_iter().enumerate()).map(move |(i, input)| {
            if i == 0 {
                println!(
                    "models/gemini-4-live spoken={spoken} setup_ms={:.2}",
                    ms(start)
                );
            }
            input
        });
        let mut output = models.brain.open(context(), input.boxed());
        let mut first_audio = None;
        let mut samples = 0;
        let mut text = String::new();
        let mut finished = false;
        while let Some(event) = output.try_next().await.unwrap() {
            match event {
                BrainEvent::TextDelta(delta) => text.push_str(&delta),
                BrainEvent::Audio(chunk) => {
                    first_audio.get_or_insert_with(|| ms(start));
                    samples += chunk.len();
                }
                BrainEvent::Finished => finished = true,
                _ => panic!("Unexpected model action"),
            }
        }
        println!(
            "spoken={spoken} first_audio_ms={first_audio:.2?} total_ms={:.2} output_samples={samples} transcript_chars={}",
            ms(start),
            text.len()
        );
        assert!(finished && samples > 0 && text.to_ascii_lowercase().contains("ready"));
    }
}
