//! The models, all on this machine: Silero finds speech, Whisper recognises it, Kokoro speaks.

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::{Path, PathBuf};

use ort::environment::Environment;
use ort::session::Session;
use ort::value::Tensor;
use whisper_rs::{
    FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters, WhisperState,
};

use crate::kokoro;
use crate::phrase::{FRAME, RATE};

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

/// Loads the runtime of the neural models. Once per process.
pub fn runtime(models: &Path) -> Result<Environment, String> {
    ort::init_from(models.join("libonnxruntime.so"))
        .map_err(text)?
        .build()
        .map_err(text)
}

fn session(environment: &Environment, file: PathBuf, threads: usize) -> Result<Session, String> {
    let name = file.display().to_string();
    let builder = Session::builder(environment).map_err(text)?;
    let mut builder = builder.with_intra_threads(threads).map_err(text)?;
    builder
        .commit_from_file(file)
        .map_err(|e| format!("{name}: {e}"))
}

/// How likely each frame is speech.
pub struct SpeechDetector {
    model: Session,
    before: [f32; Self::CONTEXT],
    memory: [Vec<f32>; 2],
}

impl SpeechDetector {
    /// Samples of the previous frame that the model wants again.
    const CONTEXT: usize = 64;
    const MEMORY: usize = 128;

    pub fn new(environment: &Environment, models: &Path) -> Result<Self, String> {
        let model = session(environment, models.join("silero.onnx"), 1)?;
        Ok(Self {
            model,
            before: [0.0; Self::CONTEXT],
            memory: [vec![0.0; Self::MEMORY], vec![0.0; Self::MEMORY]],
        })
    }

    pub fn probability(&mut self, frame: &[f32]) -> Result<f32, String> {
        let mut input = self.before.to_vec();
        input.extend_from_slice(frame);
        self.before.copy_from_slice(&frame[FRAME - Self::CONTEXT..]);
        let [h, c] = std::mem::take(&mut self.memory);
        let inputs = ort::inputs![
            "input" => Tensor::from_array(([1, input.len()], input)).map_err(text)?,
            "h" => Tensor::from_array(([1, 1, Self::MEMORY], h)).map_err(text)?,
            "c" => Tensor::from_array(([1, 1, Self::MEMORY], c)).map_err(text)?,
        ];
        let outputs = self.model.run(inputs).map_err(text)?;
        let read = |name: &str| {
            outputs[name]
                .try_extract_tensor::<f32>()
                .map(|(_, data)| data.to_vec())
                .map_err(text)
        };
        self.memory = [read("hn")?, read("cn")?];
        read("speech_probs")?
            .first()
            .copied()
            .ok_or_else(|| "the speech detector gave nothing".into())
    }
}

/// Whisper. The state stays between phrases, so the memory of the card is taken once.
pub struct Recogniser {
    state: WhisperState,
    language: String,
    hint: String,
    threads: c_int,
}

impl Recogniser {
    pub fn new(model: &Path, language: &str, hint: &str) -> Result<Self, String> {
        whisper_rs::install_logging_hooks();
        // A graphics card that is full ends the whole program inside the library, where nothing can be caught. So a
        // start that did not get past this point leaves a mark, and the next one uses the processor.
        let mark = model.with_extension("loading");
        let died = mark.exists();
        if died {
            eprintln!("kepler-voice: the last start ended while loading the recogniser, so this one uses the processor");
        }
        let _ = std::fs::write(&mark, "");
        let options = WhisperContextParameters {
            use_gpu: !died,
            flash_attn: true,
            ..Default::default()
        };
        let context = WhisperContext::new_with_params(model, options)
            .map_err(|e| format!("{}: {e}", model.display()))?;
        let state = context.create_state().map_err(text)?;
        let _ = std::fs::remove_file(&mark);
        let cores = std::thread::available_parallelism().map_or(4, usize::from);
        let mut new = Self {
            state,
            language: language.into(),
            hint: hint.into(),
            threads: (cores / 2).clamp(1, 4) as c_int,
        };
        // The first run prepares the card and takes seconds: not while somebody waits.
        new.text(&vec![0.0; RATE])?;
        Ok(new)
    }

    pub fn text(&mut self, samples: &[f32]) -> Result<String, String> {
        let mut options = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        options.set_language(Some(&self.language));
        if !self.hint.is_empty() {
            options.set_initial_prompt(&self.hint);
        }
        options.set_n_threads(self.threads);
        options.set_no_context(true);
        options.set_temperature(0.0);
        options.set_temperature_inc(0.0);
        options.set_suppress_nst(true);
        options.set_print_progress(false);
        options.set_print_realtime(false);
        options.set_print_special(false);
        options.set_print_timestamps(false);
        // Below one second the recogniser returns nothing.
        let mut padded = samples.to_vec();
        padded.resize(samples.len().max(RATE * 11 / 10), 0.0);
        self.state.full(options, &padded).map_err(text)?;
        let mut out = String::new();
        for segment in self.state.as_iter() {
            out.push_str(&segment.to_str_lossy().map_err(text)?);
        }
        Ok(out.split_whitespace().collect::<Vec<_>>().join(" "))
    }
}

/// The phonemes of a text, from espeak-ng, called in the process.
struct Phonemes {
    // The library must outlive the function pointer, so it is kept.
    _library: libloading::Library,
    read: unsafe extern "C" fn(*mut *const c_void, c_int, c_int) -> *const c_char,
}

impl Phonemes {
    fn new(models: &Path, language: &str) -> Result<Self, String> {
        let folder = CString::new(models.display().to_string()).map_err(text)?;
        let voice = CString::new(language).map_err(text)?;
        // SAFETY: the names and the types are those of speak_lib.h of espeak-ng 1.52, the strings outlive
        // the calls, and only the thread that owns this value calls the library.
        unsafe {
            let library = libloading::Library::new(models.join("libespeak-ng.so")).map_err(text)?;
            let start = library
                .get::<unsafe extern "C" fn(c_int, c_int, *const c_char, c_int) -> c_int>(
                    b"espeak_Initialize\0",
                )
                .map_err(text)?;
            // 2: no sound of its own. 0x8000: return an error instead of ending the process.
            if start(2, 0, folder.as_ptr(), 0x8000) <= 0 {
                return Err(format!("espeak-ng found no data in {}", models.display()));
            }
            let choose = library
                .get::<unsafe extern "C" fn(*const c_char) -> c_int>(b"espeak_SetVoiceByName\0")
                .map_err(text)?;
            if choose(voice.as_ptr()) != 0 {
                return Err(format!("espeak-ng does not speak {language}"));
            }
            let read = *library.get(b"espeak_TextToPhonemes\0").map_err(text)?;
            Ok(Self {
                _library: library,
                read,
            })
        }
    }

    fn of(&self, words: &str) -> Result<String, String> {
        let words = CString::new(words).map_err(text)?;
        let mut rest: *const c_void = words.as_ptr().cast();
        let mut out = String::new();
        while !rest.is_null() {
            // SAFETY: `rest` points into `words`, which lives through the loop; the answer is read before the
            // next call overwrites it. 1: the text is UTF-8. 2: answer in the phonetic alphabet.
            let part = unsafe {
                let part = (self.read)(&mut rest, 1, 2);
                if part.is_null() {
                    break;
                }
                CStr::from_ptr(part).to_string_lossy().into_owned()
            };
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(part.trim());
        }
        // "(en)...(it)" marks a word read in another language.
        let mut inside = false;
        Ok(out
            .chars()
            .filter(|c| {
                let mark = *c == '(' || *c == ')';
                inside = (inside || *c == '(') && *c != ')';
                !mark && !inside
            })
            .collect())
    }
}

pub struct Voice {
    model: Session,
    styles: Vec<f32>,
    phonemes: Phonemes,
    speed: f32,
}

impl Voice {
    pub fn new(
        environment: &Environment,
        models: &Path,
        voice: &str,
        language: &str,
        speed: f32,
    ) -> Result<Self, String> {
        let file = models.join("voices").join(format!("{voice}.f32"));
        let bytes = std::fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        let styles = crate::audio::samples(&bytes);
        let language = if language == "en" { "en-us" } else { language };
        Ok(Self {
            model: session(environment, models.join("kokoro-v1.0.onnx"), 4)?,
            styles,
            phonemes: Phonemes::new(models, language)?,
            speed,
        })
    }

    pub fn phonemes(&self, sentence: &str) -> Result<String, String> {
        let mut out = String::new();
        for (words, marks) in kokoro::clauses(sentence) {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(&self.phonemes.of(words)?);
            out.push_str(&marks);
        }
        Ok(out)
    }

    /// Sound at [`kokoro::RATE`].
    pub fn speak(&mut self, sentence: &str) -> Result<Vec<f32>, String> {
        let tokens = kokoro::tokens(&self.phonemes(sentence)?);
        if tokens.is_empty() {
            return Ok(vec![]);
        }
        let style = kokoro::style(&self.styles, tokens.len())
            .ok_or("the voice file is empty")?
            .to_vec();
        let mut ids = vec![0];
        ids.extend(tokens);
        ids.push(0);
        let inputs = ort::inputs![
            "input_ids" => Tensor::from_array(([1, ids.len()], ids)).map_err(text)?,
            "style" => Tensor::from_array(([1, kokoro::STYLE], style)).map_err(text)?,
            "speed" => Tensor::from_array(([1], vec![self.speed])).map_err(text)?,
        ];
        let outputs = self.model.run(inputs).map_err(text)?;
        outputs["waveform"]
            .try_extract_tensor::<f32>()
            .map(|(_, sound)| sound.to_vec())
            .map_err(text)
    }
}
