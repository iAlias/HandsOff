//! The free voice engine: Parakeet, run by whisper.cpp's command line program.
//! Fetched once, checked against a pinned sha256, and prepared here; the
//! session then runs it by itself (`models::speech::parakeet`).
//!
//! Nothing here is trusted by name or by address. A file that does not match
//! its hash is deleted and never run. Windows only, like the window that
//! drives it; anywhere else, run any OpenAI-compatible transcriber yourself
//! and point `HANDSOFF_STT_ENDPOINT` at it.
use std::{
    fs,
    io::Write,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use futures::StreamExt;
use handsoff::models::{
    brain::spoken,
    speech::parakeet::{self, LEAD_IN, LEAD_IN_WORDS, PROGRAM},
};
use ring::digest;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// A file to fetch, and the sha256 it must have. The hash is the trust anchor:
/// the address only says where to look.
pub struct Asset<'a> {
    pub url: &'a str,
    pub bytes: u64,
    pub sha256: &'a str,
}

/// whisper.cpp's own CPU build for Windows, release `b5907` (November 2026).
/// The hash is the one GitHub publishes for the asset.
pub const ENGINE: Asset<'static> = Asset {
    url: "https://github.com/ggml-org/whisper.cpp/releases/download/b5907/whisper-bin-x64.zip",
    bytes: 9_168_428,
    sha256: "ecca07b277d943e9b9f4712856a144b857271a6b333104e511e1988e80db582b",
};

/// NVIDIA's Parakeet TDT 0.6b v3, 4-bit: 25 European languages, and on this
/// computer both quicker and more exact in Italian than Whisper "small".
/// Pinned to a revision of the repository, not to `main`, which can move.
pub const MODEL: Asset<'static> = Asset {
    url: "https://huggingface.co/ggml-org/parakeet-GGUF/resolve/35156454d1a39de06863303dd209fd2bed6ee079/ggml-parakeet-tdt-0.6b-v3-q4_k.bin",
    bytes: 415_611_879,
    sha256: "8b205b8b39c6535e153de6fb11c51db46125d45c4f16ba496fe41a0fe71b885e",
};

/// What earlier versions fetched into the same folder, and nothing reads now.
const RETIRED: [&str; 2] = ["ggml-small-q5_1.bin", "ggml-silero-v5.1.2.bin"];

/// What a download is, for the progress line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Engine,
    Model,
}

/// `~/.config/handsoff/voice`: the engine lives beside the keys.
pub fn dir_in(config: &Path) -> PathBuf {
    config.join("voice")
}

/// Have the free voice ready in `dir`, fetching what is missing. `progress`
/// hears the percent of each download; setting `cancel` abandons it and leaves
/// no partial file.
pub fn prepare(
    dir: &Path,
    language: &str,
    progress: &dyn Fn(Step, u8),
    cancel: &AtomicBool,
) -> Result<(), String> {
    ensure(dir, [&ENGINE, &MODEL], progress, cancel)?;
    lead_in(dir, language);
    check(dir)?;
    if cancel.load(Ordering::Relaxed) {
        return Err("cancelled".into());
    }
    Ok(())
}

/// Only a verified download is ever renamed into place.
fn ensure(
    dir: &Path,
    [engine, model]: [&Asset; 2],
    progress: &dyn Fn(Step, u8),
    cancel: &AtomicBool,
) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    if !dir.join(PROGRAM).is_file() {
        let zip = dir.join("engine.zip");
        fetch(engine, &zip, Step::Engine, progress, cancel)?;
        let (part, done) = (dir.join("engine.part"), dir.join("engine"));
        let _ = fs::remove_dir_all(&part);
        let _ = fs::remove_dir_all(&done);
        let unpacked = fs::create_dir_all(&part)
            .map_err(|e| e.to_string())
            .and_then(|()| extract(&zip, &part))
            .and_then(|()| fs::rename(&part, &done).map_err(|e| e.to_string()))
            .and_then(|()| {
                if dir.join(PROGRAM).is_file() {
                    Ok(())
                } else {
                    let _ = fs::remove_dir_all(&done);
                    Err("the archive has no parakeet-cli.exe".into())
                }
            });
        let _ = fs::remove_file(&zip);
        if let Err(error) = unpacked {
            let _ = fs::remove_dir_all(&part);
            return Err(error);
        }
    }
    let to = dir.join(parakeet::MODEL);
    if !to.is_file() {
        fetch(model, &to, Step::Model, progress, cancel)?;
    }
    for file in RETIRED {
        let _ = fs::remove_file(dir.join(file));
    }
    Ok(())
}

/// A few words for the engine to hear first, in the languages of the window.
fn lead_in_words(language: &str) -> Option<&'static str> {
    match language {
        "it" => Some("Dimmi pure."),
        "en" => Some("Go ahead."),
        _ => None,
    }
}

/// The computer's own voice says them, once. Without that voice the engine
/// still works, a little worse on single words.
fn lead_in(dir: &Path, language: &str) {
    let (sound, text) = (dir.join(LEAD_IN), dir.join(LEAD_IN_WORDS));
    let words = lead_in_words(language);
    let said = fs::read_to_string(&text).ok();
    if words.is_some() && said.as_deref() == words && sound.is_file() {
        return;
    }
    let _ = fs::remove_file(&text);
    let Some(words) = words else { return };
    if let Ok(pcm) = spoken::synthesize(words, 16_000, Some(language)) {
        let _ = fs::write(&sound, parakeet::wav(&close_cut(&pcm)))
            .and_then(|()| fs::write(&text, words));
    }
}

/// As loud as someone speaking to a laptop, without the silence around it.
fn close_cut(pcm: &[i16]) -> Vec<i16> {
    const AFTER: usize = 1_600;
    let softer: Vec<i16> = pcm.iter().map(|&s| (f32::from(s) * 0.6) as i16).collect();
    let loud = |s: &i16| s.unsigned_abs() > 300;
    let (Some(first), Some(last)) = (softer.iter().position(loud), softer.iter().rposition(loud))
    else {
        return Vec::new();
    };
    softer[first..softer.len().min(last + AFTER)].to_vec()
}

/// Run it once: it says now, and not at the first sentence, that it cannot run
/// here, and the next start finds the model in memory.
fn check(dir: &Path) -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let heard = runtime
        .block_on(parakeet::Program::in_folder(dir).read_once(&[0; 3_200]))
        .map_err(|e| e.to_string())?;
    if !heard.is_empty() {
        // It hears other words in the lead-in: they would be taken for a command.
        let _ = fs::remove_file(dir.join(LEAD_IN_WORDS));
    }
    Ok(())
}

/// Download to `to`, through a `.part` file that is checked before it is renamed.
fn fetch(
    asset: &Asset,
    to: &Path,
    step: Step,
    progress: &dyn Fn(Step, u8),
    cancel: &AtomicBool,
) -> Result<(), String> {
    let part = to.with_extension("part");
    let outcome = download(asset, &part, step, progress, cancel);
    match outcome {
        Ok(()) => fs::rename(&part, to).map_err(|e| e.to_string()),
        Err(error) => {
            let _ = fs::remove_file(&part);
            Err(error)
        }
    }
}

fn download(
    asset: &Asset,
    part: &Path,
    step: Step,
    progress: &dyn Fn(Step, u8),
    cancel: &AtomicBool,
) -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    runtime.block_on(async {
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(20))
            .build()
            .map_err(|e| e.to_string())?;
        let response = client
            .get(asset.url)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|e| e.without_url().to_string())?;
        let total = response.content_length().unwrap_or(asset.bytes).max(1);
        let mut file = fs::File::create(part).map_err(|e| e.to_string())?;
        let mut hash = digest::Context::new(&digest::SHA256);
        let (mut done, mut shown) = (0u64, 0u8);
        progress(step, 0);
        let mut body = response.bytes_stream();
        loop {
            let chunk = match tokio::time::timeout(Duration::from_secs(30), body.next()).await {
                Ok(Some(chunk)) => chunk.map_err(|e| e.without_url().to_string())?,
                Ok(None) => break,
                Err(_) => return Err("the download stalled".into()),
            };
            if cancel.load(Ordering::Relaxed) {
                return Err("cancelled".into());
            }
            hash.update(&chunk);
            file.write_all(&chunk).map_err(|e| e.to_string())?;
            done += chunk.len() as u64;
            let percent = (done * 100 / total).min(100) as u8;
            if percent >= shown.saturating_add(5) || (percent == 100 && shown != 100) {
                shown = percent;
                progress(step, percent);
            }
        }
        file.flush().map_err(|e| e.to_string())?;
        if !hex(hash.finish().as_ref()).eq_ignore_ascii_case(asset.sha256) {
            return Err("the download does not match its checksum and was discarded".into());
        }
        Ok(())
    })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Windows ships `tar.exe` (bsdtar) since 2018, and it reads zip.
fn extract(zip: &Path, into: &Path) -> Result<(), String> {
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let output = Command::new(Path::new(&root).join(r"System32\tar.exe"))
        .arg("-xf")
        .arg(zip)
        .arg("-C")
        .arg(into)
        .stdin(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("cannot unpack the archive: {e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "cannot unpack the archive: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

#[cfg(test)]
mod tests {
    use std::{
        io::{Read, Write},
        net::TcpListener,
        sync::atomic::AtomicBool,
    };

    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("handsoff-voice-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sha256(bytes: &[u8]) -> String {
        hex(digest::digest(&digest::SHA256, bytes).as_ref())
    }

    /// Serves fixed bodies by path, for as many requests as there are routes
    /// times four, then stops.
    fn serve_files(routes: Vec<(&'static str, Vec<u8>)>) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for _ in 0..routes.len() * 4 {
                let Ok((mut stream, _)) = listener.accept() else {
                    return;
                };
                let mut request = [0u8; 2048];
                let n = stream.read(&mut request).unwrap_or(0);
                let head = String::from_utf8_lossy(&request[..n]).into_owned();
                let path = head.split_whitespace().nth(1).unwrap_or("").to_owned();
                match routes.iter().find(|(route, _)| *route == path) {
                    Some((_, body)) => {
                        let _ = write!(
                            stream,
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = stream.write_all(body);
                    }
                    None => {
                        let _ = stream.write_all(
                            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        );
                    }
                }
            }
        });
        port
    }

    /// A zip like the real one: a `Release` folder with the program in it.
    fn fake_engine_zip(into: &Path) -> Vec<u8> {
        let tree = into.join("tree");
        fs::create_dir_all(tree.join("Release")).unwrap();
        fs::write(
            tree.join("Release/parakeet-cli.exe"),
            b"not really a program",
        )
        .unwrap();
        let zip = into.join("fake.zip");
        let root = std::env::var_os("SystemRoot").unwrap();
        let status = Command::new(Path::new(&root).join(r"System32\tar.exe"))
            .args(["-a", "-cf"])
            .arg(&zip)
            .arg("-C")
            .arg(&tree)
            .arg("Release")
            .status()
            .unwrap();
        assert!(status.success());
        fs::read(zip).unwrap()
    }

    #[test]
    fn sha256_matches_the_published_test_vector() {
        assert_eq!(
            sha256(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn the_pinned_assets_are_well_formed() {
        for asset in [&ENGINE, &MODEL] {
            assert_eq!(asset.sha256.len(), 64);
            assert!(asset.sha256.bytes().all(|b| b.is_ascii_hexdigit()));
            assert!(asset.url.starts_with("https://"));
            assert!(asset.bytes > 500_000);
        }
    }

    #[test]
    fn a_checked_download_installs_and_a_second_call_downloads_nothing() {
        let dir = scratch("ok");
        let zip = fake_engine_zip(&dir);
        let model = b"model bytes".to_vec();
        let port = serve_files(vec![
            ("/engine.zip", zip.clone()),
            ("/model.bin", model.clone()),
        ]);
        let (engine_url, model_url) = (
            format!("http://127.0.0.1:{port}/engine.zip"),
            format!("http://127.0.0.1:{port}/model.bin"),
        );
        let engine_asset = Asset {
            url: &engine_url,
            bytes: zip.len() as u64,
            sha256: &sha256(&zip),
        };
        let model_asset = Asset {
            url: &model_url,
            bytes: model.len() as u64,
            sha256: &sha256(&model),
        };
        let target = dir.join("voice");
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join(RETIRED[0]), b"the model before this one").unwrap();
        let seen = std::sync::Mutex::new(Vec::new());
        let progress = |step, percent| seen.lock().unwrap().push((step, percent));
        let cancel = AtomicBool::new(false);
        ensure(&target, [&engine_asset, &model_asset], &progress, &cancel).unwrap();
        assert!(target.join(PROGRAM).is_file());
        assert_eq!(fs::read(target.join(parakeet::MODEL)).unwrap(), model);
        assert!(!target.join(RETIRED[0]).exists());
        let seen = seen.into_inner().unwrap();
        assert!(seen.contains(&(Step::Engine, 100)) && seen.contains(&(Step::Model, 100)));
        assert!(
            !target.join("engine.zip").exists(),
            "the archive is removed"
        );
        assert!(!target.join("engine.part").exists());
        // Nothing is listening for a second round: it must not need one.
        let nothing = Asset {
            url: "http://127.0.0.1:1/never",
            bytes: 1,
            sha256: "00",
        };
        ensure(&target, [&nothing; 2], &|_, _| {}, &cancel).unwrap();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_download_with_the_wrong_hash_is_deleted_and_never_installed() {
        let dir = scratch("bad");
        let port = serve_files(vec![("/model.bin", b"tampered".to_vec())]);
        let url = format!("http://127.0.0.1:{port}/model.bin");
        let wrong = Asset {
            url: &url,
            bytes: 8,
            sha256: &sha256(b"what was promised"),
        };
        let target = dir.join("model.bin");
        let error = fetch(
            &wrong,
            &target,
            Step::Model,
            &|_, _| {},
            &AtomicBool::new(false),
        )
        .unwrap_err();
        assert!(error.contains("checksum"), "{error}");
        assert!(!target.exists() && !target.with_extension("part").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn cancelling_leaves_no_partial_file() {
        let dir = scratch("cancel");
        let body = vec![7u8; 200_000];
        let port = serve_files(vec![("/model.bin", body.clone())]);
        let url = format!("http://127.0.0.1:{port}/model.bin");
        let asset = Asset {
            url: &url,
            bytes: body.len() as u64,
            sha256: &sha256(&body),
        };
        let target = dir.join("model.bin");
        let error = fetch(
            &asset,
            &target,
            Step::Model,
            &|_, _| {},
            &AtomicBool::new(true),
        )
        .unwrap_err();
        assert_eq!(error, "cancelled");
        assert!(!target.exists() && !target.with_extension("part").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_lead_in_is_cut_close_to_its_words() {
        let voice = [vec![0; 5_000], vec![10_000; 800], vec![0; 5_000]].concat();
        let cut = close_cut(&voice);
        assert_eq!(cut[0], 6_000);
        assert_eq!(cut.len(), 799 + 1_600);
        assert!(close_cut(&[0; 100]).is_empty());
    }

    /// Everything the button does. What is missing in the folder is downloaded.
    #[test]
    #[ignore = "needs HANDSOFF_TEST_VOICE, a folder for the voice engine, and an Italian voice"]
    fn the_real_engine_hears_its_own_lead_in_and_nothing_else() {
        let dir = PathBuf::from(std::env::var_os("HANDSOFF_TEST_VOICE").unwrap());
        prepare(&dir, "it", &|_, _| {}, &AtomicBool::new(false)).unwrap();
        assert_eq!(
            fs::read_to_string(dir.join(LEAD_IN_WORDS)).unwrap(),
            "Dimmi pure."
        );
    }
}
