//! The free voice engine: whisper.cpp's server, fetched once, checked against
//! a pinned sha256 and run on this computer for as long as a session lasts.
//!
//! Nothing here is trusted by name or by address. A file that does not match
//! its hash is deleted and never run. Windows only, like the window that
//! drives it; anywhere else, run any OpenAI-compatible transcriber yourself
//! and point `HANDSOFF_STT_ENDPOINT` at it.
use std::{
    fs,
    io::{self, Write},
    net::TcpListener,
    os::windows::{io::AsRawHandle, process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use futures::StreamExt;
use handsoff::settings;
use ring::digest;
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE},
    System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject,
    },
};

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

/// Whisper "small", multilingual, 5-bit: good Italian at a third of the size.
/// Pinned to a revision of the repository, not to `main`, which can move.
pub const MODEL: Asset<'static> = Asset {
    url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-small-q5_1.bin",
    bytes: 190_085_487,
    sha256: "ae85e4a935d7a567bd102fe55afc16bb595bdb618e11b2fc7591bc08120411bb",
};

/// Silero's voice detector, under a megabyte: a knock or a fan is dropped
/// before whisper can hear words in it.
pub const DETECTOR: Asset<'static> = Asset {
    url: "https://huggingface.co/ggml-org/whisper-vad/resolve/9ffd54a1e1ee413ddf265af9913beaf518d1639b/ggml-silero-v5.1.2.bin",
    bytes: 885_098,
    sha256: "29940d98d42b91fbd05ce489f3ecf7c72f0a42f027e4875919a28fb4c04ea2cf",
};

const DETECTOR_FILE: &str = "ggml-silero-v5.1.2.bin";
/// Spelling to imitate. Whisper then writes sites as addresses and expects commands.
const ITALIAN_EXAMPLES: &str = "Vai su ilfattoquotidiano.it. Apri repubblica.it. \
    Vai su youtube.com. Metti a schermo intero. Chiudi la scheda. Apri Google Chrome.";
const MODEL_FILE: &str = "ggml-small-q5_1.bin";
const SERVER_IN_ARCHIVE: &str = "Release/whisper-server.exe";

/// What a download is, for the progress line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Engine,
    Model,
}

pub struct Engine {
    pub server: PathBuf,
    pub model: PathBuf,
    pub detector: PathBuf,
}

/// `~/.config/handsoff/voice`: the server and the model live beside the keys.
pub fn dir_in(config: &Path) -> PathBuf {
    config.join("voice")
}

fn server_path(dir: &Path) -> PathBuf {
    dir.join("engine").join(SERVER_IN_ARCHIVE)
}

fn model_path(dir: &Path) -> PathBuf {
    dir.join(MODEL_FILE)
}

/// Every file is there. Only a verified download is ever renamed into place.
pub fn installed(dir: &Path) -> Option<Engine> {
    let engine = Engine {
        server: server_path(dir),
        model: model_path(dir),
        detector: dir.join(DETECTOR_FILE),
    };
    [&engine.server, &engine.model, &engine.detector]
        .iter()
        .all(|file| file.is_file())
        .then_some(engine)
}

/// Everything needed, fetched if it is missing. `progress` hears the percent
/// of each download; setting `cancel` abandons it and leaves no partial file.
pub fn ensure(
    dir: &Path,
    progress: &dyn Fn(Step, u8),
    cancel: &AtomicBool,
) -> Result<Engine, String> {
    ensure_with(dir, [&ENGINE, &MODEL, &DETECTOR], progress, cancel)
}

fn ensure_with(
    dir: &Path,
    [engine, model, detector]: [&Asset; 3],
    progress: &dyn Fn(Step, u8),
    cancel: &AtomicBool,
) -> Result<Engine, String> {
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    if !server_path(dir).is_file() {
        let zip = dir.join("engine.zip");
        fetch(engine, &zip, Step::Engine, progress, cancel)?;
        let (part, done) = (dir.join("engine.part"), dir.join("engine"));
        let _ = fs::remove_dir_all(&part);
        let _ = fs::remove_dir_all(&done);
        let unpacked = fs::create_dir_all(&part)
            .map_err(|e| e.to_string())
            .and_then(|()| extract(&zip, &part))
            .and_then(|()| {
                if part.join(SERVER_IN_ARCHIVE).is_file() {
                    Ok(())
                } else {
                    Err("the archive has no whisper-server.exe".into())
                }
            });
        let _ = fs::remove_file(&zip);
        if let Err(error) = unpacked {
            let _ = fs::remove_dir_all(&part);
            return Err(error);
        }
        fs::rename(&part, &done).map_err(|e| e.to_string())?;
    }
    if !model_path(dir).is_file() {
        fetch(model, &model_path(dir), Step::Model, progress, cancel)?;
    }
    let to = dir.join(DETECTOR_FILE);
    if !to.is_file() {
        // Over in a second: not worth a progress line.
        fetch(detector, &to, Step::Model, &|_, _| {}, cancel)?;
    }
    installed(dir).ok_or_else(|| "the voice engine is incomplete".into())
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

/// A port nobody listens on right now, to hand to the server.
pub fn free_port() -> io::Result<u16> {
    Ok(TcpListener::bind("127.0.0.1:0")?.local_addr()?.port())
}

/// The server's arguments: this computer only, and the path the program asks.
fn server_args(engine: &Engine, language: &str, port: u16, threads: usize) -> Vec<String> {
    let mut args = vec![
        "-m".into(),
        engine.model.display().to_string(),
        "-l".into(),
        language.into(),
        "--host".into(),
        "127.0.0.1".into(),
        "--port".into(),
        port.to_string(),
        "--inference-path".into(),
        "/v1/audio/transcriptions".into(),
        "-t".into(),
        threads.to_string(),
        // Noise is not transcribed as "[BLANK_AUDIO]" or "(musica)".
        "--suppress-nst".into(),
        "--vad".into(),
        "--vad-model".into(),
        engine.detector.display().to_string(),
        // Retrying a doubtful clip multiplies the wait and rarely helps.
        "--no-fallback".into(),
    ];
    if language == "it" {
        args.extend(["--prompt".into(), ITALIAN_EXAMPLES.into()]);
    }
    args
}

/// The address to give the program: it appends `/audio/transcriptions`.
pub fn endpoint(port: u16) -> String {
    format!("http://127.0.0.1:{port}/v1")
}

pub fn serve(engine: &Engine, language: &str, port: u16) -> io::Result<Child> {
    let threads = std::thread::available_parallelism().map_or(4, |n| (n.get() / 2).clamp(2, 8));
    let mut command = Command::new(&engine.server);
    command
        .args(server_args(engine, language, port, threads))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW);
    if let Some(folder) = engine.server.parent() {
        command.current_dir(folder);
    }
    command.spawn()
}

/// The server listens once the model is loaded, which takes a few seconds.
pub fn wait_ready(
    server: &mut Child,
    port: u16,
    within: Duration,
    cancel: &AtomicBool,
) -> Result<(), String> {
    let until = Instant::now() + within;
    while Instant::now() < until {
        if cancel.load(Ordering::Relaxed) {
            return Err("cancelled".into());
        }
        if let Ok(Some(status)) = server.try_wait() {
            return Err(format!("the voice engine stopped ({status})"));
        }
        if settings::reachable("127.0.0.1", port, Duration::from_millis(250)) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    Err("the voice engine did not start in time".into())
}

/// A Windows job that kills whatever is in it when its handle closes. The
/// server joins it, so a window that crashes does not leave one running.
pub struct Job(HANDLE);

// SAFETY: a job handle is a kernel object usable from any thread.
unsafe impl Send for Job {}
// SAFETY: as above; the handle is only read, and closed once on drop.
unsafe impl Sync for Job {}

impl Job {
    pub fn new() -> io::Result<Self> {
        // SAFETY: no attributes and no name: a plain unnamed job.
        let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if job.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: all-zero is the documented starting value of this plain struct.
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: `limits` is a live struct of exactly the size passed with its class.
        let set = unsafe {
            SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                std::ptr::from_ref(&limits).cast(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };
        if set == 0 {
            let error = io::Error::last_os_error();
            // SAFETY: the handle was just created and is not used again.
            unsafe { CloseHandle(job) };
            return Err(error);
        }
        Ok(Self(job))
    }

    pub fn adopt(&self, child: &Child) -> io::Result<()> {
        // SAFETY: both handles are live: the job is ours and `child` owns its process handle.
        if unsafe { AssignProcessToJobObject(self.0, child.as_raw_handle() as HANDLE) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: the handle is ours, and this is the only place that closes it.
        unsafe { CloseHandle(self.0) };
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

    /// A zip like the real one: a `Release` folder with the server in it.
    fn fake_engine_zip(into: &Path) -> Vec<u8> {
        let tree = into.join("tree");
        fs::create_dir_all(tree.join("Release")).unwrap();
        fs::write(tree.join(SERVER_IN_ARCHIVE), b"not really a server").unwrap();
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
        for asset in [&ENGINE, &MODEL, &DETECTOR] {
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
        let seen = std::sync::Mutex::new(Vec::new());
        let progress = |step, percent| seen.lock().unwrap().push((step, percent));
        let cancel = AtomicBool::new(false);
        let found = ensure_with(
            &target,
            [&engine_asset, &model_asset, &model_asset],
            &progress,
            &cancel,
        )
        .unwrap();
        assert!(found.server.is_file() && found.model.is_file());
        assert_eq!(fs::read(&found.model).unwrap(), model);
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
        ensure_with(&target, [&nothing; 3], &|_, _| {}, &cancel).unwrap();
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
    fn the_server_listens_on_this_computer_only_at_the_path_the_program_asks() {
        let engine = Engine {
            server: PathBuf::from(r"C:\v\server.exe"),
            model: PathBuf::from(r"C:\v\model.bin"),
            detector: PathBuf::from(r"C:\v\vad.bin"),
        };
        let args = server_args(&engine, "it", 4321, 4);
        let after = |flag: &str| &args[args.iter().position(|a| a == flag).unwrap() + 1];
        assert_eq!(after("--host"), "127.0.0.1");
        assert_eq!(after("--port"), "4321");
        assert_eq!(after("-l"), "it");
        assert_eq!(after("--vad-model"), r"C:\v\vad.bin");
        assert!(after("--prompt").contains("ilfattoquotidiano.it"));
        assert!(!server_args(&engine, "en", 1, 4).contains(&"--prompt".to_owned()));
        assert_eq!(after("--inference-path"), "/v1/audio/transcriptions");
        assert_eq!(endpoint(4321), "http://127.0.0.1:4321/v1");
    }

    #[test]
    fn a_job_kills_what_it_holds_when_it_closes() {
        let job = Job::new().unwrap();
        let root = std::env::var_os("SystemRoot").unwrap();
        let mut sleeper = Command::new(Path::new(&root).join(r"System32\ping.exe"))
            .args(["-n", "60", "127.0.0.1"])
            .stdout(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .unwrap();
        job.adopt(&sleeper).unwrap();
        assert!(sleeper.try_wait().unwrap().is_none());
        drop(job);
        let until = Instant::now() + Duration::from_secs(5);
        while sleeper.try_wait().unwrap().is_none() {
            assert!(Instant::now() < until, "the process outlived its job");
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}
