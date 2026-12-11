//! The voice itself: Kitten TTS 2 Pico through ONNX Runtime.
//!
//! The model is downloaded once into `~/.config/delta/tts` (about 13 MB) and
//! then runs on this computer's CPU. Nothing said here leaves the machine.

use super::phonemes::Phonemes;
use super::voices::{self, Pack};
use ort::environment::Environment;
use ort::session::Session;
use ort::value::Tensor;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// 24 kHz, mono, as the model was trained.
pub const SAMPLE_RATE: u32 = 24_000;

/// The voice this app reads with: Eleanor, the model's default English voice.
pub const VOICE: &str = "eleanor";

const REPOSITORY: &str = "https://huggingface.co/KittenML/kitten-tts-2-pico/resolve/main";

/// Every file the English voice needs, with the size below which a copy is
/// treated as a broken download.
const FILES: [(&str, u64); 4] = [
    ("vocab.json", 512),
    ("g2p/cmu_misaki_us.json", 3_000_000),
    ("voices_en.npz", 2_000_000),
    ("kitten_tts_2_pico_en.onnx", 7_000_000),
];

/// Where the voice files live: beside the settings, never inside a vault.
/// `DELTA_TTS_MODEL_DIR` points at another copy, for tests and for a shared
/// download.
pub fn model_dir() -> PathBuf {
    std::env::var_os("DELTA_TTS_MODEL_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| crate::app::config_dir().join("tts"))
}

/// A loaded voice: the model session, its alphabet and its style table.
pub struct Engine {
    /// ONNX Runtime allows one environment per process; it outlives every
    /// session made in it.
    _environment: Environment,
    session: Session,
    phonemes: Phonemes,
    pack: Pack,
}

fn environment() -> Result<Environment, String> {
    static ENV: OnceLock<Environment> = OnceLock::new();
    if let Some(environment) = ENV.get() {
        return Ok(environment.clone());
    }
    let environment = ort::init()
        .build()
        .map_err(|err| format!("ONNX Runtime could not be started: {err}"))?;
    Ok(ENV.get_or_init(|| environment).clone())
}

impl Engine {
    /// Load the voice from `dir`, which `ensure_files` has already filled.
    pub fn load(dir: &Path) -> Result<Self, String> {
        let vocab = std::fs::read_to_string(dir.join("vocab.json"))
            .map_err(|err| format!("vocab.json could not be read: {err}"))?;
        let lexicon = std::fs::read_to_string(dir.join("g2p/cmu_misaki_us.json"))
            .map_err(|err| format!("the word list could not be read: {err}"))?;
        let npz = std::fs::read(dir.join("voices_en.npz"))
            .map_err(|err| format!("the voice pack could not be read: {err}"))?;

        let phonemes = Phonemes::new(&vocab, &lexicon)?;
        let pack = voices::load(&npz, VOICE)?;

        let environment = environment()?;
        let builder = Session::builder(&environment)
            .map_err(|err| format!("the voice model could not be started: {err}"))?;
        let mut builder = builder
            .with_intra_threads(2)
            .map_err(|err| format!("the voice model could not be set up: {err}"))?;
        let mut session = builder
            .commit_from_file(dir.join("kitten_tts_2_pico_en.onnx"))
            .map_err(|err| format!("the voice model could not be started: {err}"))?;

        // The first call builds the graph's memory plans; doing it here keeps
        // the delay out of the first spoken sentence.
        let _ = session.run(ort::inputs! {
            "input_ids" => Tensor::from_array(([1i64, 5i64], vec![0i64, 16, 43, 10, 0]))
                .map_err(|err| err.to_string())?,
            "style" => Tensor::from_array(([1i64, 256i64], pack.row(4).to_vec()))
                .map_err(|err| err.to_string())?,
            "speed" => Tensor::from_array(([1i64], vec![1.0f32])).map_err(|err| err.to_string())?,
        });

        Ok(Self {
            _environment: environment,
            session,
            phonemes,
            pack,
        })
    }

    /// Text cut into sayable chunks.
    pub fn chunks(&self, text: &str) -> Vec<String> {
        self.phonemes.chunks(text)
    }

    /// One chunk as audio. `keep_start` keeps the opening pause of the first
    /// chunk (later chunks run straight on from the one before).
    pub fn say(&mut self, phonemes: &str, keep_start: bool) -> Result<Vec<f32>, String> {
        let tokens = self.phonemes.tokens(phonemes);
        if tokens.len() <= 3 {
            return Ok(Vec::new());
        }
        let style = self.pack.row(tokens.len() - 1).to_vec();

        let inputs = ort::inputs! {
            "input_ids" => Tensor::from_array(([1i64, tokens.len() as i64], tokens))
                .map_err(|err| format!("the text could not be prepared: {err}"))?,
            "style" => Tensor::from_array(([1i64, 256i64], style))
                .map_err(|err| format!("the voice style could not be prepared: {err}"))?,
            "speed" => Tensor::from_array(([1i64], vec![1.0f32]))
                .map_err(|err| format!("the speed could not be prepared: {err}"))?,
        };
        let outputs = self
            .session
            .run(inputs)
            .map_err(|err| format!("the voice could not speak: {err}"))?;

        let (_, wave) = outputs["waveform"]
            .try_extract_tensor::<f32>()
            .map_err(|err| format!("the voice returned no audio: {err}"))?;
        let (_, durations) = outputs["durations"]
            .try_extract_tensor::<i64>()
            .map_err(|err| format!("the voice returned no timing: {err}"))?;

        Ok(trim(wave, durations, keep_start))
    }
}

/// Cut the model's padding pauses the way its own reference does, then fade
/// both ends so joined chunks never click.
fn trim(wave: &[f32], durations: &[i64], keep_start: bool) -> Vec<f32> {
    let wave: Vec<f32> = wave.iter().map(|sample| sample.clamp(-1.0, 1.0)).collect();
    if wave.is_empty() {
        return wave;
    }

    let total: i64 = durations.iter().sum();
    let per_frame = if total > 0 {
        ((wave.len() as f64 / total as f64).round() as usize).max(1)
    } else {
        600
    };
    let lead = if keep_start {
        0
    } else {
        (durations.first().copied().unwrap_or(0) - 1).max(0) as usize * per_frame
    };
    let trail = (durations.last().copied().unwrap_or(0) - 1).max(0) as usize * per_frame;

    let mut out = if lead + trail + per_frame < wave.len() {
        wave[lead..wave.len() - trail].to_vec()
    } else {
        wave
    };

    // ~5 ms fades at 24 kHz.
    let fade = (120).min(out.len() / 8);
    for index in 0..fade {
        let gain = index as f32 / fade as f32;
        out[index] *= gain;
        let last = out.len() - 1 - index;
        out[last] *= gain;
    }
    out
}

/// A 16-bit mono WAV of these samples, ready for any player on the machine.
pub fn wav(samples: &[f32]) -> Vec<u8> {
    let data_len = samples.len() * 2;
    let mut out = Vec::with_capacity(44 + data_len);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&((36 + data_len) as u32).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    out.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(data_len as u32).to_le_bytes());
    for sample in samples {
        let value = (sample.clamp(-1.0, 1.0) * 32767.0) as i16;
        out.extend_from_slice(&value.to_le_bytes());
    }
    out
}

/// Make sure every model file is on disk, downloading what is missing.
pub fn ensure_files(dir: &Path, say: &dyn Fn(&str)) -> Result<(), String> {
    for (name, least) in FILES {
        let target = dir.join(name);
        let ok = std::fs::metadata(&target)
            .map(|meta| meta.len() >= least)
            .unwrap_or(false);
        if ok {
            continue;
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|err| format!("{} could not be created: {err}", parent.display()))?;
        }
        say(&format!("downloading {name}"));
        fetch(&format!("{REPOSITORY}/{name}"), &target)?;
    }
    Ok(())
}

/// One file over https, with whichever downloader the machine has.
fn fetch(url: &str, target: &Path) -> Result<(), String> {
    let part = target.with_extension("part");
    let attempts: [(&str, &[&str]); 2] = [
        ("curl", &["-fsSL", "--retry", "2", "-o"]),
        ("wget", &["-q", "-O"]),
    ];

    let mut last = String::new();
    for (program, flags) in attempts {
        let mut command = std::process::Command::new(program);
        command.args(flags).arg(&part).arg(url);
        match command.status() {
            Ok(status) if status.success() => {
                std::fs::rename(&part, target)
                    .map_err(|err| format!("{url} could not be saved: {err}"))?;
                return Ok(());
            }
            Ok(status) => last = format!("{program} exited with {status}"),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                last = format!("{program} is not installed");
            }
            Err(err) => last = format!("{program} failed: {err}"),
        }
    }
    let _ = std::fs::remove_file(&part);

    Err(format!(
        "the voice could not be downloaded ({last}). Put the files from {REPOSITORY} into {} yourself and try again.",
        target
            .parent()
            .map(|dir| dir.display().to_string())
            .unwrap_or_default()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wav_header_describes_the_audio() {
        let bytes = wav(&[0.0, 1.0, -1.0]);
        assert_eq!(&bytes[..4], b"RIFF");
        assert_eq!(&bytes[8..12], b"WAVE");
        assert_eq!(u32::from_le_bytes([bytes[24], bytes[25], bytes[26], bytes[27]]), SAMPLE_RATE);
        assert_eq!(u16::from_le_bytes([bytes[22], bytes[23]]), 1, "mono");
        assert_eq!(u16::from_le_bytes([bytes[34], bytes[35]]), 16, "16-bit");
        assert_eq!(bytes.len(), 44 + 6);
    }

    #[test]
    fn the_padding_pauses_are_cut() {
        // 10 frames of audio at 1200 samples a frame, three of lead and three
        // of trail.
        let wave = vec![0.5f32; 12_000];
        let durations = vec![3i64, 4, 3];
        assert_eq!(trim(&wave, &durations, true).len(), 12_000 - 2 * 1200);
        assert_eq!(
            trim(&wave, &durations, false).len(),
            12_000 - 2 * 1200 - 2 * 1200,
            "later chunks also drop their opening pause"
        );
    }

    /// Loads the real voice and says one sentence. Ignored by default: it
    /// needs the downloaded model. Run it with
    /// `DELTA_TTS_MODEL_DIR=… cargo test -p delta-app -- --ignored the_voice`.
    #[test]
    #[ignore]
    fn the_voice_says_a_sentence() {
        let dir = std::env::var("DELTA_TTS_MODEL_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| model_dir());
        assert!(
            dir.join("kitten_tts_2_pico_en.onnx").exists(),
            "no voice model in {}",
            dir.display()
        );

        let mut engine = Engine::load(&dir).expect("the voice loads");
        let chunks = engine.chunks("Hello there, this is a test of the voice.");
        assert!(!chunks.is_empty(), "the sentence phonemises");

        let samples = engine.say(&chunks[0], true).expect("the voice speaks");
        assert!(
            samples.len() > 12_000,
            "at least half a second of audio, got {} samples",
            samples.len()
        );
        assert!(
            samples.iter().any(|sample| sample.abs() > 0.01),
            "the audio is not silence"
        );

        let out = std::env::temp_dir().join("delta-voice-test.wav");
        std::fs::write(&out, wav(&samples)).expect("write the wav");
        eprintln!("wrote {} ({} samples)", out.display(), samples.len());
    }

    /// Downloads the voice into a scratch directory, the way a first run does.
    #[test]
    #[ignore]
    fn the_voice_downloads_when_missing() {
        let dir =
            std::env::temp_dir().join(format!("delta-tts-download-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);

        let announced = std::sync::Mutex::new(Vec::new());
        ensure_files(&dir, &|message| {
            announced
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .push(message.to_string())
        })
        .expect("the voice downloads");

        for (name, least) in FILES {
            let size = std::fs::metadata(dir.join(name))
                .unwrap_or_else(|err| panic!("{name}: {err}"))
                .len();
            assert!(size >= least, "{name} came out {size} bytes");
        }
        assert!(
            !announced
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .is_empty(),
            "the download is announced to the status bar"
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn every_model_file_is_expected() {
        for (name, least) in FILES {
            assert!(least > 0, "{name} needs a size");
        }
    }
}
