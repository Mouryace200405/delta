//! Reading a note out loud, on this computer.
//!
//! The voice is Kitten TTS 2 Pico — 7M parameters, English, the Eleanor voice —
//! run through ONNX Runtime. The UI only asks for text: a worker thread
//! prepares the voice (downloading it once), phonemises and synthesises while a
//! second thread plays the chunk before, so a long note runs on without a pause
//! for the model between sentences. Nothing said here leaves the machine.

mod engine;
mod phonemes;
mod prose;
mod voices;

use std::io::Write;
use std::path::PathBuf;
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, sync_channel, Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock};

/// Something the status bar should say about the last request.
pub struct Notice {
    pub text: String,
    pub error: bool,
}

enum Job {
    Speak(String),
    Stop,
}

/// State the worker thread and the UI share.
#[derive(Default)]
struct Shared {
    /// Set when the reader should stop at the next chunk boundary.
    cancel: AtomicBool,
    /// The audio player currently running, so a stop can end it at once.
    player: Mutex<Option<Child>>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    busy: bool,
    status: String,
    notice: Option<Notice>,
}

impl Shared {
    fn begin(&self) {
        self.cancel.store(false, Ordering::SeqCst);
        let mut state = self.state.lock().unwrap_or_else(|err| err.into_inner());
        state.busy = true;
        state.status.clear();
    }

    fn finish(&self) {
        let mut state = self.state.lock().unwrap_or_else(|err| err.into_inner());
        state.busy = false;
        state.status.clear();
    }

    fn status(&self, text: &str) {
        let mut state = self.state.lock().unwrap_or_else(|err| err.into_inner());
        state.status = text.to_string();
    }

    fn fail(&self, text: String) {
        let mut state = self.state.lock().unwrap_or_else(|err| err.into_inner());
        state.notice = Some(Notice { text, error: true });
    }

    fn tell(&self, text: String) {
        let mut state = self.state.lock().unwrap_or_else(|err| err.into_inner());
        state.notice = Some(Notice { text, error: false });
    }

    fn stop_player(&self) {
        self.cancel.store(true, Ordering::SeqCst);
        let mut slot = self.player.lock().unwrap_or_else(|err| err.into_inner());
        if let Some(mut child) = slot.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn handle() -> &'static (Sender<Job>, Arc<Shared>) {
    static HANDLE: OnceLock<(Sender<Job>, Arc<Shared>)> = OnceLock::new();
    HANDLE.get_or_init(|| {
        let (tx, rx) = channel();
        let shared = Arc::new(Shared::default());
        let theirs = Arc::clone(&shared);
        let _ = std::thread::Builder::new()
            .name("delta-tts".to_string())
            .spawn(move || work(rx, theirs));
        (tx, shared)
    })
}

/// Read `text` aloud, replacing anything being read.
pub fn speak(text: &str) {
    let (tx, shared) = handle();
    shared.stop_player();
    let _ = tx.send(Job::Speak(text.to_string()));
}

/// Stop reading, and quiet the audio at once.
pub fn stop() {
    let (tx, shared) = handle();
    shared.stop_player();
    let _ = tx.send(Job::Stop);
}

/// True while a note is being read.
pub fn speaking() -> bool {
    let (_, shared) = handle();
    shared
        .state
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .busy
}

/// What the worker is doing, for the button's tooltip.
pub fn status() -> String {
    let (_, shared) = handle();
    shared
        .state
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .status
        .clone()
}

/// Take the message the status bar should show, if any.
pub fn take_notice() -> Option<Notice> {
    let (_, shared) = handle();
    shared
        .state
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .notice
        .take()
}

fn work(rx: Receiver<Job>, shared: Arc<Shared>) {
    let mut voice: Option<engine::Engine> = None;

    while let Ok(job) = rx.recv() {
        let text = match job {
            Job::Stop => continue,
            Job::Speak(text) => text,
        };

        // Several quick presses mean the last one wins.
        let (text, stopped) = drain(&rx, text);
        if stopped {
            continue;
        }

        shared.begin();
        let outcome = read(&text, &mut voice, &shared);
        // A stop is a normal ending, not something to report.
        if !shared.cancel.load(Ordering::SeqCst) {
            match outcome {
                Ok(0) => {}
                Ok(_) => shared.tell("Finished reading aloud.".to_string()),
                Err(err) => {
                    log(&err);
                    shared.fail(err);
                }
            }
        }
        shared.finish();
    }
}

/// Take every job already waiting, keeping the newest text.
fn drain(rx: &Receiver<Job>, mut text: String) -> (String, bool) {
    let mut stopped = false;
    while let Ok(job) = rx.try_recv() {
        match job {
            Job::Speak(next) => text = next,
            Job::Stop => stopped = true,
        }
    }
    (text, stopped)
}

/// Speak `text`, returning how many chunks were actually played.
fn read(
    text: &str,
    voice: &mut Option<engine::Engine>,
    shared: &Arc<Shared>,
) -> Result<usize, String> {
    let prose = prose::speakable(text);
    if prose.trim().is_empty() {
        shared.tell("There is nothing in this note to read aloud.".to_string());
        return Ok(0);
    }

    let dir = engine::model_dir();
    if voice.is_none() {
        shared.tell("Preparing the voice — the first run downloads about 13 MB.".to_string());
        shared.status("preparing the voice");
        engine::ensure_files(&dir, &|message| shared.status(message))?;
        shared.status("loading the voice");
        *voice = Some(engine::Engine::load(&dir)?);
    }
    let voice = voice.as_mut().expect("the voice was just loaded");

    let chunks = voice.chunks(&prose);
    if chunks.is_empty() {
        shared.tell("Nothing in this note can be pronounced.".to_string());
        return Ok(0);
    }

    // The player runs behind the synthesizer: while one sentence is in the
    // speakers the next is being made, so speech does not stop for the model.
    let (tx, rx) = sync_channel::<Vec<f32>>(2);
    let player = {
        let shared = Arc::clone(shared);
        std::thread::Builder::new()
            .name("delta-tts-player".to_string())
            .spawn(move || -> Option<String> {
                let mut first = true;
                for samples in rx {
                    if shared.cancel.load(Ordering::SeqCst) {
                        break;
                    }
                    if let Err(err) = play(&samples, &shared) {
                        return Some(err);
                    }
                    if first {
                        shared.tell(
                            "Reading aloud — Eleanor. Press the speaker to stop.".to_string(),
                        );
                        first = false;
                    }
                }
                None
            })
            .map_err(|err| format!("the reader could not be started: {err}"))?
    };

    shared.status("reading");
    let mut made = 0usize;
    for (index, chunk) in chunks.iter().enumerate() {
        if shared.cancel.load(Ordering::SeqCst) {
            break;
        }
        let mut samples = match voice.say(chunk, index == 0) {
            Ok(samples) => samples,
            Err(err) => {
                shared.stop_player();
                drop(tx);
                let _ = player.join();
                return Err(err);
            }
        };
        if samples.is_empty() {
            continue;
        }
        // A short breath between sentences: the model's own pauses are cut
        // off, and joined chunks would otherwise run together.
        if index + 1 < chunks.len() {
            samples.extend(std::iter::repeat(0.0f32).take(engine::SAMPLE_RATE as usize * 90 / 1000));
        }
        made += 1;
        if tx.send(samples).is_err() {
            break;
        }
    }
    drop(tx);

    let played = player
        .join()
        .map_err(|_| "the reader stopped unexpectedly".to_string())?;
    if let Some(err) = played {
        return Err(err);
    }
    if made == 0 && !shared.cancel.load(Ordering::SeqCst) {
        shared.tell("Nothing in this note can be pronounced.".to_string());
    }
    Ok(made)
}

/// Write the samples out and let the machine's own player say them.
fn play(samples: &[f32], shared: &Shared) -> Result<(), String> {
    let path = temp_wav();
    std::fs::write(&path, engine::wav(samples))
        .map_err(|err| format!("the audio could not be written: {err}"))?;
    let result = play_file(&path, shared);
    let _ = std::fs::remove_file(&path);
    result
}

/// The players to try, in order. A machine has at least one of them.
fn players() -> [(&'static str, &'static [&'static str]); 8] {
    [
        ("paplay", &[]),
        ("pw-play", &[]),
        ("aplay", &["-q"]),
        ("ffplay", &["-nodisp", "-autoexit", "-loglevel", "quiet"]),
        ("mpv", &["--no-video", "--really-quiet"]),
        ("gst-play-1.0", &["--quiet"]),
        ("cvlc", &["--play-and-exit", "--quiet"]),
        ("play", &["-q"]),
    ]
}

fn play_file(path: &std::path::Path, shared: &Shared) -> Result<(), String> {
    if let Some(program) = std::env::var_os("DELTA_TTS_PLAYER") {
        let program = program.to_string_lossy().to_string();
        if !program.trim().is_empty() {
            return play_with(&program, &[], path, shared);
        }
    }

    let mut tried: Vec<String> = Vec::new();
    for (program, flags) in players() {
        match play_with(program, flags, path, shared) {
            Ok(()) => return Ok(()),
            Err(err) => {
                if shared.cancel.load(Ordering::SeqCst) {
                    return Ok(());
                }
                tried.push(err);
            }
        }
    }

    Err(format!(
        "no audio player could play this note ({}). Install `paplay` or `pw-play`, or set DELTA_TTS_PLAYER.",
        tried.join("; ")
    ))
}

/// Run one player on the file and wait for it. A stop takes the child out of
/// the shared slot, which ends this call without an error.
fn play_with(
    program: &str,
    flags: &[&str],
    path: &std::path::Path,
    shared: &Shared,
) -> Result<(), String> {
    let mut command = std::process::Command::new(program);
    command
        .args(flags)
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());

    let child = match command.spawn() {
        Ok(child) => child,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(format!("{program} is not installed"));
        }
        Err(err) => return Err(format!("{program} could not be started: {err}")),
    };

    {
        let mut slot = shared.player.lock().unwrap_or_else(|err| err.into_inner());
        *slot = Some(child);
    }

    let waited = {
        let mut slot = shared.player.lock().unwrap_or_else(|err| err.into_inner());
        match slot.take() {
            Some(child) => child.wait_with_output(),
            // A stop took the player: nothing left to wait for.
            None => return Ok(()),
        }
    };

    match waited {
        Ok(output) if output.status.success() => Ok(()),
        Ok(output) => {
            let said = String::from_utf8_lossy(&output.stderr);
            let said = said.lines().next().unwrap_or("").trim();
            if said.is_empty() {
                Err(format!("{program} exited with {}", output.status))
            } else {
                Err(format!("{program}: {said}"))
            }
        }
        Err(err) => Err(format!("{program} failed: {err}")),
    }
}

fn temp_wav() -> PathBuf {
    std::env::temp_dir().join(format!("delta-voice-{}.wav", std::process::id()))
}

/// Keep the last failure next to the voice, so a report can be understood
/// after the status bar has moved on.
fn log(message: &str) {
    let dir = engine::model_dir();
    let _ = std::fs::create_dir_all(&dir);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_secs())
        .unwrap_or(0);
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("tts.log"))
    {
        let _ = writeln!(file, "{stamp}: {message}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn markup_is_not_read_out() {
        let said = prose::speakable("# Heading\n\n**bold** text with a [link](https://x.y)");
        assert_eq!(said, "Heading\nbold text with a link");
        assert!(!said.contains('#') && !said.contains("https"));
    }

    /// The whole path a button press takes: worker, voice, player. Ignored by
    /// default because it needs the downloaded model. Run it with
    /// `DELTA_TTS_MODEL_DIR=… cargo test -p delta-app -- --ignored pressing`.
    #[test]
    #[ignore]
    fn pressing_the_speaker_makes_sound() {
        let dir = std::env::var("DELTA_TTS_MODEL_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| engine::model_dir());
        let out = std::env::temp_dir().join(format!("delta-played-{}.wav", std::process::id()));
        let _ = std::fs::remove_file(&out);

        // A player that only copies the file it was handed, so the test hears
        // what the app would have played without opening the speakers.
        let player = std::env::temp_dir().join(format!("delta-player-{}.sh", std::process::id()));
        std::fs::write(&player, format!("#!/bin/sh\ncp \"$1\" \"{}\"\n", out.display()))
            .expect("write the fake player");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&player, std::fs::Permissions::from_mode(0o755))
                .expect("make it executable");
        }
        std::env::set_var("DELTA_TTS_PLAYER", &player);
        std::env::set_var("DELTA_TTS_MODEL_DIR", &dir);

        speak("Hello there. This is a test of reading a note aloud.");

        let start = Instant::now();
        while !speaking() {
            assert!(
                start.elapsed() < Duration::from_secs(30),
                "the reader never started"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        while speaking() {
            assert!(
                start.elapsed() < Duration::from_secs(120),
                "the reader never finished"
            );
            std::thread::sleep(Duration::from_millis(100));
        }

        let bytes = std::fs::read(&out).expect("the player received audio");
        assert_eq!(&bytes[..4], b"RIFF", "the player got a wav");
        assert!(bytes.len() > 44 + 24_000, "more than half a second of it");

        let _ = std::fs::remove_file(&player);
        let _ = std::fs::remove_file(&out);
    }
}
