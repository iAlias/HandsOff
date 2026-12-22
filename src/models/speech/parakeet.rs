//! Parakeet on this computer, through whisper.cpp's `parakeet-cli`: no server,
//! no port, nothing to stop. The program loads its model, then waits for one
//! recording on its input and writes the words. One is always started ahead of
//! the next sentence, which is then read in about half a second. When the
//! session ends, however it ends, that input closes and the program with it.
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Stdio,
};

use tokio::{
    io::AsyncWriteExt,
    process::{Child, Command},
    sync::Mutex,
};

use crate::models::{ModelError, Pcm};

/// Where the settings window puts the pieces, inside the engine's folder.
pub const PROGRAM: &str = "engine/Release/parakeet-cli.exe";
pub const MODEL: &str = "ggml-parakeet-tdt-0.6b-v3-q4_k.bin";
pub const LEAD_IN: &str = "lead-in.wav";
pub const LEAD_IN_WORDS: &str = "lead-in.txt";

const RATE: usize = 16_000;
/// Between the lead-in and the sentence.
const GAP: usize = RATE * 3 / 20;
const WAV_HEADER: usize = 44;

pub struct Program {
    program: PathBuf,
    args: Vec<String>,
    /// A few words in the user's language, put ahead of every sentence. Alone,
    /// a short one can be taken for another language ("Stop" came back in
    /// Russian) and a click of the mouse for a "Yeah".
    lead_in: Pcm,
    /// What the lead-in says. It is read back first, and is not the user's.
    words: String,
    ahead: Mutex<Option<Child>>,
}

impl Program {
    fn new(program: PathBuf, args: Vec<String>) -> Self {
        Self {
            program,
            args,
            lead_in: Vec::new(),
            words: String::new(),
            ahead: Mutex::default(),
        }
    }

    pub fn in_folder(folder: &Path) -> Self {
        let threads = std::thread::available_parallelism().map_or(4, |n| (n.get() / 2).clamp(2, 8));
        let args = [
            "-m",
            &folder.join(MODEL).display().to_string(),
            "-t",
            &threads.to_string(),
            "-np",
            "-f",
            "-",
        ]
        .map(String::from);
        let lead_in = fs::read(folder.join(LEAD_IN)).map(|wav| samples(&wav));
        let words = fs::read_to_string(folder.join(LEAD_IN_WORDS));
        let (lead_in, words) = lead_in.ok().zip(words.ok()).unwrap_or_default();
        Self {
            lead_in,
            words,
            ..Self::new(folder.join(PROGRAM), args.to_vec())
        }
    }

    fn start(&self) -> io::Result<Child> {
        let mut command = Command::new(&self.program);
        command
            .args(&self.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        command.spawn()
    }

    /// Have one waiting with its model loaded.
    pub async fn prepare(&self) -> io::Result<()> {
        let mut ahead = self.ahead.lock().await;
        if ahead.is_none() {
            *ahead = Some(self.start()?);
        }
        Ok(())
    }

    /// The words of one sentence, empty when it has none.
    pub async fn read(&self, pcm: &[i16]) -> Result<String, ModelError> {
        let failed = |error: io::Error| ModelError::Unavailable(format!("voice engine: {error}"));
        let heard = self.read_once(pcm).await.map_err(failed)?;
        // Not sooner: loading the next model would slow this sentence down.
        self.prepare().await.map_err(failed)?;
        Ok(heard)
    }

    pub async fn read_once(&self, pcm: &[i16]) -> io::Result<String> {
        let recording = self.recording(pcm);
        let waiting = self.ahead.lock().await.take();
        let heard = match waiting {
            Some(child) => ask(child, &recording).await.ok(),
            None => None,
        };
        let heard = match heard {
            Some(heard) => heard,
            // None was ready, or it died waiting: this one is slower, not lost.
            None => ask(self.start()?, &recording).await?,
        };
        Ok(self.said(&heard).to_owned())
    }

    fn recording(&self, pcm: &[i16]) -> Vec<u8> {
        let gap = if self.lead_in.is_empty() { 0 } else { GAP };
        wav(&[&self.lead_in, vec![0; gap].as_slice(), pcm].concat())
    }

    /// What the user said, without the lead-in.
    fn said<'a>(&self, heard: &'a str) -> &'a str {
        let mut rest = heard.trim();
        for word in self.words.split_whitespace() {
            let (first, more) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
            if bare(first) != bare(word) {
                return heard.trim();
            }
            rest = more.trim_start();
        }
        rest
    }
}

fn bare(word: &str) -> String {
    let letters = word.chars().filter(|c| c.is_alphanumeric());
    letters.flat_map(char::to_lowercase).collect()
}

async fn ask(mut program: Child, recording: &[u8]) -> io::Result<String> {
    let mut input = program.stdin.take().expect("stdin was piped");
    input.write_all(recording).await?;
    drop(input);
    let output = program.wait_with_output().await?;
    if !output.status.success() {
        return Err(io::Error::other(format!("it stopped ({})", output.status)));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// 16 kHz mono PCM in the plainest container there is.
pub fn wav(pcm: &[i16]) -> Vec<u8> {
    let size = (pcm.len() * 2) as u32;
    let mut bytes = Vec::with_capacity(WAV_HEADER + pcm.len() * 2);
    bytes.extend(b"RIFF");
    bytes.extend((36 + size).to_le_bytes());
    bytes.extend(b"WAVEfmt ");
    bytes.extend(16_u32.to_le_bytes());
    bytes.extend(1_u16.to_le_bytes()); // PCM
    bytes.extend(1_u16.to_le_bytes()); // mono
    bytes.extend((RATE as u32).to_le_bytes());
    bytes.extend((RATE as u32 * 2).to_le_bytes());
    bytes.extend(2_u16.to_le_bytes());
    bytes.extend(16_u16.to_le_bytes());
    bytes.extend(b"data");
    bytes.extend(size.to_le_bytes());
    bytes.extend(pcm.iter().flat_map(|s| s.to_le_bytes()));
    bytes
}

/// The samples of a file that `wav` wrote.
fn samples(wav: &[u8]) -> Pcm {
    let data = wav.get(WAV_HEADER..).unwrap_or_default();
    let samples = data.as_chunks::<2>().0.iter();
    samples.map(|s| i16::from_le_bytes(*s)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A program that reads all of its input, then writes `words`.
    fn fake(words: &str) -> Program {
        #[cfg(windows)]
        let (program, args) = (
            "cmd",
            ["/d", "/c", &format!("findstr x >nul & echo {words}")].map(String::from),
        );
        #[cfg(unix)]
        let (program, args) = (
            "sh",
            ["-c", &format!("cat >/dev/null; echo '{words}'"), "sh"].map(String::from),
        );
        Program::new(program.into(), args.to_vec())
    }

    #[test]
    fn the_words_said_ahead_of_a_sentence_are_not_part_of_it() {
        let ear = Program {
            lead_in: vec![1; 10],
            words: "Dimmi pure.".into(),
            ..fake("")
        };
        for (heard, said) in [
            ("Dimmi pure. Apri Chrome.\r\n", "Apri Chrome."),
            ("Dimmi pure! No.", "No."),
            ("dimmi pure, scorri in basso", "scorri in basso"),
            ("Dimmi pure.\r\n", ""),
            ("\r\n", ""),
            // Not read back: whatever is there was said by the user.
            ("Apri Chrome.", "Apri Chrome."),
        ] {
            assert_eq!(ear.said(heard), said, "{heard:?}");
        }
        assert_eq!(fake("").said("Dimmi pure.\r\n"), "Dimmi pure.");
    }

    #[test]
    fn a_recording_is_the_lead_in_a_breath_and_the_sentence() {
        let ear = Program {
            lead_in: vec![7; 10],
            words: "x".into(),
            ..fake("")
        };
        let bytes = ear.recording(&[5; 4]);
        assert_eq!(
            samples(&bytes),
            [vec![7; 10], vec![0; GAP], vec![5; 4]].concat()
        );
        assert_eq!(samples(&fake("").recording(&[5; 4])), [5; 4]);
        assert!(samples(b"not a recording").is_empty());
    }

    #[tokio::test]
    async fn a_program_started_ahead_reads_each_sentence() {
        let ear = fake("Apri Chrome.");
        ear.prepare().await.unwrap();
        for _ in 0..2 {
            assert_eq!(ear.read(&[1; 100]).await.unwrap(), "Apri Chrome.");
            assert!(ear.ahead.lock().await.is_some(), "the next one is ready");
        }
    }

    /// Killed, or out of memory, while it waited.
    #[tokio::test]
    async fn a_program_that_died_waiting_is_replaced() {
        let ear = fake("Apri Chrome.");
        ear.prepare().await.unwrap();
        ear.ahead
            .lock()
            .await
            .as_mut()
            .unwrap()
            .start_kill()
            .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        assert_eq!(ear.read(&[1; 100]).await.unwrap(), "Apri Chrome.");
    }

    #[tokio::test]
    async fn a_missing_program_is_an_error_and_not_silence() {
        let ear = Program::new("handsoff-no-such-program".into(), vec![]);
        assert!(matches!(
            ear.read(&[1; 100]).await,
            Err(ModelError::Unavailable(_))
        ));
    }

    #[test]
    fn the_folder_says_what_to_run() {
        let folder = std::env::temp_dir().join(format!("handsoff-ear-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let bare = Program::in_folder(&folder);
        assert_eq!(bare.program, folder.join(PROGRAM));
        assert!(bare.lead_in.is_empty());
        let after = |flag: &str| &bare.args[bare.args.iter().position(|a| a == flag).unwrap() + 1];
        assert_eq!(*after("-m"), folder.join(MODEL).display().to_string());
        assert_eq!(after("-f"), "-");

        std::fs::write(folder.join(LEAD_IN), wav(&[3; 5])).unwrap();
        std::fs::write(folder.join(LEAD_IN_WORDS), "Dimmi pure.").unwrap();
        let ear = Program::in_folder(&folder);
        assert_eq!(
            (ear.lead_in, ear.words.as_str()),
            (vec![3; 5], "Dimmi pure.")
        );
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
