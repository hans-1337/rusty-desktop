// SPDX-License-Identifier: GPL-3.0-only

//! Short sounds for changes of the volume and such.
//!
//! The built-in ones are computed: a few falling tones, so there are no sound
//! files to install. To add another one, add a line to `NAMES` and to `tones`.
//! A program of the sound server plays them.

use std::{
    env,
    f32::consts::TAU,
    fs, io,
    path::PathBuf,
    process::{Command, Stdio},
    sync::mpsc::{self, Sender},
    thread,
    time::Duration,
};

use crate::{lang::t, modules::installed};

/// The built-in sounds, as they are called in the settings file.
pub const NAMES: [&str; 6] = ["drop", "low", "click", "wood", "bell", "bubble"];

pub fn label(name: &str) -> &'static str {
    match name {
        "drop" => t("Drop", "Kapka"),
        "low" => t("Low drop", "Hluboká kapka"),
        "click" => t("Click", "Cvaknutí"),
        "wood" => t("Wood", "Dřevo"),
        "bell" => t("Bell", "Zvonek"),
        "bubble" => t("Bubble", "Bublina"),
        _ => t("Own sound", "Vlastní zvuk"),
    }
}

/// One tone of a sound.
struct Tone {
    /// In hertz, at the start and at the end.
    pitch: (f32, f32),
    /// How fast it fades away, in seconds.
    fade: f32,
    loudness: f32,
}

const fn tone(from: f32, to: f32, fade: f32, loudness: f32) -> Tone {
    Tone {
        pitch: (from, to),
        fade,
        loudness,
    }
}

fn tones(name: &str) -> &'static [Tone] {
    match name {
        "low" => const { &[tone(520.0, 300.0, 0.05, 0.8), tone(260.0, 150.0, 0.05, 0.4)] },
        "click" => {
            const {
                &[
                    tone(2600.0, 1900.0, 0.006, 0.8),
                    tone(900.0, 700.0, 0.01, 0.4),
                ]
            }
        }
        "wood" => {
            const {
                &[
                    tone(840.0, 800.0, 0.018, 0.8),
                    tone(1720.0, 1700.0, 0.009, 0.4),
                ]
            }
        }
        "bell" => {
            const {
                &[
                    tone(1318.0, 1318.0, 0.11, 0.5),
                    tone(2637.0, 2637.0, 0.06, 0.25),
                    tone(3951.0, 3951.0, 0.03, 0.12),
                ]
            }
        }
        "bubble" => const { &[tone(380.0, 1050.0, 0.04, 0.8)] },
        _ => {
            const {
                &[
                    tone(1000.0, 640.0, 0.035, 0.7),
                    tone(2000.0, 1280.0, 0.015, 0.2),
                ]
            }
        }
    }
}

const RATE: u32 = 48000;

/// As a WAV file.
fn wave(name: &str) -> Vec<u8> {
    let tones = tones(name);
    let longest = tones.iter().map(|tone| tone.fade).fold(0.0, f32::max);
    // After six times that, nothing can be heard anymore.
    let count = (longest * 6.0 * RATE as f32) as usize;
    let mut angles = vec![0.0f32; tones.len()];
    let mut samples = Vec::with_capacity(count * 2);
    for index in 0..count {
        let time = index as f32 / RATE as f32;
        let mut value = 0.0;
        for (tone, angle) in tones.iter().zip(&mut angles) {
            let (from, to) = tone.pitch;
            let pitch = to + (from - to) * (-time / tone.fade).exp();
            *angle = (*angle + TAU * pitch / RATE as f32) % TAU;
            value += angle.sin() * tone.loudness * (-time / tone.fade).exp();
        }
        // Starting too suddenly would crackle.
        value *= (time / 0.002).min(1.0);
        samples.extend(((value.clamp(-1.0, 1.0) * 0.6 * 32767.0) as i16).to_le_bytes());
    }
    let size = samples.len() as u32;
    let mut file = Vec::with_capacity(samples.len() + 44);
    file.extend(b"RIFF");
    file.extend((size + 36).to_le_bytes());
    file.extend(b"WAVEfmt ");
    file.extend(16u32.to_le_bytes());
    // Plain numbers, one channel.
    file.extend(1u16.to_le_bytes());
    file.extend(1u16.to_le_bytes());
    file.extend(RATE.to_le_bytes());
    file.extend((RATE * 2).to_le_bytes());
    file.extend(2u16.to_le_bytes());
    file.extend(16u16.to_le_bytes());
    file.extend(b"data");
    file.extend(size.to_le_bytes());
    file.extend(samples);
    file
}

/// The file to play. Built-in sounds are written the first time.
fn file(sound: &str) -> io::Result<PathBuf> {
    if !NAMES.contains(&sound) {
        let path = PathBuf::from(sound);
        return match (sound.strip_prefix("~/"), env::home_dir()) {
            (Some(rest), Some(home)) => Ok(home.join(rest)),
            _ => Ok(path),
        };
    }
    let folder = env::var_os("XDG_RUNTIME_DIR").unwrap_or_else(|| "/tmp".into());
    let folder = PathBuf::from(folder).join("rusty-desktop-sounds");
    let path = folder.join(format!("{sound}.wav"));
    let sound = wave(sound);
    // A leftover of an older version has another size.
    if !path
        .metadata()
        .is_ok_and(|file| file.len() == sound.len() as u64)
    {
        fs::create_dir_all(&folder)?;
        let temporary = folder.join(format!("{}", std::process::id()));
        fs::write(&temporary, sound)?;
        fs::rename(temporary, &path)?;
    }
    Ok(path)
}

/// Plays a sound and waits for its end. `loudness` goes from 0.0 to 1.0.
pub fn play(sound: &str, loudness: f32) {
    if sound == "off" || sound.is_empty() || loudness <= 0.0 {
        return;
    }
    let path = match file(sound) {
        Ok(path) => path,
        Err(err) => return eprintln!("Couldn't write the sound {sound}: {err}"),
    };
    // The first one understands more kinds of files.
    let mut command = if installed("paplay") {
        let mut command = Command::new("paplay");
        let volume = (loudness.min(1.0) * 65536.0) as u32;
        command.arg(format!("--volume={volume}"));
        command.arg("--property=media.role=event");
        command
    } else {
        let mut command = Command::new("pw-play");
        command.arg(format!("--volume={loudness}"));
        command
    };
    let result = command
        .arg(&path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    if !result.is_ok_and(|status| status.success()) {
        eprintln!("Couldn't play {}", path.display());
    }
}

/// Plays sounds without making a window wait.
#[derive(Clone)]
pub struct Player(Sender<(String, f32)>);

/// While a slider moves, there is a sound at the start and one at the end.
const PAUSE: Duration = Duration::from_millis(130);

impl Player {
    pub fn start() -> Self {
        let (sender, waiting) = mpsc::channel::<(String, f32)>();
        thread::spawn(move || {
            while let Ok(first) = waiting.recv() {
                let mut next = Some(first);
                while let Some((sound, loudness)) = next.take() {
                    thread::spawn(move || play(&sound, loudness));
                    while let Ok(newer) = waiting.recv_timeout(PAUSE) {
                        next = Some(newer);
                    }
                }
            }
        });
        Player(sender)
    }

    pub fn play(&self, sound: &str, loudness: f32) {
        if sound != "off" {
            let _ = self.0.send((sound.into(), loudness));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sounds_are_short_and_not_silent() {
        for name in NAMES {
            let file = wave(name);
            assert_eq!(&file[..4], b"RIFF");
            assert_eq!(file.len() % 2, 0);
            let seconds = (file.len() - 44) as f32 / 2.0 / RATE as f32;
            assert!((0.02..0.8).contains(&seconds), "{name} {seconds}");
            let samples = file[44..].chunks_exact(2);
            let loudest = samples
                .map(|sample| i16::from_le_bytes([sample[0], sample[1]]).unsigned_abs())
                .max();
            assert!(loudest > Some(8000), "{name} {loudest:?}");
            // It starts and ends quietly.
            assert_eq!(file[44..46], [0, 0]);
            let end = i16::from_le_bytes([file[file.len() - 2], file[file.len() - 1]]);
            assert!(end.abs() < 200, "{name} {end}");
        }
    }
}
