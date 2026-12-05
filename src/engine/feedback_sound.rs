#[cfg(target_os = "linux")]
use std::process::Stdio;

#[cfg(target_os = "linux")]
use crate::discovery::new_hidden_command;

#[cfg(target_os = "windows")]
use std::os::windows::ffi::OsStrExt;

#[cfg(target_os = "windows")]
use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_FILENAME, SND_MEMORY, SND_NODEFAULT, SND_SYNC};

/// Reproduce un efecto sonoro de confirmación utilizando el servidor PipeWire/pw-play de forma desacoplada y sin procesos zombi.
#[cfg(target_os = "linux")]
pub fn play_feedback_sound(sound_name: &str) {
    let path = format!("/usr/share/sounds/freedesktop/stereo/{}.oga", sound_name);
    if std::path::Path::new(&path).exists() {
        std::thread::spawn(move || {
            if let Ok(mut child) = new_hidden_command("pw-play")
                .arg(&path)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            {
                let _ = child.wait();
            }
        });
    }
}

/// Mapea cada evento a los WAV nativos de Windows (`%SystemRoot%\Media`) y a un par de notas de fallback.
#[cfg(any(target_os = "windows", test))]
fn windows_sound_spec(sound_name: &str) -> (&'static [&'static str], &'static [(f32, u32)]) {
    match sound_name {
        "device-added" => (&["Windows Hardware Insert.wav"], &[(523.25, 65), (783.99, 85)]),
        "device-removed" => (&["Windows Hardware Remove.wav"], &[(659.25, 65), (440.0, 90)]),
        "message-new-instant" => (&["Windows Notify System Generic.wav", "Windows Ding.wav"], &[(659.25, 55), (880.0, 80)]),
        "complete" => (&["Windows Notify Messaging.wav", "Windows Ding.wav"], &[(880.0, 55), (659.25, 90)]),
        "screen-capture" => (&["Windows Notify Calendar.wav", "chimes.wav"], &[(783.99, 60), (1046.5, 100)]),
        "message" => (&["Windows Notify.wav", "Windows Ding.wav"], &[(739.99, 95)]),
        _ => (&["Windows Ding.wav"], &[(660.0, 80)]),
    }
}

/// Sintetiza un WAV PCM mono 16-bit LE a 44100 Hz con envolvente de 8 ms para evitar clics.
#[cfg(any(target_os = "windows", test))]
fn synthesize_tone_wav(notes: &[(f32, u32)]) -> Vec<u8> {
    const SAMPLE_RATE: u32 = 44_100;
    const FADE_SAMPLES: usize = 352; // 8 ms a 44100 Hz
    let peak = i16::MAX as f32 * 0.22;

    let mut samples: Vec<i16> = Vec::new();
    for &(freq, ms) in notes {
        let total = (SAMPLE_RATE as u64 * ms as u64 / 1_000) as usize;
        let fade = FADE_SAMPLES.min(total / 2).max(1);
        for i in 0..total {
            let fade_in = (i as f32 / fade as f32).min(1.0);
            let fade_out = ((total.saturating_sub(1) - i) as f32 / fade as f32).min(1.0);
            let t = i as f32 / SAMPLE_RATE as f32;
            let tone = (2.0 * std::f32::consts::PI * freq * t).sin();
            samples.push((peak * fade_in.min(fade_out) * tone) as i16);
        }
    }

    let data_size = (samples.len() * 2) as u32;
    let mut wav = Vec::with_capacity(44 + data_size as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_size).to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes()); // tamaño del chunk fmt
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    wav.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes()); // byte rate
    wav.extend_from_slice(&2u16.to_le_bytes()); // block align
    wav.extend_from_slice(&16u16.to_le_bytes()); // bits por muestra
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_size.to_le_bytes());
    for sample in samples {
        wav.extend_from_slice(&sample.to_le_bytes());
    }
    wav
}

/// Reproduce el efecto con los WAV nativos de `%SystemRoot%\Media`, con fallback PCM en RAM.
#[cfg(target_os = "windows")]
pub fn play_feedback_sound(sound_name: &str) {
    let (files, notes) = windows_sound_spec(sound_name);
    std::thread::spawn(move || {
        let media_dir = std::env::var_os("SystemRoot")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::path::PathBuf::from(r"C:\Windows"))
            .join("Media");

        let played = files
            .iter()
            .map(|file| media_dir.join(file))
            .find(|path| path.exists())
            .is_some_and(|path| {
                let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
                wide.push(0);
                unsafe {
                    PlaySoundW(wide.as_ptr(), std::ptr::null_mut(), SND_FILENAME | SND_SYNC | SND_NODEFAULT) != 0
                }
            });
        if played {
            return;
        }

        let wav = synthesize_tone_wav(notes);
        unsafe {
            PlaySoundW(
                wav.as_ptr() as *const u16,
                std::ptr::null_mut(),
                SND_MEMORY | SND_SYNC | SND_NODEFAULT,
            );
        }
    });
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
pub fn play_feedback_sound(_sound_name: &str) {}

#[cfg(test)]
mod tests {
    use super::*;

    const EVENTS: [&str; 6] = [
        "device-added",
        "device-removed",
        "message-new-instant",
        "complete",
        "screen-capture",
        "message",
    ];

    #[test]
    fn test_windows_sound_mapping_covers_all_events() {
        for event in EVENTS {
            let (files, notes) = windows_sound_spec(event);
            assert!(!files.is_empty(), "sin candidatos WAV para {event}");
            assert!(files.iter().all(|file| file.ends_with(".wav")), "candidato no WAV para {event}");
            assert!(!notes.is_empty(), "sin notas de fallback para {event}");
        }
    }

    #[test]
    fn test_synthesize_tone_wav_valid_riff_header() {
        let (_, notes) = windows_sound_spec("complete");
        let wav = synthesize_tone_wav(notes);

        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(&wav[12..16], b"fmt ");
        assert_eq!(&wav[36..40], b"data");
        assert_eq!(u32::from_le_bytes(wav[4..8].try_into().unwrap()) as usize, wav.len() - 8);

        let data_size = u32::from_le_bytes(wav[40..44].try_into().unwrap()) as usize;
        assert_eq!(wav.len(), 44 + data_size);
        assert_eq!(wav.len() % 2, 0);

        for chunk in wav[44..].chunks_exact(2) {
            let sample = i16::from_le_bytes([chunk[0], chunk[1]]);
            assert!(i32::from(sample).abs() <= 10_000);
        }
    }
}
