//! The microphone and the speaker, through the programs of the configuration.

use std::io::{Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use crate::phrase::FRAME;

fn command(line: &[String]) -> Result<Command, String> {
    let (program, arguments) = line.split_first().ok_or("an audio command is empty")?;
    let mut command = Command::new(program);
    command.args(arguments).stderr(Stdio::null());
    Ok(command)
}

/// Gives every frame to `take` while `open` is true. Closed, no program holds the microphone.
/// Starts the program again when it ends, for a headset that goes away.
pub fn listen(
    line: Vec<String>,
    open: Arc<AtomicBool>,
    mut take: impl FnMut(&[f32]) + Send + 'static,
) {
    thread::spawn(move || loop {
        if !open.load(Ordering::Relaxed) {
            thread::sleep(Duration::from_millis(50));
            continue;
        }
        let started = command(&line)
            .and_then(|mut c| c.stdout(Stdio::piped()).spawn().map_err(|e| e.to_string()));
        match started {
            Ok(mut child) => {
                if let Some(mut sound) = child.stdout.take() {
                    let mut bytes = [0u8; FRAME * 4];
                    while open.load(Ordering::Relaxed) && sound.read_exact(&mut bytes).is_ok() {
                        let frame: Vec<f32> = samples(&bytes);
                        take(&frame);
                    }
                }
                let _ = child.kill();
                let _ = child.wait();
            }
            Err(e) => eprintln!("kepler-voice: microphone: {e}"),
        }
        if open.load(Ordering::Relaxed) {
            thread::sleep(Duration::from_secs(1));
        }
    });
}

/// One answer at a time. `stop` silences it at once, from any thread.
#[derive(Clone, Default)]
pub struct Speaker {
    playing: Arc<Mutex<Option<Child>>>,
}

impl Speaker {
    pub fn start(&self, line: &[String]) -> Result<ChildStdin, String> {
        let mut child = command(line)?
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .map_err(|e| e.to_string())?;
        let input = child.stdin.take().ok_or("the speaker takes no sound")?;
        if let Some(mut old) = self.lock().replace(child) {
            let _ = old.kill();
            let _ = old.wait();
        }
        Ok(input)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Option<Child>> {
        self.playing.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits until everything written was heard. The lock is free while it waits, so `stop` still works.
    pub fn finish(&self) {
        loop {
            match self.lock().as_mut().map(Child::try_wait) {
                Some(Ok(None)) => {}
                _ => break,
            }
            thread::sleep(Duration::from_millis(20));
        }
        self.lock().take();
    }

    pub fn stop(&self) {
        if let Some(child) = self.lock().as_mut() {
            let _ = child.kill();
        }
    }
}

/// Raw 32-bit floats, the format of the microphone, the speaker and the voice files.
pub fn samples(bytes: &[u8]) -> Vec<f32> {
    let (floats, _) = bytes.as_chunks::<4>();
    floats.iter().map(|b| f32::from_le_bytes(*b)).collect()
}

pub fn write_samples(to: &mut impl Write, samples: &[f32], volume: f32) -> std::io::Result<()> {
    let bytes: Vec<u8> = samples
        .iter()
        .flat_map(|s| (s * volume).clamp(-1.0, 1.0).to_le_bytes())
        .collect();
    to.write_all(&bytes)
}

/// Two soft notes, up when it starts listening and down when it stops.
pub fn chime(up: bool, rate: usize) -> Vec<f32> {
    let notes = if up {
        [523.25, 783.99]
    } else {
        [659.25, 440.0]
    };
    let length = rate * 9 / 100;
    let note = |frequency: f32| {
        (0..length).map(move |n| {
            let part = n as f32 / length as f32;
            let envelope = (part * std::f32::consts::PI).sin();
            0.09 * envelope * (std::f32::consts::TAU * frequency * n as f32 / rate as f32).sin()
        })
    };
    notes.into_iter().flat_map(note).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stop_silences_a_long_sound_at_once() {
        let speaker = Speaker::default();
        let _input = speaker.start(&["sleep".into(), "30".into()]).unwrap();
        let other = speaker.clone();
        let begun = std::time::Instant::now();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(100));
            other.stop();
        });
        speaker.finish();
        assert!(begun.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_chime_is_short_and_soft() {
        let sound = chime(true, 24_000);
        assert!(sound.len() < 24_000 / 4 && sound.iter().all(|s| s.abs() < 0.1));
    }
}
