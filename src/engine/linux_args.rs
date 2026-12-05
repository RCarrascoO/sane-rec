use std::process::Command;

use crate::config::{Config, QualityTier};
#[cfg(target_os = "linux")]
use crate::discovery::new_hidden_command;
use crate::profiles::EncoderProfile;

/// Aplica los argumentos de destino (monitor o geometría) al comando wf-recorder.
pub(super) fn apply_target_args(cmd: &mut Command, target: &str) {
    let t = target.trim();
    if t.starts_with("area:") || t.starts_with("geom:") {
        let geom = t.split_once(':').map(|(_, g)| g.trim()).unwrap_or(t);
        cmd.args(["-g", geom]);
    } else if t.contains(',') && t.contains('x') {
        cmd.args(["-g", t]);
    } else {
        let outputs = crate::discovery::get_connected_outputs();
        if !t.is_empty() && t != "portal" && t != "desktop" && !t.starts_with("window:") {
            if outputs.is_empty() || outputs.iter().any(|o| o.name == t) {
                cmd.args(["-o", t]);
            } else if let Some(fallback_out) = outputs.iter().find(|o| o.is_current).or_else(|| outputs.first()) {
                cmd.args(["-o", &fallback_out.name]);
            }
        } else if let Some(default_out) = outputs.iter().find(|o| o.is_current).or_else(|| outputs.first()) {
            cmd.args(["-o", &default_out.name]);
        }
    }
}

/// Retorna `(preset, qp_or_crf)` para los 4 encoders base en Linux según `QualityTier`.
/// En VA-API (AMD/Intel) el preset es vacío porque solo varía `qp` (Polaris safe).
pub(super) fn linux_tier_qp(profile: &EncoderProfile, tier: QualityTier) -> (&'static str, &'static str) {
    match (profile, tier) {
        (EncoderProfile::SaneSafe, QualityTier::Low) => ("ultrafast", "23"),
        (EncoderProfile::SaneSafe, QualityTier::Medium) => ("superfast", "21"),
        (EncoderProfile::SaneSafe, QualityTier::High) => ("faster", "18"),
        (EncoderProfile::AmdHardware | EncoderProfile::IntelHardware, QualityTier::Low) => ("", "22"),
        (EncoderProfile::AmdHardware | EncoderProfile::IntelHardware, QualityTier::Medium) => ("", "20"),
        (EncoderProfile::AmdHardware | EncoderProfile::IntelHardware, QualityTier::High) => ("", "18"),
        (EncoderProfile::NvidiaHardware, QualityTier::Low) => ("p3", "23"),
        (EncoderProfile::NvidiaHardware, QualityTier::Medium) => ("p4", "21"),
        (EncoderProfile::NvidiaHardware, QualityTier::High) => ("p5", "19"),
        (EncoderProfile::Custom(_), _) => ("", ""),
    }
}

/// Aplica los argumentos de perfil de encoder al comando wf-recorder.
pub(super) fn apply_profile_args(cmd: &mut Command, config: &Config) {
    let profile = config
        .profile
        .active_profile
        .parse::<EncoderProfile>()
        .unwrap_or(EncoderProfile::SaneSafe);

    let (tier_preset, tier_qp) = linux_tier_qp(&profile, config.profile.quality_tier);

    match profile {
        EncoderProfile::SaneSafe => {
            let preset_arg = format!("preset={}", tier_preset);
            let crf_arg = format!("crf={}", tier_qp);
            cmd.args([
                "-c",
                "libx264",
                "-p",
                &preset_arg,
                "-p",
                &crf_arg,
                "-p",
                "tune=zerolatency",
                "-p",
                "keyint=60",
                "-p",
                "g=60",
                "-p",
                "x264-params=keyint=60:min-keyint=60:no-scenecut=1",
                "-b",
                "0",
                "--no-dmabuf",
            ]);
        }
        EncoderProfile::AmdHardware | EncoderProfile::IntelHardware => {
            let qp_arg = format!("qp={}", tier_qp);
            if std::path::Path::new("/dev/dri/renderD128").exists() {
                cmd.args(["-d", "/dev/dri/renderD128"]);
            }
            cmd.args(["-c", "h264_vaapi", "-b", "0", "-p", &qp_arg]);
        }
        EncoderProfile::NvidiaHardware => {
            let preset_arg = format!("preset={}", tier_preset);
            let cq_arg = format!("cq={}", tier_qp);
            cmd.args(["-c", "h264_nvenc", "-b", "0", "-p", &preset_arg, "-p", &cq_arg]);
        }
        EncoderProfile::Custom(_) => {
            let codec = if config.video.codec.is_empty() {
                "libx264"
            } else {
                config.video.codec.as_str()
            };
            let crf_str = config.video.crf.to_string();

            if codec.contains("vaapi") || codec.contains("amf") || codec.contains("qsv") {
                let linux_codec = if codec.contains("hevc") || codec.contains("265") {
                    "hevc_vaapi"
                } else {
                    "h264_vaapi"
                };
                let qp_arg = format!("qp={}", crf_str);
                if codec.contains("vaapi") && std::path::Path::new("/dev/dri/renderD128").exists() {
                    cmd.args(["-d", "/dev/dri/renderD128"]);
                }
                cmd.args(["-c", linux_codec, "-b", "0", "-p", &qp_arg]);
            } else if codec.contains("nvenc") {
                let nv_preset = match config.video.preset.as_str() {
                    "ultrafast" | "p1" => "p1",
                    "superfast" | "p2" => "p2",
                    "veryfast" | "p3" => "p3",
                    "fast" | "p4" => "p4",
                    _ => "p3",
                };
                let linux_codec = if codec.contains("hevc") || codec.contains("265") {
                    "hevc_nvenc"
                } else {
                    "h264_nvenc"
                };
                let preset_arg = format!("preset={}", nv_preset);
                let cq_arg = format!("cq={}", crf_str);
                cmd.args(["-c", linux_codec, "-b", "0", "-p", &preset_arg, "-p", &cq_arg]);
            } else if codec.contains("vp9") {
                let cpu_used = match config.video.preset.as_str() {
                    "ultrafast" => "8",
                    "superfast" => "7",
                    "veryfast" => "6",
                    "fast" => "5",
                    _ => "6",
                };
                let cpu_arg = format!("cpu-used={}", cpu_used);
                let crf_arg = format!("crf={}", crf_str);
                cmd.args([
                    "-c",
                    "libvpx-vp9",
                    "-b",
                    "0",
                    "-p",
                    "deadline=realtime",
                    "-p",
                    &cpu_arg,
                    "-p",
                    &crf_arg,
                ]);
            } else {
                let preset = if config.video.preset.is_empty() {
                    "ultrafast"
                } else {
                    config.video.preset.as_str()
                };
                let preset_arg = format!("preset={}", preset);
                let crf_arg = format!("crf={}", crf_str);
                cmd.args([
                    "-c",
                    codec,
                    "-p",
                    &preset_arg,
                    "-p",
                    &crf_arg,
                    "-p",
                    "tune=zerolatency",
                    "-p",
                    "keyint=60",
                    "-p",
                    "g=60",
                    "-p",
                    "x264-params=keyint=60:min-keyint=60:no-scenecut=1",
                    "-b",
                    "0",
                    "--no-dmabuf",
                ]);
            }
        }
    }
}

/// Comprueba si una fuente de audio específica está disponible en PulseAudio / PipeWire en Linux.
#[cfg(target_os = "linux")]
pub fn is_source_available(source_name: &str) -> bool {
    let output = match new_hidden_command("pactl")
        .args(["list", "short", "sources"])
        .output()
    {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).to_string(),
        _ => return false,
    };

    output.lines().any(|line| {
        let parts: Vec<&str> = line.split_whitespace().collect();
        parts.get(1).map_or(false, |name| *name == source_name)
    })
}

#[cfg(not(target_os = "linux"))]
pub fn is_source_available(source_name: &str) -> bool {
    !source_name.is_empty()
}

/// Obtiene el monitor o nombre del sink de audio por defecto usando pactl en Linux o WASAPI en Windows.
#[cfg(target_os = "linux")]
pub fn get_default_audio_sink() -> Option<String> {
    let output = new_hidden_command("pactl")
        .arg("get-default-sink")
        .output()
        .ok()?;

    if output.status.success() {
        let sink = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if !sink.is_empty() {
            return Some(sink);
        }
    }
    None
}

#[cfg(not(target_os = "linux"))]
pub fn get_default_audio_sink() -> Option<String> {
    Some("default_output".to_string())
}

/// Obtiene la fuente de entrada (micrófono) por defecto usando pactl en Linux o WASAPI en Windows.
#[cfg(target_os = "linux")]
pub fn get_default_audio_source() -> Option<String> {
    if is_source_available("easyeffects_source") {
        return Some("easyeffects_source".to_string());
    }

    let output = new_hidden_command("pactl")
        .arg("get-default-source")
        .output()
        .ok()?;

    if output.status.success() {
        let source = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if !source.is_empty() {
            return Some(source);
        }
    }
    None
}

#[cfg(not(target_os = "linux"))]
pub fn get_default_audio_source() -> Option<String> {
    Some("default_input".to_string())
}
