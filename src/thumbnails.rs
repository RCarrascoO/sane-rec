//! Extractor ligero de miniaturas en RAM (0% SSD, 0% GPU) para `sane-rec`.
//!
//! Extrae un único fotograma RGB24 vía `ffmpeg` oculto (`new_hidden_command`) directamente
//! a memoria y produce una versión diminuta (`24×14`) para el fondo ambiental suave.

use std::path::Path;
use std::process::Stdio;

pub const THUMB_W: u32 = 480;
pub const THUMB_H: u32 = 270;
pub const AMBIENT_W: u32 = 24;
pub const AMBIENT_H: u32 = 14;

/// Miniatura en memoria (RGB24) lista para convertirse a `slint::Image`.
#[derive(Clone, Debug)]
pub struct ClipThumbData {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

fn run_ffmpeg_frame(path: &Path, width: u32, height: u32, seek_secs: Option<&str>) -> Option<Vec<u8>> {
    let ffmpeg = crate::discovery::resolve_binary("ffmpeg");
    let mut cmd = crate::discovery::new_hidden_command(&ffmpeg);
    cmd.arg("-hide_banner").arg("-loglevel").arg("error");
    if let Some(ss) = seek_secs {
        cmd.arg("-ss").arg(ss);
    }
    let vf = format!(
        "scale={w}:{h}:force_original_aspect_ratio=increase,crop={w}:{h}",
        w = width,
        h = height
    );
    cmd.arg("-i")
        .arg(path)
        .arg("-frames:v")
        .arg("1")
        .arg("-vf")
        .arg(vf)
        .arg("-f")
        .arg("rawvideo")
        .arg("-pix_fmt")
        .arg("rgb24")
        .arg("pipe:1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());

    let output = cmd.output().ok()?;
    let expected = (width as usize) * (height as usize) * 3;
    if output.status.success() && output.stdout.len() == expected {
        Some(output.stdout)
    } else {
        None
    }
}

/// Extrae una miniatura `width × height` RGB24 del clip sin escribir en disco.
/// Intenta primero en `t = 0.5s` (evita pantallas negras iniciales) y hace fallback a `t = 0`.
pub fn extract_clip_thumbnail(path: &Path, width: u32, height: u32) -> Option<ClipThumbData> {
    if width == 0 || height == 0 || !path.is_file() {
        return None;
    }
    let rgb = run_ffmpeg_frame(path, width, height, Some("0.5"))
        .or_else(|| run_ffmpeg_frame(path, width, height, None))?;
    Some(ClipThumbData { width, height, rgb })
}

/// Reduce una imagen RGB24 mediante promedio por bloques (box filter) a un tamaño diminuto
/// (ej. `24×14`) para generar un fondo ambiental suave en Slint con 0% GPU.
pub fn make_ambient_rgb(src_rgb: &[u8], src_w: u32, src_h: u32, dst_w: u32, dst_h: u32) -> Vec<u8> {
    if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 {
        return Vec::new();
    }
    let expected = (src_w as usize) * (src_h as usize) * 3;
    if src_rgb.len() < expected {
        return Vec::new();
    }

    let mut out = vec![0u8; (dst_w as usize) * (dst_h as usize) * 3];
    for dy in 0..dst_h {
        let y0 = (dy * src_h) / dst_h;
        let y1 = (((dy + 1) * src_h) / dst_h).max(y0 + 1).min(src_h);
        for dx in 0..dst_w {
            let x0 = (dx * src_w) / dst_w;
            let x1 = (((dx + 1) * src_w) / dst_w).max(x0 + 1).min(src_w);
            let mut r_sum: u64 = 0;
            let mut g_sum: u64 = 0;
            let mut b_sum: u64 = 0;
            let mut count: u64 = 0;
            for sy in y0..y1 {
                let row = (sy as usize) * (src_w as usize) * 3;
                for sx in x0..x1 {
                    let idx = row + (sx as usize) * 3;
                    r_sum += src_rgb[idx] as u64;
                    g_sum += src_rgb[idx + 1] as u64;
                    b_sum += src_rgb[idx + 2] as u64;
                    count += 1;
                }
            }
            let out_idx = ((dy as usize) * (dst_w as usize) + (dx as usize)) * 3;
            if count > 0 {
                out[out_idx] = (r_sum / count) as u8;
                out[out_idx + 1] = (g_sum / count) as u8;
                out[out_idx + 2] = (b_sum / count) as u8;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ambient_rgb_preserves_solid_color_and_dimensions() {
        let src_w = 48;
        let src_h = 28;
        let mut src = Vec::with_capacity((src_w * src_h * 3) as usize);
        for _ in 0..(src_w * src_h) {
            src.extend_from_slice(&[110, 62, 161]);
        }
        let amb = make_ambient_rgb(&src, src_w, src_h, AMBIENT_W, AMBIENT_H);
        assert_eq!(amb.len(), (AMBIENT_W * AMBIENT_H * 3) as usize);
        assert_eq!(&amb[0..3], &[110, 62, 161]);
        assert_eq!(&amb[amb.len() - 3..], &[110, 62, 161]);
    }

    #[test]
    fn ambient_rgb_handles_empty_and_invalid_buffers() {
        assert!(make_ambient_rgb(&[], 10, 10, 2, 2).is_empty());
        assert!(make_ambient_rgb(&[1, 2, 3], 0, 10, 2, 2).is_empty());
        assert!(make_ambient_rgb(&[1, 2, 3], 10, 10, 0, 2).is_empty());
    }

    #[test]
    fn extract_returns_none_for_missing_file() {
        assert!(extract_clip_thumbnail(Path::new("/nonexistent/sane_rec_clip.mp4"), 320, 180).is_none());
    }
}
