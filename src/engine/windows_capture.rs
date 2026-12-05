#[cfg(any(target_os = "windows", test))]
use std::process::Command;
#[cfg(target_os = "windows")]
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
#[cfg(target_os = "windows")]
use std::time::{Duration, Instant};

#[cfg(any(target_os = "windows", test))]
use super::WindowsCaptureBackend;
#[cfg(any(target_os = "windows", test))]
use crate::config::{Config, QualityTier};
#[cfg(any(target_os = "windows", test))]
use crate::profiles::EncoderProfile;

/// Resampler lineal y conversor de canales / formatos para mezcla de audio WASAPI en Windows.
pub struct WindowsAudioResampler {
    from_rate: f64,
    to_rate: f64,
    channels: usize,
    volume: f32,
    ratio: f64,
    pos: f64,
    prev_left: f32,
    prev_right: f32,
    curr_channel: usize,
    curr_frame_left: f32,
    curr_frame_right: f32,
    staging: Vec<f32>,
}

impl WindowsAudioResampler {
    pub fn new(sample_rate: u32, channels: usize, volume: f32) -> Self {
        let from_rate = sample_rate.max(1) as f64;
        let to_rate = 48000.0;
        let ratio = from_rate / to_rate;
        Self {
            from_rate,
            to_rate,
            channels: channels.max(1),
            volume,
            ratio,
            pos: 0.0,
            prev_left: 0.0,
            prev_right: 0.0,
            curr_channel: 0,
            curr_frame_left: 0.0,
            curr_frame_right: 0.0,
            staging: Vec::with_capacity(3840),
        }
    }

    pub fn push_sample_staged(&mut self, s: f32) {
        if self.curr_channel == 0 {
            self.curr_frame_left = s;
            if self.channels == 1 {
                self.curr_frame_right = s;
                self.feed_frame_staged();
            }
        } else if self.curr_channel == 1 {
            self.curr_frame_right = s;
            if self.channels == 2 {
                self.feed_frame_staged();
            }
        } else if self.curr_channel == self.channels - 1 {
            self.feed_frame_staged();
        }
        self.curr_channel = (self.curr_channel + 1) % self.channels;
    }

    pub fn push_sample(&mut self, s: f32, out: &Arc<Mutex<std::collections::VecDeque<f32>>>) {
        self.push_sample_staged(s);
        self.flush(out);
    }

    fn feed_frame_staged(&mut self) {
        let next_left = self.curr_frame_left;
        let next_right = self.curr_frame_right;

        if (self.from_rate - self.to_rate).abs() < 1.0 {
            self.staging.push(next_left * self.volume);
            self.staging.push(next_right * self.volume);
            return;
        }

        while self.pos < 1.0 {
            let t = self.pos as f32;
            let l = (1.0 - t) * self.prev_left + t * next_left;
            let r = (1.0 - t) * self.prev_right + t * next_right;
            self.staging.push(l * self.volume);
            self.staging.push(r * self.volume);
            self.pos += self.ratio;
        }
        self.pos -= 1.0;
        self.prev_left = next_left;
        self.prev_right = next_right;
    }

    pub fn flush(&mut self, out: &Arc<Mutex<std::collections::VecDeque<f32>>>) {
        if self.staging.is_empty() {
            return;
        }
        if let Ok(mut q) = out.lock() {
            q.extend(self.staging.drain(..));
            if q.len() > 96000 {
                let excess = q.len() - 48000;
                q.drain(..excess);
            }
        }
    }

    pub fn process_f32(&mut self, data: &[f32], out: &Arc<Mutex<std::collections::VecDeque<f32>>>) {
        for &s in data {
            self.push_sample_staged(s);
        }
        self.flush(out);
    }

    pub fn process_i16(&mut self, data: &[i16], out: &Arc<Mutex<std::collections::VecDeque<f32>>>) {
        for &s in data {
            let f = s as f32 / 32768.0;
            self.push_sample_staged(f);
        }
        self.flush(out);
    }

    pub fn process_u16(&mut self, data: &[u16], out: &Arc<Mutex<std::collections::VecDeque<f32>>>) {
        for &s in data {
            let f = (s as f32 - 32768.0) / 32768.0;
            self.push_sample_staged(f);
        }
        self.flush(out);
    }

    pub fn process_i32(&mut self, data: &[i32], out: &Arc<Mutex<std::collections::VecDeque<f32>>>) {
        for &s in data {
            self.push_sample_staged(s as f32 / 2147483648.0);
        }
        self.flush(out);
    }

    pub fn process_f64(&mut self, data: &[f64], out: &Arc<Mutex<std::collections::VecDeque<f32>>>) {
        for &s in data {
            self.push_sample_staged(s as f32);
        }
        self.flush(out);
    }
}

/// Decide si hay que reconstruir los streams de un endpoint de audio (desktop o mic).
#[cfg(any(target_os = "windows", test))]
pub(super) fn audio_endpoint_needs_rebuild(
    enabled: bool,
    bound: Option<&(String, u32, u16)>,
    dead: bool,
    current: Option<&(String, u32, u16)>,
) -> bool {
    enabled && (dead || bound != current)
}

/// Streams WASAPI activos (loopback + mic) junto con los dispositivos a los que están ligados.
#[cfg(target_os = "windows")]
struct WinCapture {
    streams: Vec<cpal::Stream>,
    dead: Arc<AtomicBool>,
    /// 0 = loopback de escritorio, 1 = micrófono: (nombre, sample_rate, canales).
    keys: [Option<(String, u32, u16)>; 2],
}

#[cfg(target_os = "windows")]
impl WinCapture {
    fn key(device: &cpal::Device, output: bool) -> Option<(String, u32, u16)> {
        use cpal::traits::DeviceTrait;
        let res = if output {
            device.default_output_config()
        } else {
            device.default_input_config()
        };
        let sc = res.ok()?;
        Some((device.name().unwrap_or_default(), sc.sample_rate().0, sc.channels()))
    }

    fn open(
        device: &cpal::Device,
        sc: cpal::SupportedStreamConfig,
        buf: &Arc<Mutex<std::collections::VecDeque<f32>>>,
        dead: &Arc<AtomicBool>,
    ) -> Option<cpal::Stream> {
        use cpal::traits::{DeviceTrait, StreamTrait};
        let format = sc.sample_format();
        let resampler = Arc::new(Mutex::new(WindowsAudioResampler::new(
            sc.sample_rate().0,
            sc.channels() as usize,
            1.0, // la ganancia en vivo se aplica en la mezcla del feeder
        )));
        let cfg: cpal::StreamConfig = sc.into();

        macro_rules! build {
            ($t:ty, $m:ident) => {{
                let (r, b, d) = (Arc::clone(&resampler), Arc::clone(buf), Arc::clone(dead));
                device.build_input_stream(
                    &cfg,
                    move |data: &[$t], _| {
                        if let Ok(mut r) = r.lock() {
                            r.$m(data, &b);
                        }
                    },
                    move |err| {
                        eprintln!("Aviso en stream WASAPI: {}", err);
                        d.store(true, Ordering::Relaxed);
                    },
                    None,
                )
            }};
        }

        let res = match format {
            cpal::SampleFormat::F32 => build!(f32, process_f32),
            cpal::SampleFormat::I16 => build!(i16, process_i16),
            cpal::SampleFormat::U16 => build!(u16, process_u16),
            cpal::SampleFormat::I32 => build!(i32, process_i32),
            cpal::SampleFormat::F64 => build!(f64, process_f64),
            other => {
                eprintln!("Formato WASAPI no soportado: {:?}", other);
                return None;
            }
        };
        let stream = match res {
            Ok(s) => s,
            Err(e) => {
                eprintln!("No se pudo abrir stream WASAPI: {}", e);
                return None;
            }
        };
        stream.play().ok()?;
        Some(stream)
    }

    fn start(
        host: &cpal::Host,
        config: &Config,
        sys_buf: &Arc<Mutex<std::collections::VecDeque<f32>>>,
        mic_buf: &Arc<Mutex<std::collections::VecDeque<f32>>>,
    ) -> Self {
        use cpal::traits::{DeviceTrait, HostTrait};
        let dead = Arc::new(AtomicBool::new(false));
        let mut streams = Vec::new();
        let mut keys: [Option<(String, u32, u16)>; 2] = [None, None];

        if config.audio.capture_desktop {
            if let Some(dev) = host.default_output_device() {
                if let (Some(key), Ok(sc)) = (Self::key(&dev, true), dev.default_output_config()) {
                    if let Some(s) = Self::open(&dev, sc, sys_buf, &dead) {
                        streams.push(s);
                        keys[0] = Some(key);
                    }
                }
            }
        }
        if config.audio.capture_mic {
            if let Some(dev) = host.default_input_device() {
                if let (Some(key), Ok(sc)) = (Self::key(&dev, false), dev.default_input_config()) {
                    if let Some(s) = Self::open(&dev, sc, mic_buf, &dead) {
                        streams.push(s);
                        keys[1] = Some(key);
                    }
                }
            }
        }
        Self { streams, dead, keys }
    }

    /// `true` si algún dispositivo por defecto cambió, apareció/desapareció o su stream reportó error.
    fn is_stale(&self, host: &cpal::Host, cfg: &Config) -> bool {
        use cpal::traits::HostTrait;
        let dead = self.dead.load(Ordering::Relaxed);
        let desktop = if cfg.audio.capture_desktop {
            host.default_output_device().and_then(|d| Self::key(&d, true))
        } else {
            None
        };
        let mic = if cfg.audio.capture_mic {
            host.default_input_device().and_then(|d| Self::key(&d, false))
        } else {
            None
        };
        audio_endpoint_needs_rebuild(cfg.audio.capture_desktop, self.keys[0].as_ref(), dead, desktop.as_ref())
            || audio_endpoint_needs_rebuild(cfg.audio.capture_mic, self.keys[1].as_ref(), dead, mic.as_ref())
    }
}

/// Inicia el feeder de audio WASAPI Loopback y Micrófono con cpal transmitiendo PCM crudo estéreo a 48 kHz vía TCP local.
#[cfg(target_os = "windows")]
pub(super) fn start_windows_audio_feeder(
    config: &Config,
    gain_system: &Arc<std::sync::atomic::AtomicU32>,
    gain_mic: &Arc<std::sync::atomic::AtomicU32>,
) -> std::io::Result<(u16, Arc<AtomicBool>)> {
    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    let stop_flag = Arc::new(AtomicBool::new(false));
    let stop_flag_clone = Arc::clone(&stop_flag);

    let system_buffer = Arc::new(Mutex::new(std::collections::VecDeque::<f32>::new()));
    let mic_buffer = Arc::new(Mutex::new(std::collections::VecDeque::<f32>::new()));
    let config_clone = config.clone();
    gain_system.store(config.audio.volume_system.clamp(0.0, 1.5).to_bits(), Ordering::Relaxed);
    gain_mic.store(config.audio.volume_mic.clamp(0.0, 1.5).to_bits(), Ordering::Relaxed);
    let (gain_system, gain_mic) = (Arc::clone(gain_system), Arc::clone(gain_mic));

    // Feeder Thread continuo hacia FFmpeg a 48000 Hz estéreo cada 20ms
    std::thread::Builder::new()
        .name("sane-rec-win-audio-feeder".into())
        .spawn(move || {
            let host = cpal::default_host();
            let mut cap = WinCapture::start(&host, &config_clone, &system_buffer, &mic_buffer);


            let _ = listener.set_nonblocking(true);
            let mut stream_opt = None;
            while !stop_flag_clone.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((conn, _)) => {
                        stream_opt = Some(conn);
                        break;
                    }
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    Err(_) => return,
                }
            }
            let mut stream = match stream_opt {
                Some(s) => s,
                None => return,
            };
            let _ = stream.set_nonblocking(false);
            let _ = stream.set_nodelay(true);

            #[cfg(target_os = "windows")]
            #[link(name = "winmm")]
            extern "system" {
                fn timeBeginPeriod(uperiod: u32) -> u32;
                fn timeEndPeriod(uperiod: u32) -> u32;
            }

            struct WinHighPrecisionTimer;
            impl WinHighPrecisionTimer {
                fn new() -> Self {
                    #[cfg(target_os = "windows")]
                    unsafe {
                        timeBeginPeriod(1);
                    }
                    Self
                }
            }
            impl Drop for WinHighPrecisionTimer {
                fn drop(&mut self) {
                    #[cfg(target_os = "windows")]
                    unsafe {
                        timeEndPeriod(1);
                    }
                }
            }

            let _precision_timer = WinHighPrecisionTimer::new();

            // Al conectar FFmpeg, purgar cualquier muestra residual acumulada durante el arranque
            if let Ok(mut q) = system_buffer.lock() {
                q.clear();
            }
            if let Ok(mut q) = mic_buffer.lock() {
                q.clear();
            }

            let start_time = Instant::now();
            let mut total_frames_sent: u64 = 0;
            let mut send_buf = vec![0u8; 3840]; // 960 frames * 2 canales * 2 bytes = 3840 bytes
            let mut next_health = Instant::now() + Duration::from_millis(1000);

            while !stop_flag_clone.load(Ordering::Relaxed) {
                let elapsed = start_time.elapsed();
                let expected_frames = (elapsed.as_secs_f64() * 48000.0) as u64;

                // Protección contra drift / congelación prolongada de reloj (> 1s)
                if expected_frames > total_frames_sent + 48000 {
                    total_frames_sent = expected_frames;
                }

                // Tick de salud 1 Hz: reconecta WASAPI si cambió el dispositivo por defecto o el stream murió.
                if Instant::now() >= next_health {
                    next_health = Instant::now() + Duration::from_millis(1000);
                    if cap.is_stale(&host, &config_clone) {
                        // Soltar los streams ANTES de tocar los buffers (evita deadlock con cpal::Stream::drop).
                        drop(cap);
                        if let Ok(mut q) = system_buffer.lock() {
                            q.clear();
                        }
                        if let Ok(mut q) = mic_buffer.lock() {
                            q.clear();
                        }
                        cap = WinCapture::start(&host, &config_clone, &system_buffer, &mic_buffer);
                        eprintln!("Audio WASAPI: dispositivo reconectado ({} stream(s))", cap.streams.len());
                    }
                }

                // Control estricto de ritmo (48 kHz estéreo):
                // Si ya enviamos todos los fotogramas esperados hasta el tiempo real transcurrido,
                // dormimos de forma proporcional evitando spin-wait de 100% CPU y sin sobre-dormir.
                if total_frames_sent >= expected_frames {
                    let diff_frames = total_frames_sent - expected_frames;
                    let diff_ms = diff_frames / 48; // 48 frames por milisegundo a 48000 Hz
                    if diff_ms >= 2 {
                        let sleep_ms = ((diff_ms - 1).min(10)).max(1);
                        std::thread::sleep(Duration::from_millis(sleep_ms));
                    } else {
                        std::thread::yield_now();
                    }
                    continue;
                }

                {
                    let mut sys_q = system_buffer.lock().unwrap();
                    let mut mic_q = mic_buffer.lock().unwrap();
                    let gain_sys = f32::from_bits(gain_system.load(Ordering::Relaxed));
                    let gain_mic = f32::from_bits(gain_mic.load(Ordering::Relaxed));

                    // Purgar acumulación si el buffer excede 100ms (4800 frames = 9600 muestras)
                    if sys_q.len() > 9600 {
                        let excess = sys_q.len() - 4800;
                        sys_q.drain(..excess);
                    }
                    if mic_q.len() > 9600 {
                        let excess = mic_q.len() - 4800;
                        mic_q.drain(..excess);
                    }

                    let mut offset = 0;
                    for _ in 0..960 {
                        let sys_l = sys_q.pop_front().unwrap_or(0.0);
                        let sys_r = sys_q.pop_front().unwrap_or(0.0);
                        let mic_l = mic_q.pop_front().unwrap_or(0.0);
                        let mic_r = mic_q.pop_front().unwrap_or(0.0);

                        let mixed_l = (sys_l * gain_sys + mic_l * gain_mic).clamp(-1.0, 1.0);
                        let mixed_r = (sys_r * gain_sys + mic_r * gain_mic).clamp(-1.0, 1.0);

                        let s16_l = (mixed_l * 32767.0) as i16;
                        let s16_r = (mixed_r * 32767.0) as i16;

                        let b_l = s16_l.to_le_bytes();
                        let b_r = s16_r.to_le_bytes();

                        send_buf[offset] = b_l[0];
                        send_buf[offset + 1] = b_l[1];
                        send_buf[offset + 2] = b_r[0];
                        send_buf[offset + 3] = b_r[1];
                        offset += 4;
                    }
                }

                use std::io::Write;
                if stream.write_all(&send_buf).is_err() {
                    break;
                }

                total_frames_sent += 960;
            }
        })
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))?;

    Ok((port, stop_flag))
}

/// Resuelve el códec de vídeo efectivo que usará FFmpeg en Windows y si es H.264 o HEVC.
/// Refleja exactamente la selección de códec de `apply_windows_profile_args`.
#[cfg(any(target_os = "windows", test))]
pub(super) fn resolve_windows_encoder(config: &Config) -> (&'static str, bool, bool) {
    let profile = config
        .profile
        .active_profile
        .parse::<EncoderProfile>()
        .unwrap_or(EncoderProfile::SaneSafe);

    match profile {
        EncoderProfile::SaneSafe => ("libx264", true, false),
        EncoderProfile::AmdHardware => ("h264_amf", true, false),
        EncoderProfile::NvidiaHardware => ("h264_nvenc", true, false),
        EncoderProfile::IntelHardware => ("h264_qsv", true, false),
        EncoderProfile::Custom(_) => {
            let codec = if config.video.codec.is_empty() {
                "libx264"
            } else {
                config.video.codec.as_str()
            };
            let is_hevc = codec.contains("hevc") || codec.contains("265");

            if codec.contains("nvenc") {
                if is_hevc {
                    ("hevc_nvenc", false, true)
                } else {
                    ("h264_nvenc", true, false)
                }
            } else if codec.contains("amf") || codec.contains("vaapi") {
                if is_hevc {
                    ("hevc_amf", false, true)
                } else {
                    ("h264_amf", true, false)
                }
            } else if codec.contains("qsv") {
                if is_hevc {
                    ("hevc_qsv", false, true)
                } else {
                    ("h264_qsv", true, false)
                }
            } else if codec.contains("vp9") {
                ("libvpx-vp9", false, false)
            } else if codec == "libx265" || is_hevc {
                ("libx265", false, true)
            } else {
                ("libx264", true, false)
            }
        }
    }
}

/// Renderiza el comando FFmpeg completo para telemetría de benchmark.
#[cfg(target_os = "windows")]
pub(super) fn render_ffmpeg_command(cmd: &Command) -> String {
    format!(
        "ffmpeg {}",
        cmd.get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join(" ")
    )
}

/// Aplica los argumentos de entrada y captura de pantalla y audio en Windows.
/// Utiliza Desktop Duplication API (ddagrab / DXGI) para captura nativa a 60 FPS acelerada por hardware,
/// con fallback automático o selector para gdigrab cuando se capturan ventanas individuales.
#[cfg(any(target_os = "windows", test))]
pub fn apply_windows_input_args(
    cmd: &mut Command,
    config: &Config,
    audio_port: Option<u16>,
    requested_backend: WindowsCaptureBackend,
) -> WindowsCaptureBackend {
    let fps_str = config.video.fps.to_string();
    let target = config.video.target.trim();

    // Input 0: Video (baja latencia y búfer ágil para 60 FPS en resoluciones altas)
    cmd.args([
        "-probesize",
        "32M",
        "-analyzeduration",
        "0",
        "-fflags",
        "+nobuffer+flush_packets",
    ]);

    let actual_backend = if target.starts_with("title=") || target.starts_with("window:") {
        let win_title = target
            .strip_prefix("title=")
            .or_else(|| target.strip_prefix("window:"))
            .unwrap_or(target)
            .trim();

        // 1. Intentar captura por hardware acelerada DXGI con recorte DWM exacto a 60 FPS
        if let Some(crop_info) = crate::discovery::get_window_monitor_crop_by_title(win_title) {
            let outputs = crate::discovery::get_connected_outputs();
            let output_idx = outputs
                .iter()
                .position(|o| o.name.eq_ignore_ascii_case(&crop_info.device_name))
                .unwrap_or(0);

            cmd.args([
                "-f",
                "lavfi",
                "-i",
                &format!(
                    "ddagrab=output_idx={}:framerate={}:draw_mouse=1",
                    output_idx, fps_str
                ),
            ]);
            WindowsCaptureBackend::DdaGrab
        } else if let Some((x, y, w, h)) = crate::discovery::get_window_capture_rect(win_title) {
            // 2. Fallback defensivo a GDI con coordenadas normalizadas si DWM no estuvo disponible
            if w >= 64 && h >= 64 {
                cmd.args([
                    "-f",
                    "gdigrab",
                    "-framerate",
                    &fps_str,
                    "-offset_x",
                    &x.to_string(),
                    "-offset_y",
                    &y.to_string(),
                    "-video_size",
                    &format!("{}x{}", w, h),
                    "-draw_mouse",
                    "1",
                    "-i",
                    "desktop",
                ]);
            } else {
                cmd.args([
                    "-f",
                    "gdigrab",
                    "-framerate",
                    &fps_str,
                    "-draw_mouse",
                    "1",
                    "-i",
                    "desktop",
                ]);
            }
            WindowsCaptureBackend::GdiGrab
        } else {
            cmd.args([
                "-f",
                "gdigrab",
                "-framerate",
                &fps_str,
                "-draw_mouse",
                "1",
                "-i",
                "desktop",
            ]);
            WindowsCaptureBackend::GdiGrab
        }
    } else {
        match requested_backend {
            WindowsCaptureBackend::DdaGrab => {
                let outputs = crate::discovery::get_connected_outputs();
                let output_idx = if !target.is_empty() && !target.eq_ignore_ascii_case("desktop") {
                    outputs
                        .iter()
                        .position(|o| o.name.eq_ignore_ascii_case(target))
                        .unwrap_or(0)
                } else {
                    outputs
                        .iter()
                        .position(|o| o.is_current)
                        .unwrap_or(0)
                };

                cmd.args([
                    "-f",
                    "lavfi",
                    "-i",
                    &format!(
                        "ddagrab=output_idx={}:framerate={}:draw_mouse=1",
                        output_idx, fps_str
                    ),
                ]);
                WindowsCaptureBackend::DdaGrab
            }
            WindowsCaptureBackend::GdiGrab => {
                let outputs = crate::discovery::get_connected_outputs();
                let matched_output = outputs
                    .iter()
                    .find(|o| o.name.eq_ignore_ascii_case(target))
                    .or_else(|| outputs.iter().find(|o| o.is_current))
                    .or_else(|| outputs.first());

                if let Some(o) = matched_output {
                    if o.width > 0 && o.height > 0 {
                        let w = (o.width & !1).max(2);
                        let h = (o.height & !1).max(2);
                        cmd.args([
                            "-f",
                            "gdigrab",
                            "-framerate",
                            &fps_str,
                            "-offset_x",
                            &o.x.to_string(),
                            "-offset_y",
                            &o.y.to_string(),
                            "-video_size",
                            &format!("{}x{}", w, h),
                            "-draw_mouse",
                            "1",
                            "-i",
                            "desktop",
                        ]);
                    } else {
                        cmd.args([
                            "-f",
                            "gdigrab",
                            "-framerate",
                            &fps_str,
                            "-draw_mouse",
                            "1",
                            "-i",
                            "desktop",
                        ]);
                    }
                } else {
                    cmd.args([
                        "-f",
                        "gdigrab",
                        "-framerate",
                        &fps_str,
                        "-draw_mouse",
                        "1",
                        "-i",
                        "desktop",
                    ]);
                }
                WindowsCaptureBackend::GdiGrab
            }
        }
    };

    // Input 1: Audio PCM crudo continuo s16le a 48000 Hz estéreo vía TCP local
    if let Some(port) = audio_port {
        let tcp_url = format!("tcp://127.0.0.1:{}", port);
        cmd.args([
            "-fflags",
            "+nobuffer",
            "-f",
            "s16le",
            "-ar",
            "48000",
            "-ac",
            "2",
            "-i",
            &tcp_url,
        ]);
    }

    if config.video.watermark_mode == "all" {
        if let Some(wm_path) = crate::config::ensure_watermark_asset() {
            cmd.arg("-i").arg(wm_path);
        }
    }

    actual_backend
}

/// Genera el filtro de video de Windows optimizado para resoluciones escaladas o nativas
/// respetando la relación de aspecto real del monitor sin forzar DAR 16:9.
#[cfg(any(target_os = "windows", test))]
pub fn build_windows_scale_filter(scale: &str) -> String {
    let s = scale.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("none") || s == "Nativa (100%)" {
        "scale=trunc(iw/2)*2:trunc(ih/2)*2".to_string()
    } else {
        let target_scale = s.replace('x', ":");
        format!("scale={},setsar=1/1", target_scale)
    }
}

/// Retorna `(preset_or_quality, qp_or_crf)` para los 4 encoders base en Windows según `QualityTier`.
#[cfg(any(target_os = "windows", test))]
pub(super) fn windows_tier_params(profile: &EncoderProfile, tier: QualityTier) -> (&'static str, &'static str) {
    match (profile, tier) {
        (EncoderProfile::SaneSafe, QualityTier::Low) => ("ultrafast", "23"),
        (EncoderProfile::SaneSafe, QualityTier::Medium) => ("superfast", "21"),
        (EncoderProfile::SaneSafe, QualityTier::High) => ("faster", "18"),
        (EncoderProfile::AmdHardware, QualityTier::Low) => ("speed", "22"),
        (EncoderProfile::AmdHardware, QualityTier::Medium) => ("balanced", "20"),
        (EncoderProfile::AmdHardware, QualityTier::High) => ("quality", "18"),
        (EncoderProfile::NvidiaHardware, QualityTier::Low) => ("p1", "23"),
        (EncoderProfile::NvidiaHardware, QualityTier::Medium) => ("p4", "21"),
        (EncoderProfile::NvidiaHardware, QualityTier::High) => ("p5", "19"),
        (EncoderProfile::IntelHardware, QualityTier::Low) => ("veryfast", "23"),
        (EncoderProfile::IntelHardware, QualityTier::Medium) => ("faster", "21"),
        (EncoderProfile::IntelHardware, QualityTier::High) => ("medium", "18"),
        (EncoderProfile::Custom(_), _) => ("", ""),
    }
}

/// Configura los parámetros de codificación de hardware y CPU en Windows según el perfil activo.
#[cfg(any(target_os = "windows", test))]
pub fn apply_windows_profile_args(
    cmd: &mut Command,
    config: &Config,
    has_audio: bool,
    backend: WindowsCaptureBackend,
) {
    let profile = config
        .profile
        .active_profile
        .parse::<EncoderProfile>()
        .unwrap_or(EncoderProfile::SaneSafe);

    let scale_filter = build_windows_scale_filter(&config.video.scale);
    let target = config.video.target.trim();
    let crop_filter = if (target.starts_with("title=") || target.starts_with("window:"))
        && backend == WindowsCaptureBackend::DdaGrab
    {
        let win_title = target
            .strip_prefix("title=")
            .or_else(|| target.strip_prefix("window:"))
            .unwrap_or(target)
            .trim();
        crate::discovery::get_window_monitor_crop_by_title(win_title).map(|c| c.crop_filter)
    } else {
        None
    };

    let full_filter = if backend == WindowsCaptureBackend::DdaGrab {
        if let Some(crop) = crop_filter {
            format!("hwdownload,format=bgra,{},{}", crop, scale_filter)
        } else {
            format!("hwdownload,format=bgra,{}", scale_filter)
        }
    } else {
        scale_filter
    };
    let fps_str = config.video.fps.to_string();
    let wm_input_idx = if config.video.watermark_mode == "all"
        && crate::config::ensure_watermark_asset().is_some()
    {
        Some(if has_audio { 2 } else { 1 })
    } else {
        None
    };
    if let Some(wm_idx) = wm_input_idx {
        cmd.arg("-filter_complex").arg(format!(
            "[0:v]{}[base];[{}:v][base]scale2ref=w=oh*mdar:h=ih*0.045[wm][base];[base][wm]overlay=W-w-18:H-h-18[vout]",
            full_filter, wm_idx
        ));
        cmd.args(["-r", &fps_str, "-fps_mode", "cfr"]);
    } else {
        cmd.args(["-vf", &full_filter, "-r", &fps_str, "-fps_mode", "cfr"]);
    }

    let cpu_threads = std::thread::available_parallelism()
        .map(|n| n.get().clamp(4, 8))
        .unwrap_or(4)
        .to_string();

    let (tier_preset, tier_qp) = windows_tier_params(&profile, config.profile.quality_tier);

    match profile {
        EncoderProfile::SaneSafe => {
            cmd.args([
                "-c:v",
                "libx264",
                "-preset",
                tier_preset,
                "-tune",
                "zerolatency",
                "-threads",
                &cpu_threads,
                "-crf",
                tier_qp,
                "-bf",
                "0",
                "-pix_fmt",
                "yuv420p",
            ]);
        }
        EncoderProfile::AmdHardware => {
            cmd.args([
                "-c:v",
                "h264_amf",
                "-usage",
                "lowlatency",
                "-quality",
                tier_preset,
                "-rc",
                "cqp",
                "-qp_i",
                tier_qp,
                "-qp_p",
                tier_qp,
            ]);
            cmd.arg("-pix_fmt").arg("nv12");
            cmd.args(["-header_insertion_mode", "gop"]);
        }
        EncoderProfile::NvidiaHardware => {
            cmd.args([
                "-c:v",
                "h264_nvenc",
                "-preset",
                tier_preset,
                "-tune",
                "ull",
                "-zerolatency",
                "1",
                "-rc",
                "constqp",
                "-qp",
                tier_qp,
                "-bf",
                "0",
            ]);
            cmd.arg("-pix_fmt").arg("yuv420p");
            cmd.args(["-forced-idr", "1", "-aud", "1"]);
        }
        EncoderProfile::IntelHardware => {
            cmd.args([
                "-c:v",
                "h264_qsv",
                "-preset",
                tier_preset,
                "-global_quality",
                tier_qp,
                "-pix_fmt",
                "nv12",
                "-bf",
                "0",
                "-async_depth",
                "1",
                "-look_ahead",
                "0",
                "-forced_idr",
                "1",
            ]);
        }
        EncoderProfile::Custom(_) => {
            let codec = if config.video.codec.is_empty() {
                "libx264"
            } else {
                config.video.codec.as_str()
            };
            let crf_str = config.video.crf.to_string();

            if codec.contains("nvenc") {
                let nv_preset = match config.video.preset.as_str() {
                    "ultrafast" | "p1" => "p1",
                    "superfast" | "p2" => "p2",
                    "veryfast" | "p3" => "p3",
                    "fast" | "p4" => "p4",
                    _ => "p1",
                };
                let win_codec = if codec.contains("hevc") || codec.contains("265") {
                    "hevc_nvenc"
                } else {
                    "h264_nvenc"
                };
                cmd.args([
                    "-c:v",
                    win_codec,
                    "-preset",
                    nv_preset,
                    "-tune",
                    "ull",
                    "-zerolatency",
                    "1",
                    "-rc",
                    "constqp",
                    "-qp",
                    &crf_str,
                    "-bf",
                    "0",
                    "-pix_fmt",
                    "yuv420p",
                    "-forced-idr",
                    "1",
                    "-aud",
                    "1",
                ]);
            } else if codec.contains("amf") || codec.contains("vaapi") {
                let amf_quality = match config.video.preset.as_str() {
                    "ultrafast" | "speed" => "speed",
                    "veryfast" | "balanced" => "balanced",
                    "fast" | "quality" => "quality",
                    _ => "speed",
                };
                let win_codec = if codec.contains("hevc") || codec.contains("265") {
                    "hevc_amf"
                } else {
                    "h264_amf"
                };
                let amf_qp = if config.video.crf > 0 {
                    config.video.crf
                } else {
                    22
                }
                .to_string();
                cmd.args([
                    "-c:v",
                    win_codec,
                    "-usage",
                    "lowlatency",
                    "-quality",
                    amf_quality,
                    "-rc",
                    "cqp",
                    "-qp_i",
                    &amf_qp,
                    "-qp_p",
                    &amf_qp,
                    "-pix_fmt",
                    "nv12",
                    "-header_insertion_mode",
                    "gop",
                ]);
            } else if codec.contains("qsv") {
                let qsv_preset = match config.video.preset.as_str() {
                    "ultrafast" => "veryfast",
                    "superfast" | "faster" => "faster",
                    "veryfast" => "fast",
                    "fast" | "medium" => "medium",
                    _ => "veryfast",
                };
                let win_codec = if codec.contains("hevc") || codec.contains("265") {
                    "hevc_qsv"
                } else {
                    "h264_qsv"
                };
                cmd.args([
                    "-c:v",
                    win_codec,
                    "-preset",
                    qsv_preset,
                    "-global_quality",
                    &crf_str,
                    "-pix_fmt",
                    "nv12",
                    "-bf",
                    "0",
                    "-async_depth",
                    "1",
                    "-look_ahead",
                    "0",
                    "-forced_idr",
                    "1",
                ]);
            } else if codec.contains("vp9") {
                let cpu_used = match config.video.preset.as_str() {
                    "ultrafast" => "8",
                    "superfast" => "7",
                    "veryfast" => "6",
                    "fast" => "5",
                    _ => "6",
                };
                cmd.args([
                    "-c:v",
                    "libvpx-vp9",
                    "-deadline",
                    "realtime",
                    "-cpu-used",
                    cpu_used,
                    "-crf",
                    &crf_str,
                    "-b:v",
                    "0",
                    "-pix_fmt",
                    "yuv420p",
                ]);
            } else if codec == "libx265" || codec.contains("265") || codec.contains("hevc") {
                let preset = if config.video.preset.is_empty() {
                    "ultrafast"
                } else {
                    config.video.preset.as_str()
                };
                cmd.args([
                    "-c:v",
                    "libx265",
                    "-preset",
                    preset,
                    "-crf",
                    &crf_str,
                    "-tune",
                    "zerolatency",
                    "-threads",
                    "4",
                    "-bf",
                    "0",
                    "-pix_fmt",
                    "yuv420p",
                ]);
            } else {
                let preset = if config.video.preset.is_empty() {
                    "ultrafast"
                } else {
                    config.video.preset.as_str()
                };
                cmd.args([
                    "-c:v",
                    codec,
                    "-preset",
                    preset,
                    "-crf",
                    &crf_str,
                    "-tune",
                    "zerolatency",
                    "-threads",
                    "4",
                    "-bf",
                    "0",
                    "-pix_fmt",
                    "yuv420p",
                ]);
            }
        }
    }

    let video_map = if wm_input_idx.is_some() { "[vout]" } else { "0:v:0" };
    if has_audio {
        cmd.args([
            "-c:a",
            "aac",
            "-b:a",
            "192k",
            "-ar",
            "48000",
            "-ac",
            "2",
            "-af",
            "aresample=async=1000",
            "-map",
            video_map,
            "-map",
            "1:a:0",
        ]);
    } else {
        cmd.args([
            "-an",
            "-map", video_map,
        ]);
    }
}
