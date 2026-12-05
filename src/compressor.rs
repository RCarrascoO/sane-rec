//! Módulo de compresión inteligente para redes y Discord (Modo Doble Clip).
//!
//! Calcula la tasa de bits (bitrate) óptima según la duración del clip para garantizar
//! que el archivo resultante no exceda el límite deseado (ej. 20 MB para Discord Gratuito)
//! manteniendo la mayor fidelidad de imagen y sonido posible mediante escalado adaptativo.

use std::path::{Path, PathBuf};
use std::process::Command;

/// Obtiene la duración exacta de un archivo de vídeo en segundos usando ffprobe.
pub fn get_video_duration_secs(path: &Path) -> Option<f64> {
    let binary = crate::discovery::resolve_binary("ffprobe");
    let mut cmd = Command::new(binary);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let output = cmd
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "default=noprint_wrappers=1:nokey=1",
        ])
        .arg(path)
        .output()
        .ok()?;

    if output.status.success() {
        let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
        text.parse::<f64>().ok()
    } else {
        None
    }
}

/// Genera la ruta de destino para el clip ligero de Discord.
/// Ej: `/videos/Replay_2026-10-31_20-00-00.mp4` -> `/videos/Replay_2026-10-31_20-00-00_discord.mp4`
pub fn get_discord_clip_path(original_path: &Path) -> PathBuf {
    let stem = original_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("clip");
    let parent = original_path.parent().unwrap_or_else(|| Path::new("."));

    parent.join(format!("{}_discord.mp4", stem))
}

/// Calcula los parámetros de bitrate y escalado recomendados para comprimir un clip a un tamaño objetivo.
/// Retorna `(video_kbps, audio_kbps, scale_filter)`
pub fn calculate_compression_parameters(duration_secs: f64, target_mb: f64) -> (u32, u32, &'static str) {
    let duration = duration_secs.max(1.0);

    // Margen de seguridad del 12% para el contenedor MP4/MKV, moov atom y headers de paquete (<target_mb estricto)
    let total_bits_budget = target_mb * 8.0 * 1024.0 * 1024.0 * 0.88;
    let total_bps = total_bits_budget / duration;

    // Asignación de tasa de audio según presupuesto total
    let audio_kbps: u32 = if total_bps < 500_000.0 {
        64
    } else if total_bps < 1_000_000.0 {
        96
    } else {
        128
    };

    let audio_bps = (audio_kbps as f64) * 1024.0;
    let video_bps = (total_bps - audio_bps).max(150_000.0);
    let video_kbps = (video_bps / 1024.0).round() as u32;

    // Escala adaptativa inteligente garantizando siempre dimensiones pares para evitar errores en x264:
    let scale_filter = if video_kbps < 750 {
        "scale=-2:trunc(min(480\\,ih)/2)*2"
    } else if video_kbps < 1800 {
        "scale=-2:trunc(min(720\\,ih)/2)*2"
    } else {
        "scale=-2:trunc(min(1080\\,ih)/2)*2"
    };

    (video_kbps, audio_kbps, scale_filter)
}

/// Comprime un clip de vídeo para ajustarlo a un límite de tamaño específico en megabytes (ej. 20 MB).
pub fn compress_to_target_size(
    input_path: &Path,
    output_path: &Path,
    target_mb: f64,
) -> Result<PathBuf, String> {
    let input_len = input_path.metadata().map(|m| m.len()).unwrap_or(0);
    if input_len < 1024 {
        return Err("Archivo de entrada inválido o vacío".into());
    }
    if target_mb <= 0.0 {
        return Err("Tamaño objetivo inválido".into());
    }

    let tmp_path = output_path.with_extension(format!("tmp.{}.mp4", std::process::id()));

    if input_len <= (target_mb * 1024.0 * 1024.0) as u64 {
        if input_path.extension().is_some_and(|e| e.eq_ignore_ascii_case("mp4")) {
            std::fs::copy(input_path, &tmp_path)
                .map_err(|e| format!("Error en bypass copy: {}", e))?;
        } else {
            let mut cmd = Command::new(crate::discovery::resolve_binary("ffmpeg"));
            #[cfg(target_os = "windows")]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x08000000);
            }
            let out = cmd.args(["-y", "-err_detect", "ignore_err", "-fflags", "+genpts+discardcorrupt", "-i"]).arg(input_path)
                .args(["-c", "copy", "-movflags", "+faststart"]).arg(&tmp_path)
                .output().map_err(|e| format!("Error en bypass remux: {}", e))?;
            if !out.status.success() {
                let _ = std::fs::remove_file(&tmp_path);
                return Err("Error en ffmpeg al remuxear".into());
            }
        }

        std::fs::rename(&tmp_path, output_path).map_err(|e| {
            let _ = std::fs::remove_file(&tmp_path);
            format!("Error al renombrar archivo bypass final: {}", e)
        })?;

        return Ok(output_path.to_path_buf());
    }

    let duration = get_video_duration_secs(input_path).unwrap_or(30.0);
    let (video_kbps, audio_kbps, scale_filter) = calculate_compression_parameters(duration, target_mb);

    let maxrate = format!("{}k", ((video_kbps as f64) * 1.05).round() as u32);
    let bufsize = format!("{}k", ((video_kbps as f64) * 1.5).round() as u32);
    let b_v = format!("{}k", video_kbps);
    let b_a = format!("{}k", audio_kbps);

    let wm_mode = crate::config::Config::load().map(|c| c.video.watermark_mode).unwrap_or_else(|_| "off".to_string());
    let watermark_path = if wm_mode == "discord" || (wm_mode == "all" && cfg!(not(target_os = "windows"))) {
        crate::config::ensure_watermark_asset()
    } else {
        None
    };

    let binary = crate::discovery::resolve_binary("ffmpeg");
    let mut cmd = if cfg!(target_os = "linux") {
        let mut c = Command::new("nice");
        c.arg("-n").arg("15").arg(&binary);
        c
    } else {
        Command::new(binary)
    };

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }

    cmd.args(["-y", "-err_detect", "ignore_err", "-fflags", "+genpts+discardcorrupt", "-loglevel", "error", "-nostats", "-i"]).arg(input_path);
    if let Some(ref wm_path) = watermark_path {
        cmd.arg("-i").arg(wm_path);
    }
    cmd.args([
        "-c:v",
        "libx264",
        "-threads",
        "2",
        "-preset",
        "veryfast",
        "-b:v",
        &b_v,
        "-maxrate",
        &maxrate,
        "-bufsize",
        &bufsize,
    ]);
    if watermark_path.is_some() {
        let complex_filter = format!("[0:v]{}[base];[1:v][base]scale2ref=w=oh*mdar:h=ih*0.045[wm][base];[base][wm]overlay=W-w-16:H-h-16[vout]", scale_filter);
        cmd.args(["-filter_complex", &complex_filter, "-map", "[vout]", "-map", "0:a?"]);
    } else {
        cmd.args(["-vf", scale_filter]);
    }
    let status = cmd
        .args([
            "-c:a",
            "aac",
            "-b:a",
            &b_a,
            "-af",
            "aresample=async=1:first_pts=0",
            "-movflags",
            "+faststart",
        ])
        .arg(&tmp_path)
        .output()
        .map_err(|e| {
            let _ = std::fs::remove_file(&tmp_path);
            format!("Fallo al ejecutar ffmpeg para compresión: {}", e)
        })?;

    if !status.status.success() {
        let _ = std::fs::remove_file(&tmp_path);
        let err = String::from_utf8_lossy(&status.stderr);
        return Err(format!("Error en ffmpeg al comprimir: {}", err));
    }

    let meta = tmp_path.metadata().map_err(|e| {
        let _ = std::fs::remove_file(&tmp_path);
        format!("Error al verificar archivo temporal: {}", e)
    })?;

    if meta.len() == 0 {
        let _ = std::fs::remove_file(&tmp_path);
        return Err("El archivo comprimido está vacío".into());
    }

    std::fs::rename(&tmp_path, output_path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp_path);
        format!("Error al renombrar archivo final: {}", e)
    })?;

    Ok(output_path.to_path_buf())
}

/// Lanza la compresión en un hilo de fondo desacoplado para no bloquear el motor de grabación ni la UI.
pub fn spawn_discord_compression(input_path: PathBuf, target_mb: u32) {
    let target_bytes = (target_mb as u64) * 1024 * 1024;
    let file_size = input_path.metadata().map(|m| m.len()).unwrap_or(0);
    if file_size <= target_bytes {
        return;
    }

    std::thread::spawn(move || {
        static COMPRESS_LOCK: std::sync::OnceLock<std::sync::Mutex<()>> = std::sync::OnceLock::new();
        let _lock = COMPRESS_LOCK.get_or_init(|| std::sync::Mutex::new(())).lock().unwrap();

        let output_path = get_discord_clip_path(&input_path);
        match compress_to_target_size(&input_path, &output_path, target_mb as f64) {
            Ok(out) => {
                let size_mb = out
                    .metadata()
                    .map(|m| (m.len() as f64) / (1024.0 * 1024.0))
                    .unwrap_or(0.0);

                let filename = out
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("clip_discord.mp4");

                let _ = notify_rust::Notification::new()
                    .appname("sane-rec")
                    .summary("💬 Doble Clip Listo (Discord)")
                    .body(&format!(
                        "Generado: {}\nTamaño: {:.1} MB (límite: {} MB)",
                        filename, size_mb, target_mb
                    ))
                    .icon("video-x-generic")
                    .show();

                crate::engine::play_feedback_sound("message");
            }
            Err(e) => {
                eprintln!("Aviso: No se pudo comprimir clip para Discord: {}", e);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_get_discord_clip_path() {
        let orig = PathBuf::from("/home/user/Videos/Replay_2026-10-31.mp4");
        let discord_path = get_discord_clip_path(&orig);
        assert_eq!(
            discord_path,
            PathBuf::from("/home/user/Videos/Replay_2026-10-31_discord.mp4")
        );
    }

    #[test]
    fn test_calculate_compression_parameters() {
        // Para 30s a 10MB
        let (video_kbps, audio_kbps, scale) = calculate_compression_parameters(30.0, 10.0);
        assert!(video_kbps > 2000);
        assert_eq!(audio_kbps, 128);
        assert_eq!(scale, "scale=-2:trunc(min(1080\\,ih)/2)*2");

        // Para 120s a 10MB (debe reducir escala a 480p o 720p para no pixelarse)
        let (v_long, a_long, s_long) = calculate_compression_parameters(120.0, 10.0);
        assert!(v_long < 1000);
        assert_eq!(a_long, 96);
        assert_eq!(s_long, "scale=-2:trunc(min(480\\,ih)/2)*2");
    }

    #[test]
    fn test_compress_synthetic_video() {
        let temp_dir = std::env::temp_dir().join(format!("sane_rec_compress_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&temp_dir);

        let input_file = temp_dir.join("input.mp4");
        let output_file = temp_dir.join("output_discord.mp4");
        let output_transcoded = temp_dir.join("output_transcoded.mp4");

        // Crear clip sintético de 2 segundos con audio silencioso
        let _ = Command::new("ffmpeg")
            .args([
                "-y",
                "-f", "lavfi", "-i", "testsrc=duration=2:size=640x360:rate=30",
                "-f", "lavfi", "-i", "anullsrc=channel_layout=stereo:sample_rate=44100",
                "-t", "2",
                "-c:v", "libx264", "-preset", "ultrafast",
                "-c:a", "aac",
            ])
            .arg(&input_file)
            .output();

        if input_file.exists() {
            // 1. Bypass: si el clip ya pesa menos que el objetivo (5.0 MB), se copia directamente
            let res = compress_to_target_size(&input_file, &output_file, 5.0);
            assert!(res.is_ok());
            assert!(output_file.exists());
            let meta = output_file.metadata().unwrap();
            let size_mb = (meta.len() as f64) / (1024.0 * 1024.0);
            assert!(size_mb < 5.0);
            assert_eq!(std::fs::read(&input_file).unwrap(), std::fs::read(&output_file).unwrap());

            // 2. Transcodificación real: con target extremadamente pequeño (0.01 MB), fuerza ejecución de FFmpeg
            let res_trans = compress_to_target_size(&input_file, &output_transcoded, 0.05);
            assert!(res_trans.is_ok());
            assert!(output_transcoded.exists());
            let trans_meta = output_transcoded.metadata().unwrap();
            assert!(trans_meta.len() > 0);
        }

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_compress_error_cleanup() {
        let temp_dir = std::env::temp_dir().join(format!("sane_rec_cleanup_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&temp_dir);

        let input_file = temp_dir.join("input.mp4");
        let output_file = temp_dir.join("output_discord.mp4");

        // Crear un archivo de entrada que ffmpeg no pueda leer (> 1024 bytes para pasar el check inicial)
        std::fs::write(&input_file, vec![0u8; 2048]).unwrap();

        // Intentar comprimir - debería fallar en FFmpeg (usamos target_mb muy bajo para forzar compresión)
        let res = compress_to_target_size(&input_file, &output_file, 0.0001);
        assert!(res.is_err());

        // Verificar que NO existe el archivo de salida
        assert!(!output_file.exists(), "El archivo de salida NO debería existir tras un error");

        // Verificar que no quedan archivos temporales .mp4
        for entry in std::fs::read_dir(&temp_dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            if path.extension().is_some_and(|e| e == "mp4") && path != input_file {
                panic!("Se encontró un archivo residual: {:?}", path);
            }
        }

        let _ = std::fs::remove_dir_all(&temp_dir);
    }
}
