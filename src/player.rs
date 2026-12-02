use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use serde_json::Value;
use std::collections::VecDeque;
use std::io::Read;
use std::path::PathBuf;
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct PlayerFrame {
    pub width: u32,
    pub height: u32,
    pub rgb_data: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlayerState {
    pub playing: bool,
    pub position_secs: f32,
    pub duration_secs: f32,
    pub ended: bool,
    pub error: Option<String>,
}

pub fn format_time_mmss(secs: f32) -> String {
    let secs = if secs.is_finite() && secs >= 0.0 {
        secs as u64
    } else {
        0
    };
    format!("{:02}:{:02}", secs / 60, secs % 60)
}

fn make_even(value: u32) -> u32 {
    if value <= 1 { value } else { value - (value % 2) }.max(2)
}

pub fn compute_preview_size(src_w: u32, src_h: u32, max_width: u32) -> (u32, u32) {
    if src_w == 0 || src_h == 0 {
        return (640, 360);
    }
    let mut width = src_w.min(max_width);
    if width == 0 {
        width = src_w;
    }
    let height = ((src_h as u64 * width as u64 + src_w as u64 / 2) / src_w as u64) as u32;
    width = make_even(width);
    let height = make_even(height);
    (width.min(src_w.max(2)), height)
}

#[derive(Debug, Clone, Copy)]
struct ClipMeta {
    duration: f32,
    width: u32,
    height: u32,
    has_audio: bool,
}

fn probe_clip_metadata(path: &std::path::Path) -> ClipMeta {
    let mut duration = 0.0f32;
    let mut width = 960u32;
    let mut height = 540u32;
    let mut has_audio = false;

    let result = crate::discovery::new_hidden_command(crate::discovery::resolve_binary("ffprobe"))
        .arg("-v")
        .arg("error")
        .arg("-show_entries")
        .arg("stream=codec_type,width,height")
        .arg("-show_entries")
        .arg("format=duration")
        .arg("-of")
        .arg("json")
        .arg(path)
        .output();

    if let Ok(output) = result {
        if let Ok(json) = serde_json::from_slice::<Value>(&output.stdout) {
            if let Some(value) = json.pointer("/format/duration").and_then(|v| v.as_f64()) {
                duration = value as f32;
            } else if let Some(value) = json.pointer("/format/duration").and_then(|v| v.as_str()) {
                duration = value.parse::<f32>().unwrap_or(0.0);
            }
            if let Some(streams) = json.get("streams").and_then(|v| v.as_array()) {
                if let Some(video) = streams
                    .iter()
                    .find(|s| s.get("codec_type").and_then(|v| v.as_str()) == Some("video"))
                {
                    width = video
                        .get("width")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(width as u64) as u32;
                    height = video
                        .get("height")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(height as u64) as u32;
                    if width == 0 {
                        width = 960;
                    }
                    if height == 0 {
                        height = 540;
                    }
                }
                has_audio = streams
                    .iter()
                    .any(|s| s.get("codec_type").and_then(|v| v.as_str()) == Some("audio"));
            }
        }
    }
    if !duration.is_finite() || duration < 0.0 {
        duration = 0.0;
    }
    ClipMeta {
        duration,
        width,
        height,
        has_audio,
    }
}

struct Session {
    cancel: Arc<AtomicBool>,
    video_child: Arc<Mutex<Option<Child>>>,
    audio_child: Arc<Mutex<Option<Child>>>,
    video_handle: Option<JoinHandle<()>>,
    audio_handle: Option<JoinHandle<()>>,
}

impl Session {
    fn stop(mut self) {
        self.cancel.store(true, Ordering::SeqCst);

        // Take handles out of mutexes before kill()/wait() so worker threads never contend on locks.
        let mut children = Vec::with_capacity(2);
        for slot in [&self.video_child, &self.audio_child] {
            if let Ok(mut guard) = slot.lock() {
                if let Some(child) = guard.take() {
                    children.push(child);
                }
            }
        }
        for mut process in children {
            let _ = process.kill();
            let _ = process.wait();
        }

        // Join workers so the previous cpal output stream is fully dropped before a new one opens.
        if let Some(handle) = self.audio_handle.take() {
            let _ = handle.join();
        }
        if let Some(handle) = self.video_handle.take() {
            let _ = handle.join();
        }
    }
}

type FrameCb = Arc<dyn Fn(PlayerFrame) + Send + Sync>;
type StateCb = Arc<dyn Fn(PlayerState) + Send + Sync>;

enum PlayerCommand {
    Open {
        path: PathBuf,
        on_frame: FrameCb,
        on_state: StateCb,
    },
    TogglePlayPause,
    Seek(f32),
    Stop,
    Shutdown,
}

struct PlayerRuntime {
    state: Arc<Mutex<PlayerState>>,
    session: Option<Session>,
    path: Option<PathBuf>,
    meta: Option<ClipMeta>,
    on_frame: Option<FrameCb>,
    on_state: Option<StateCb>,
    volume: Arc<AtomicU32>,
    muted: Arc<AtomicBool>,
}

impl PlayerRuntime {
    fn emit_state(&self) {
        if let Some(cb) = self.on_state.as_ref() {
            if let Ok(state) = self.state.lock() {
                cb(state.clone());
            }
        }
    }

    fn stop_active_session(&mut self) {
        if let Some(session) = self.session.take() {
            session.stop();
        }
    }

    fn start_session(&mut self, start_pos: f32) {
        self.stop_active_session();
        let (Some(path), Some(meta), Some(on_frame), Some(on_state)) = (
            self.path.clone(),
            self.meta,
            self.on_frame.clone(),
            self.on_state.clone(),
        ) else {
            return;
        };

        let cancel = Arc::new(AtomicBool::new(false));
        let video_child: Arc<Mutex<Option<Child>>> = Arc::new(Mutex::new(None));
        let audio_child: Arc<Mutex<Option<Child>>> = Arc::new(Mutex::new(None));

        let (preview_width, preview_height) = compute_preview_size(meta.width, meta.height, 720);
        let state = Arc::clone(&self.state);
        let cancel_video = Arc::clone(&cancel);
        let video_slot = Arc::clone(&video_child);
        let path_video = path.clone();
        let duration = meta.duration;

        let video_handle = thread::spawn(move || {
            let mut command =
                crate::discovery::new_hidden_command(crate::discovery::resolve_binary("ffmpeg"));
            let child_result = command
                .arg("-hide_banner")
                .arg("-loglevel")
                .arg("error")
                .arg("-ss")
                .arg(format!("{:.3}", start_pos))
                .arg("-i")
                .arg(&path_video)
                .arg("-an")
                .arg("-vf")
                .arg(format!(
                    "scale={}:{}:flags=fast_bilinear,fps=60",
                    preview_width, preview_height
                ))
                .arg("-pix_fmt")
                .arg("rgb24")
                .arg("-f")
                .arg("rawvideo")
                .arg("pipe:1")
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn();

            let mut child = match child_result {
                Ok(child) => child,
                Err(err) => {
                    if let Ok(mut s) = state.lock() {
                        s.error = Some(err.to_string());
                        s.playing = false;
                    }
                    on_state(state.lock().map(|s| s.clone()).unwrap_or_else(|_| {
                        PlayerState {
                            playing: false,
                            position_secs: start_pos,
                            duration_secs: duration,
                            ended: false,
                            error: Some(err.to_string()),
                        }
                    }));
                    cancel_video.store(true, Ordering::SeqCst);
                    return;
                }
            };
            let Some(stdout) = child.stdout.take() else {
                let _ = child.kill();
                let _ = child.wait();
                return;
            };
            if cancel_video.load(Ordering::SeqCst) {
                let _ = child.kill();
                let _ = child.wait();
                return;
            }
            if let Ok(mut slot) = video_slot.lock() {
                *slot = Some(child);
            }

            let frame_size = preview_width as usize * preview_height as usize * 3;
            let mut stdout = std::io::BufReader::with_capacity(frame_size.max(65536), stdout);
            let mut frame = vec![0u8; frame_size];
            let mut anchor: Option<Instant> = None;
            let mut frame_index = 0u64;
            let mut last_state_emit = Instant::now();
            loop {
                if cancel_video.load(Ordering::SeqCst) {
                    break;
                }
                match stdout.read_exact(&mut frame) {
                    Ok(_) => {}
                    Err(_) => {
                        if !cancel_video.load(Ordering::SeqCst) {
                            cancel_video.store(true, Ordering::SeqCst);
                            if let Ok(mut s) = state.lock() {
                                s.position_secs = duration;
                                s.playing = false;
                                s.ended = true;
                            }
                            if let Ok(s) = state.lock() {
                                on_state(s.clone());
                            }
                        }
                        break;
                    }
                }
                let anchor_now = *anchor.get_or_insert_with(Instant::now);
                let target = start_pos + frame_index as f32 / 60.0;
                let elapsed_secs = anchor_now.elapsed().as_secs_f32();
                let mut skipped = false;
                if elapsed_secs < target - start_pos {
                    let mut remaining = target - start_pos - elapsed_secs;
                    while remaining > 0.0 {
                        if cancel_video.load(Ordering::SeqCst) {
                            break;
                        }
                        let step = remaining.min(0.008);
                        thread::sleep(Duration::from_secs_f32(step));
                        remaining -= step;
                    }
                } else if elapsed_secs > (target - start_pos) + 0.050 {
                    skipped = true;
                }
                if !cancel_video.load(Ordering::SeqCst) {
                    if let Ok(mut s) = state.lock() {
                        s.position_secs = if duration > 0.0 {
                            target.min(duration)
                        } else {
                            target
                        };
                    }
                    if !skipped {
                        on_frame(PlayerFrame {
                            width: preview_width,
                            height: preview_height,
                            rgb_data: frame.clone(),
                        });
                    }
                    if last_state_emit.elapsed() >= Duration::from_millis(250) {
                        if let Ok(s) = state.lock() {
                            on_state(s.clone());
                        }
                        last_state_emit = Instant::now();
                    }
                }
                frame_index += 1;
            }
            if let Ok(mut slot) = video_slot.lock() {
                if let Some(mut child) = slot.take() {
                    let _ = child.kill();
                    let _ = child.wait();
                }
            }
        });

        let audio_handle = if meta.has_audio {
            let cancel_audio = Arc::clone(&cancel);
            let audio_slot = Arc::clone(&audio_child);
            let queue: Arc<Mutex<VecDeque<f32>>> = Arc::new(Mutex::new(VecDeque::new()));
            let queue_reader = Arc::clone(&queue);
            let path_audio = path;
            let volume = Arc::clone(&self.volume);
            let muted = Arc::clone(&self.muted);

            Some(thread::spawn(move || {
                let host = cpal::default_host();
                let Some(device) = host.default_output_device() else {
                    return;
                };
                let Ok(config) = device.default_output_config() else {
                    return;
                };
                let sample_format = config.sample_format();
                let sample_rate = config.sample_rate().0.max(8000);
                let channels = config.channels() as usize;
                let mut stream_config: cpal::StreamConfig = config.into();
                stream_config.channels = channels as u16;

                let mut command = crate::discovery::new_hidden_command(
                    crate::discovery::resolve_binary("ffmpeg"),
                );
                let child_result = command
                    .arg("-hide_banner")
                    .arg("-loglevel")
                    .arg("error")
                    .arg("-ss")
                    .arg(format!("{:.3}", start_pos))
                    .arg("-i")
                    .arg(&path_audio)
                    .arg("-vn")
                    .arg("-f")
                    .arg("f32le")
                    .arg("-ac")
                    .arg("2")
                    .arg("-ar")
                    .arg(sample_rate.to_string())
                    .arg("pipe:1")
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .spawn();
                let mut child = match child_result {
                    Ok(child) => child,
                    Err(_) => return,
                };
                let Some(mut stdout) = child.stdout.take() else {
                    let _ = child.kill();
                    let _ = child.wait();
                    return;
                };
                if cancel_audio.load(Ordering::SeqCst) {
                    let _ = child.kill();
                    let _ = child.wait();
                    return;
                }
                if let Ok(mut slot) = audio_slot.lock() {
                    *slot = Some(child);
                }

                let queue_writer = Arc::clone(&queue_reader);
                let cancel_reader = Arc::clone(&cancel_audio);
                let audio_wait_slot = Arc::clone(&audio_slot);
                let queue_limit = (sample_rate as usize) * 2; // ~1s stereo buffer with backpressure
                let reader_handle = thread::spawn(move || {
                    let mut chunk = [0u8; 4096];
                    let mut leftover = Vec::<u8>::with_capacity(4);
                    while !cancel_reader.load(Ordering::SeqCst) {
                        loop {
                            if cancel_reader.load(Ordering::SeqCst) {
                                break;
                            }
                            let len = queue_writer.lock().map(|q| q.len()).unwrap_or(0);
                            if len < queue_limit {
                                break;
                            }
                            thread::sleep(Duration::from_millis(5));
                        }
                        if cancel_reader.load(Ordering::SeqCst) {
                            break;
                        }
                        let n = match stdout.read(&mut chunk) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => n,
                        };
                        leftover.extend_from_slice(&chunk[..n]);
                        let full_bytes = (leftover.len() / 4) * 4;
                        if full_bytes > 0 {
                            if let Ok(mut queue) = queue_writer.lock() {
                                for bytes in leftover[..full_bytes].chunks_exact(4) {
                                    queue.push_back(f32::from_le_bytes([
                                        bytes[0], bytes[1], bytes[2], bytes[3],
                                    ]));
                                }
                            }
                            leftover.drain(..full_bytes);
                        }
                    }
                    if let Ok(mut slot) = audio_wait_slot.lock() {
                        if let Some(mut child) = slot.take() {
                            let _ = child.kill();
                            let _ = child.wait();
                        }
                    }
                });

                let queue_output = Arc::clone(&queue_reader);
                let cancel_output = Arc::clone(&cancel_audio);
                let volume_output = Arc::clone(&volume);
                let muted_output = Arc::clone(&muted);
                let error = |_: cpal::StreamError| {};
                let cancel_wait = Arc::clone(&cancel_output);

                let result: Result<cpal::Stream, cpal::BuildStreamError> = match sample_format {
                    cpal::SampleFormat::F32 => device.build_output_stream(
                        &stream_config,
                        move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
                            fill_output(
                                data,
                                channels,
                                &queue_output,
                                &volume_output,
                                &muted_output,
                                &cancel_output,
                            );
                        },
                        error,
                        None,
                    ),
                    cpal::SampleFormat::I16 => device.build_output_stream(
                        &stream_config,
                        move |data: &mut [i16], _: &cpal::OutputCallbackInfo| {
                            let mut floats = vec![0.0f32; data.len()];
                            fill_output(
                                &mut floats,
                                channels,
                                &queue_output,
                                &volume_output,
                                &muted_output,
                                &cancel_output,
                            );
                            for (dst, src) in data.iter_mut().zip(floats) {
                                *dst = (src * 32767.0).clamp(-32768.0, 32767.0) as i16;
                            }
                        },
                        error,
                        None,
                    ),
                    cpal::SampleFormat::U16 => device.build_output_stream(
                        &stream_config,
                        move |data: &mut [u16], _: &cpal::OutputCallbackInfo| {
                            let mut floats = vec![0.0f32; data.len()];
                            fill_output(
                                &mut floats,
                                channels,
                                &queue_output,
                                &volume_output,
                                &muted_output,
                                &cancel_output,
                            );
                            for (dst, src) in data.iter_mut().zip(floats) {
                                *dst = (src * 32767.0 + 32768.0).clamp(0.0, 65535.0) as u16;
                            }
                        },
                        error,
                        None,
                    ),
                    cpal::SampleFormat::I32 => device.build_output_stream(
                        &stream_config,
                        move |data: &mut [i32], _: &cpal::OutputCallbackInfo| {
                            let mut floats = vec![0.0f32; data.len()];
                            fill_output(
                                &mut floats,
                                channels,
                                &queue_output,
                                &volume_output,
                                &muted_output,
                                &cancel_output,
                            );
                            for (dst, src) in data.iter_mut().zip(floats) {
                                *dst = (src * 2147483647.0).clamp(-2147483648.0, 2147483647.0)
                                    as i32;
                            }
                        },
                        error,
                        None,
                    ),
                    cpal::SampleFormat::F64 => device.build_output_stream(
                        &stream_config,
                        move |data: &mut [f64], _: &cpal::OutputCallbackInfo| {
                            let mut floats = vec![0.0f32; data.len()];
                            fill_output(
                                &mut floats,
                                channels,
                                &queue_output,
                                &volume_output,
                                &muted_output,
                                &cancel_output,
                            );
                            for (dst, src) in data.iter_mut().zip(floats) {
                                *dst = src as f64;
                            }
                        },
                        error,
                        None,
                    ),
                    _ => {
                        let _ = reader_handle.join();
                        return;
                    }
                };
                if let Ok(output_stream) = result {
                    if output_stream.play().is_ok() {
                        while !cancel_wait.load(Ordering::SeqCst) {
                            thread::sleep(Duration::from_millis(10));
                        }
                    }
                    drop(output_stream);
                }
                let _ = reader_handle.join();
            }))
        } else {
            None
        };

        self.session = Some(Session {
            cancel,
            video_child,
            audio_child,
            video_handle: Some(video_handle),
            audio_handle,
        });
    }

    fn handle_open(&mut self, path: PathBuf, on_frame: FrameCb, on_state: StateCb) {
        self.stop_active_session();
        self.on_frame = Some(on_frame);
        self.on_state = Some(on_state);
        let meta = probe_clip_metadata(&path);
        self.path = Some(path);
        self.meta = Some(meta);
        if let Ok(mut state) = self.state.lock() {
            *state = PlayerState {
                playing: true,
                position_secs: 0.0,
                duration_secs: meta.duration,
                ended: false,
                error: None,
            };
        }
        self.emit_state();
        self.start_session(0.0);
    }

    fn handle_toggle_play_pause(&mut self) {
        let snapshot = self
            .state
            .lock()
            .map(|s| s.clone())
            .unwrap_or(PlayerState {
                playing: false,
                position_secs: 0.0,
                duration_secs: 0.0,
                ended: false,
                error: None,
            });
        if snapshot.playing {
            self.stop_active_session();
            if let Ok(mut state) = self.state.lock() {
                state.playing = false;
            }
            self.emit_state();
            return;
        }
        if self.path.is_none() {
            return;
        }
        let mut position = snapshot.position_secs;
        if snapshot.ended || (position >= snapshot.duration_secs && snapshot.duration_secs > 0.0) {
            position = 0.0;
        }
        if let Ok(mut state) = self.state.lock() {
            state.playing = true;
            state.position_secs = position;
            state.ended = false;
        }
        self.emit_state();
        self.start_session(position);
    }

    fn handle_seek(&mut self, seconds: f32) {
        let duration = self
            .state
            .lock()
            .map(|s| s.duration_secs)
            .unwrap_or(0.0);
        let position = if seconds.is_finite() {
            seconds.clamp(0.0, duration.max(0.0))
        } else {
            0.0
        };
        let was_playing = if let Ok(mut state) = self.state.lock() {
            state.position_secs = position;
            state.ended = false;
            state.playing
        } else {
            false
        };
        self.emit_state();
        if self.path.is_some() && was_playing {
            self.start_session(position);
        }
    }

    fn handle_stop(&mut self) {
        self.stop_active_session();
        if let Ok(mut state) = self.state.lock() {
            state.playing = false;
            state.ended = false;
        }
    }
}

pub struct ClipPlayer {
    tx: Mutex<Option<Sender<PlayerCommand>>>,
    worker: Mutex<Option<JoinHandle<()>>>,
    volume: Arc<AtomicU32>,
    muted: Arc<AtomicBool>,
}

impl Default for ClipPlayer {
    fn default() -> Self {
        Self::new()
    }
}

impl ClipPlayer {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel::<PlayerCommand>();
        let volume = Arc::new(AtomicU32::new(1.0f32.to_bits()));
        let muted = Arc::new(AtomicBool::new(false));

        let worker_volume = Arc::clone(&volume);
        let worker_muted = Arc::clone(&muted);
        let worker = thread::spawn(move || {
            let mut runtime = PlayerRuntime {
                state: Arc::new(Mutex::new(PlayerState {
                    playing: false,
                    position_secs: 0.0,
                    duration_secs: 0.0,
                    ended: false,
                    error: None,
                })),
                session: None,
                path: None,
                meta: None,
                on_frame: None,
                on_state: None,
                volume: worker_volume,
                muted: worker_muted,
            };

            let mut pending: Option<PlayerCommand> = None;
            loop {
                let cmd = match pending.take() {
                    Some(cmd) => cmd,
                    None => match rx.recv() {
                        Ok(cmd) => cmd,
                        Err(_) => break,
                    },
                };

                match cmd {
                    PlayerCommand::Open {
                        path,
                        on_frame,
                        on_state,
                    } => runtime.handle_open(path, on_frame, on_state),
                    PlayerCommand::TogglePlayPause => runtime.handle_toggle_play_pause(),
                    PlayerCommand::Seek(mut target_secs) => {
                        // Silence active session immediately so old frames/timestamps don't fight slider drag.
                        if let Some(session) = runtime.session.as_ref() {
                            session.cancel.store(true, Ordering::SeqCst);
                        }
                        // Coalesce rapid M3Slider drag events (100ms debounce) to avoid ffmpeg storms.
                        loop {
                            match rx.recv_timeout(Duration::from_millis(100)) {
                                Ok(PlayerCommand::Seek(newer)) => {
                                    target_secs = newer;
                                }
                                Ok(other) => {
                                    pending = Some(other);
                                    break;
                                }
                                Err(RecvTimeoutError::Timeout) => break,
                                Err(RecvTimeoutError::Disconnected) => {
                                    runtime.handle_stop();
                                    return;
                                }
                            }
                        }
                        if !matches!(
                            pending,
                            Some(PlayerCommand::Stop | PlayerCommand::Shutdown | PlayerCommand::Open { .. })
                        ) {
                            runtime.handle_seek(target_secs);
                        }
                    }
                    PlayerCommand::Stop => runtime.handle_stop(),
                    PlayerCommand::Shutdown => {
                        runtime.handle_stop();
                        break;
                    }
                }
            }
            runtime.handle_stop();
        });

        Self {
            tx: Mutex::new(Some(tx)),
            worker: Mutex::new(Some(worker)),
            volume,
            muted,
        }
    }

    fn send(&self, cmd: PlayerCommand) {
        if let Ok(guard) = self.tx.lock() {
            if let Some(tx) = guard.as_ref() {
                let _ = tx.send(cmd);
            }
        }
    }

    pub fn open<F, S>(&self, path: PathBuf, on_frame: F, on_state: S)
    where
        F: Fn(PlayerFrame) + Send + Sync + 'static,
        S: Fn(PlayerState) + Send + Sync + 'static,
    {
        self.send(PlayerCommand::Open {
            path,
            on_frame: Arc::new(on_frame),
            on_state: Arc::new(on_state),
        });
    }

    pub fn toggle_play_pause(&self) {
        self.send(PlayerCommand::TogglePlayPause);
    }

    pub fn seek(&self, seconds: f32) {
        self.send(PlayerCommand::Seek(seconds));
    }

    pub fn set_volume(&self, volume: f32) {
        let volume = if volume.is_finite() {
            volume.clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.volume.store(volume.to_bits(), Ordering::SeqCst);
    }

    pub fn set_muted(&self, muted: bool) {
        self.muted.store(muted, Ordering::SeqCst);
    }

    pub fn toggle_mute(&self) -> bool {
        let muted = !self.muted.load(Ordering::SeqCst);
        self.muted.store(muted, Ordering::SeqCst);
        muted
    }

    pub fn stop(&self) {
        self.send(PlayerCommand::Stop);
    }
}

impl Drop for ClipPlayer {
    fn drop(&mut self) {
        self.send(PlayerCommand::Shutdown);
        if let Ok(mut guard) = self.tx.lock() {
            guard.take();
        }
        if let Ok(mut guard) = self.worker.lock() {
            if let Some(handle) = guard.take() {
                let _ = handle.join();
            }
        }
    }
}

fn fill_output(
    data: &mut [f32],
    channels: usize,
    queue: &Arc<Mutex<VecDeque<f32>>>,
    volume: &Arc<AtomicU32>,
    muted: &Arc<AtomicBool>,
    cancel: &Arc<AtomicBool>,
) {
    if cancel.load(Ordering::SeqCst) {
        data.fill(0.0);
        return;
    }
    let gain = if muted.load(Ordering::SeqCst) {
        0.0
    } else {
        f32::from_bits(volume.load(Ordering::SeqCst))
    };
    let channels = channels.max(1);
    let mut queue = queue.lock().unwrap_or_else(|e| e.into_inner());
    for frame in data.chunks_exact_mut(channels) {
        let left = queue.pop_front().unwrap_or(0.0);
        let right = queue.pop_front().unwrap_or(left);
        for (channel, output) in frame.iter_mut().enumerate() {
            let sample = if channels == 1 {
                (left + right) * 0.5
            } else if channel % 2 == 0 {
                left
            } else {
                right
            };
            *output = sample * gain;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_size_1080p() {
        assert_eq!(compute_preview_size(1920, 1080, 960), (960, 540));
    }

    #[test]
    fn preview_size_odd_and_small() {
        assert_eq!(compute_preview_size(100, 51, 960), (100, 50));
        assert_eq!(compute_preview_size(640, 480, 320), (320, 240));
    }

    #[test]
    fn preview_size_zero_and_below_max() {
        assert_eq!(compute_preview_size(0, 0, 960), (640, 360));
        assert_eq!(compute_preview_size(640, 480, 960), (640, 480));
    }

    #[test]
    fn time_format_cases() {
        assert_eq!(format_time_mmss(0.0), "00:00");
        assert_eq!(format_time_mmss(65.4), "01:05");
        assert_eq!(format_time_mmss(-1.0), "00:00");
        assert_eq!(format_time_mmss(f32::NAN), "00:00");
    }

    #[test]
    fn clip_player_controls_do_not_panic_or_block() {
        let player = ClipPlayer::new();
        let start = Instant::now();
        player.set_volume(2.0);
        player.set_volume(-1.0);
        player.set_muted(true);
        let _ = player.toggle_mute();
        for i in 0..20 {
            player.seek(i as f32);
        }
        player.toggle_play_pause();
        player.stop();
        assert!(
            start.elapsed() < Duration::from_millis(50),
            "UI-facing player methods must never block"
        );
        drop(player);
    }

    #[test]
    fn clip_player_toggle_mute_round_trip() {
        let player = ClipPlayer::new();
        assert!(player.toggle_mute());
        assert!(!player.toggle_mute());
    }
}
