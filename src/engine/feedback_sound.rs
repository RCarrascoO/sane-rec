#[cfg(target_os = "linux")]
use std::process::Stdio;

#[cfg(target_os = "linux")]
use crate::discovery::new_hidden_command;

const SAMPLE_RATE: u32 = 44_100;

/// Voz individual de síntesis aditiva estilo campana/marimba táctil (sin clics).
#[derive(Clone, Copy)]
struct ToneVoice {
    start_ms: u32,
    duration_ms: u32,
    freq_start: f32,
    freq_end: f32,
    gain: f32,
    brightness: f32, // peso de armónicos 2x y 3x (0.0 = cálido, 1.0 = cristalino)
    decay_tau: f32,  // constante de caída exponencial en segundos
}

/// Paleta sonora propia de sane-rec (100% idéntica en Linux y Windows).
/// Acordes pentatónicos cálidos con superposición armónica y caída exponencial natural.
fn sound_recipe(sound_name: &str) -> &'static [ToneVoice] {
    match sound_name {
        // Replay ON: quinta justa ascendente cálida (C5 -> G5)
        "device-added" => &[
            ToneVoice { start_ms: 0, duration_ms: 150, freq_start: 523.25, freq_end: 523.25, gain: 0.72, brightness: 0.55, decay_tau: 0.058 },
            ToneVoice { start_ms: 58, duration_ms: 190, freq_start: 783.99, freq_end: 783.99, gain: 0.85, brightness: 0.75, decay_tau: 0.075 },
        ],
        // Replay OFF: resolución descendente suave (E5 -> C5 con leve caída)
        "device-removed" => &[
            ToneVoice { start_ms: 0, duration_ms: 130, freq_start: 659.25, freq_end: 650.0, gain: 0.68, brightness: 0.40, decay_tau: 0.052 },
            ToneVoice { start_ms: 62, duration_ms: 180, freq_start: 523.25, freq_end: 515.0, gain: 0.72, brightness: 0.30, decay_tau: 0.068 },
        ],
        // Iniciar grabación: tríada rápida táctil "rec!" (A4 -> E5 -> A5)
        "message-new-instant" => &[
            ToneVoice { start_ms: 0, duration_ms: 110, freq_start: 440.0, freq_end: 440.0, gain: 0.65, brightness: 0.50, decay_tau: 0.042 },
            ToneVoice { start_ms: 48, duration_ms: 120, freq_start: 659.25, freq_end: 659.25, gain: 0.75, brightness: 0.65, decay_tau: 0.048 },
            ToneVoice { start_ms: 96, duration_ms: 165, freq_start: 880.0, freq_end: 880.0, gain: 0.82, brightness: 0.80, decay_tau: 0.062 },
        ],
        // Detener grabación: cierre suave descendente (E5 -> B4)
        "complete" => &[
            ToneVoice { start_ms: 0, duration_ms: 130, freq_start: 659.25, freq_end: 659.25, gain: 0.72, brightness: 0.45, decay_tau: 0.050 },
            ToneVoice { start_ms: 68, duration_ms: 190, freq_start: 493.88, freq_end: 490.0, gain: 0.75, brightness: 0.35, decay_tau: 0.072 },
        ],
        // Clip guardado: chime cristalino de 3 notas (G5 -> B5 -> D6)
        "screen-capture" => &[
            ToneVoice { start_ms: 0, duration_ms: 160, freq_start: 783.99, freq_end: 783.99, gain: 0.72, brightness: 0.75, decay_tau: 0.060 },
            ToneVoice { start_ms: 52, duration_ms: 180, freq_start: 987.77, freq_end: 987.77, gain: 0.78, brightness: 0.85, decay_tau: 0.068 },
            ToneVoice { start_ms: 108, duration_ms: 230, freq_start: 1174.66, freq_end: 1174.66, gain: 0.88, brightness: 0.95, decay_tau: 0.090 },
        ],
        // Compresión Discord lista / notificación discreta: gota suave (D5 -> A5)
        "message" => &[
            ToneVoice { start_ms: 0, duration_ms: 120, freq_start: 587.33, freq_end: 587.33, gain: 0.62, brightness: 0.55, decay_tau: 0.048 },
            ToneVoice { start_ms: 55, duration_ms: 165, freq_start: 880.0, freq_end: 880.0, gain: 0.72, brightness: 0.70, decay_tau: 0.065 },
        ],
        // Fallback genérico
        _ => &[
            ToneVoice { start_ms: 0, duration_ms: 150, freq_start: 659.25, freq_end: 659.25, gain: 0.70, brightness: 0.55, decay_tau: 0.055 },
        ],
    }
}

/// Sintetiza en RAM un WAV PCM estéreo/mono 16-bit LE 44.1 kHz con armónicos cálidos,
/// envolvente exponencial natural y limitador suave `tanh` para evitar clipping.
pub(crate) fn synthesize_ui_wav(sound_name: &str) -> Vec<u8> {
    let voices = sound_recipe(sound_name);
    let total_ms = voices
        .iter()
        .map(|v| v.start_ms + v.duration_ms)
        .max()
        .unwrap_or(150);
    let total_samples = ((SAMPLE_RATE as u64 * total_ms as u64) / 1000) as usize;
    let mut mix = vec![0.0_f32; total_samples];

    let attack_s = 0.0045_f32; // 4.5 ms ataque suave anti-clic
    let release_s = 0.014_f32; // 14 ms cierre limpio al final de cada voz
    let two_pi = std::f32::consts::TAU;

    for v in voices {
        let start_idx = ((SAMPLE_RATE as u64 * v.start_ms as u64) / 1000) as usize;
        let len = ((SAMPLE_RATE as u64 * v.duration_ms as u64) / 1000) as usize;
        let dur_s = (v.duration_ms as f32) / 1000.0;
        let mut phase = 0.0_f32;

        for i in 0..len {
            let idx = start_idx + i;
            if idx >= total_samples {
                break;
            }
            let t = i as f32 / SAMPLE_RATE as f32;
            let progress = t / dur_s.max(0.001);
            let freq = v.freq_start + (v.freq_end - v.freq_start) * progress;
            phase += two_pi * freq / SAMPLE_RATE as f32;

            // Envolvente física: attack rápido + decay exponencial + release final
            let atk = (t / attack_s).min(1.0);
            let env_decay = (-t / v.decay_tau).exp();
            let rem = (dur_s - t).max(0.0);
            let rel = (rem / release_s).min(1.0);
            let env = atk * env_decay * rel;

            // Armónicos: fundamental + 2º (cálido) + 3º (brillo cristalino que decae rápido)
            let h1 = phase.sin();
            let h2 = (2.0 * phase).sin() * (0.22 * v.brightness) * (-t / (v.decay_tau * 0.55)).exp();
            let h3 = (3.0 * phase).sin() * (0.08 * v.brightness) * (-t / (v.decay_tau * 0.28)).exp();

            mix[idx] += (h1 + h2 + h3) * v.gain * env;
        }
    }

    let data_size = (total_samples * 2) as u32;
    let riff_size = 36 + data_size;
    let mut wav = Vec::with_capacity(44 + data_size as usize);

    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&riff_size.to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // Mono
    wav.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    wav.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_size.to_le_bytes());

    // Volumen confortable (~26% peak) con soft-clipping tanh para calidez analógica
    let master_amp = 0.26 * (i16::MAX as f32);
    for s in mix {
        let sample = (s.tanh() * master_amp) as i16;
        wav.extend_from_slice(&sample.to_le_bytes());
    }

    wav
}

/// Reproduce un efecto sonoro propio de `sane-rec` (idéntico en Linux y Windows) sin bloquear la UI.
#[cfg(target_os = "linux")]
pub fn play_feedback_sound(sound_name: &str) {
    let name = sound_name.to_string();
    std::thread::spawn(move || {
        let uid = unsafe { libc::getuid() };
        let safe: String = name
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .collect();
        let base_dir = if std::path::Path::new("/dev/shm").is_dir() {
            std::path::PathBuf::from("/dev/shm")
        } else {
            std::env::temp_dir()
        };
        let path = base_dir.join(format!("sane-rec-sfx-{}-{}.wav", uid, safe));
        if !path.exists() {
            let wav = synthesize_ui_wav(&name);
            let _ = std::fs::write(&path, wav);
        }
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

#[cfg(target_os = "windows")]
pub fn play_feedback_sound(sound_name: &str) {
    use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_MEMORY, SND_NODEFAULT, SND_SYNC};

    let name = sound_name.to_string();
    std::thread::spawn(move || {
        let wav = synthesize_ui_wav(&name);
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

    #[test]
    fn test_sound_recipes_cover_all_events() {
        let events = [
            "device-added",
            "device-removed",
            "message-new-instant",
            "complete",
            "screen-capture",
            "message",
        ];
        for ev in events {
            let voices = sound_recipe(ev);
            assert!(!voices.is_empty(), "sin voces para {ev}");
        }
    }

    #[test]
    fn test_synthesize_ui_wav_valid_riff_and_soft_range() {
        let wav = synthesize_ui_wav("screen-capture");
        assert!(wav.len() > 44);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(&wav[12..16], b"fmt ");
        assert_eq!(&wav[36..40], b"data");

        let data_size = u32::from_le_bytes(wav[40..44].try_into().unwrap()) as usize;
        assert_eq!(wav.len(), 44 + data_size);

        let mut peak: i32 = 0;
        for chunk in wav[44..].chunks_exact(2) {
            let sample = i16::from_le_bytes([chunk[0], chunk[1]]) as i32;
            peak = peak.max(sample.abs());
        }
        assert!(peak > 1_000, "señal demasiado baja: {peak}");
        assert!(peak <= 10_000, "señal fuera de rango suave: {peak}");
    }
}
