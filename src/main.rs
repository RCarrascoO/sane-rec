#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::sync::Arc;

use clap::{Parser, Subcommand, ValueEnum};
use sane_rec::{Config, EngineStatus, ReplayEngine, ipc};

slint::include_modules!();

#[derive(Parser, Debug)]
#[command(
    name = "sane-rec",
    author = "RCarrascoO",
    version,
    about = "Material Design 3 Instant Replay & Screen Recorder for Linux with CPU-first architecture"
)]
pub struct Cli {
    /// Inicia oculto en la bandeja del sistema (búfer apagado hasta activarlo)
    #[arg(long)]
    pub start_hidden: bool,
    #[command(subcommand)]
    pub command: Option<Commands>,
}

#[derive(Subcommand, Debug, Clone, PartialEq, Eq)]
pub enum Commands {
    /// Inicia el daemon headless en segundo plano escuchando el socket IPC
    Daemon,
    /// Guarda un replay instantáneo del búfer en memoria (para atajo de teclado en niri)
    Save,
    /// Controla la grabación continua (toggle, start, stop)
    Record {
        #[arg(default_value = "toggle")]
        action: RecordAction,
    },
    /// Consulta y muestra el estado actual del grabador y buffer de repetición
    Status,
    /// Detiene el daemon en ejecución
    Stop,
    /// Comprueba y actualiza sane-rec a la versión más reciente publicada en GitHub Releases
    Update,
}

#[derive(ValueEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordAction {
    Toggle,
    Start,
    Stop,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(target_os = "windows")]
    if std::env::args().len() > 1 {
        #[link(name = "kernel32")]
        extern "system" {
            fn AttachConsole(dwProcessId: u32) -> i32;
        }
        unsafe {
            let _ = AttachConsole(0xFFFFFFFF); // ATTACH_PARENT_PROCESS
        }
    }

    // Instalar manejador global de pánicos y fallos críticos
    sane_rec::crash_handler::install_panic_hook();
    // Limpiar binario antiguo (.exe.old) si venimos de una auto-actualización en Windows
    sane_rec::cleanup_old_executable();

    let cli = Cli::parse();

    match cli.command {
        None => {
            if cli.start_hidden {
                if ipc::send_command_sync("status").is_ok() {
                    return Ok(());
                }
                run_gui(true)?;
            } else {
                // Si ya hay una GUI viva (p. ej. oculta en la bandeja), traerla de vuelta
                if ipc::send_command_sync("show").is_ok_and(|r| r.is_ok()) {
                    return Ok(());
                }
                // Modo GUI interactivo con Slint
                run_gui(false)?;
            }
        }
        Some(Commands::Daemon) => {
            // Daemon headless en segundo plano
            run_daemon()?;
        }
        Some(Commands::Save) => {
            match ipc::send_command_sync("save") {
                Ok(resp) => {
                    if resp.is_ok() {
                        println!(
                            "{}",
                            resp.message
                                .unwrap_or_else(|| "Replay guardado exitosamente".into())
                        );
                    } else {
                        eprintln!(
                            "Error: {}",
                            resp.message
                                .unwrap_or_else(|| "Fallo al guardar replay".into())
                        );
                        std::process::exit(1);
                    }
                }
                Err(e) => {
                    eprintln!("Error conectando con el daemon sane-rec: {}", e);
                    eprintln!(
                        "Asegúrate de que el daemon esté activo ejecutando 'sane-rec daemon' o abriendo la app."
                    );
                    std::process::exit(1);
                }
            }
        }
        Some(Commands::Record { action }) => {
            let action_str = match action {
                RecordAction::Toggle => "record_toggle",
                RecordAction::Start => "record_start",
                RecordAction::Stop => "record_stop",
            };
            match ipc::send_command_sync(action_str) {
                Ok(resp) => {
                    if resp.is_ok() {
                        println!(
                            "{}",
                            resp.message
                                .unwrap_or_else(|| "Operación completada".into())
                        );
                    } else {
                        eprintln!(
                            "Error: {}",
                            resp.message
                                .unwrap_or_else(|| "Error en grabación".into())
                        );
                        std::process::exit(1);
                    }
                }
                Err(e) => {
                    eprintln!("Error conectando con el daemon sane-rec: {}", e);
                    std::process::exit(1);
                }
            }
        }
        Some(Commands::Status) => {
            match ipc::send_command_sync("status") {
                Ok(resp) => {
                    if resp.is_ok() {
                        if let Some(data) = resp.data {
                            if let Ok(status) = serde_json::from_value::<EngineStatus>(data) {
                                println!("sane-rec daemon status:");
                                println!(
                                    "  Búfer de repetición: {}",
                                    if status.is_running {
                                        format!(
                                            "Activo ({}s / {}s)",
                                            status.current_buffer_secs, status.duration_secs
                                        )
                                    } else {
                                        "Detenido".to_string()
                                    }
                                );
                                println!("  Uso de RAM búfer:    ~{:.1} MB", status.ram_usage_mb);
                                println!(
                                    "  Grabación continua:  {}",
                                    if status.is_recording {
                                        "Grabando..."
                                    } else {
                                        "Inactiva"
                                    }
                                );
                                println!("  Perfil de encoder:   {}", status.active_profile);
                                println!("  Directorio salida:   {}", status.output_dir.display());
                            } else {
                                println!("{}", resp.message.unwrap_or_default());
                            }
                        } else {
                            println!("{}", resp.message.unwrap_or_default());
                        }
                    } else {
                        eprintln!("Error del daemon: {}", resp.message.unwrap_or_default());
                    }
                }
                Err(_) => {
                    println!(
                        "○ sane-rec daemon no se está ejecutando (socket {} no activo)",
                        ipc::socket_path().display()
                    );
                }
            }
        }
        Some(Commands::Stop) => {
            match ipc::send_command_sync("stop") {
                Ok(resp) => {
                    println!(
                        "{}",
                        resp.message.unwrap_or_else(|| "Daemon detenido".into())
                    );
                }
                Err(_) => {
                    println!("sane-rec daemon no se encuentra en ejecución.");
                }
            }
        }
        Some(Commands::Update) => {
            println!("🔍 Comprobando actualizaciones de sane-rec en GitHub Releases...");
            match sane_rec::updater::perform_update() {
                Ok(version) => {
                    println!("✨ sane-rec se ha actualizado correctamente a la versión {}.", version);
                }
                Err(e) => {
                    eprintln!("❌ No se pudo actualizar: {}", e);
                    std::process::exit(1);
                }
            }
        }
    }

    Ok(())
}

/// Ejecuta el daemon headless de sane-rec con Tokio y escucha de sockets Unix IPC.
fn run_daemon() -> Result<(), Box<dyn std::error::Error>> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;

    rt.block_on(async {
        let mut config = Config::load().unwrap_or_default();

        let out_str = config.storage.output_dir.to_string_lossy().to_string();
        if out_str.starts_with("/mnt/Files") && !std::path::Path::new("/mnt/Files").exists() {
            config.storage.output_dir = sane_rec::config::default_output_dir();
            let _ = config.save();
        }

        let detected_outputs = sane_rec::get_connected_outputs();
        if !detected_outputs.is_empty() {
            let target = config.video.target.trim();
            let is_generic = target.is_empty() || target == "portal" || target == "desktop";
            let is_custom_geom_or_window = target.starts_with("area:")
                || target.starts_with("geom:")
                || target.starts_with("window:")
                || target.starts_with("title=")
                || (target.contains(',') && target.contains('x'));
            let matches_existing = detected_outputs.iter().any(|o| o.name == target);

            if is_generic || (!is_custom_geom_or_window && !matches_existing) {
                if let Some(primary) = detected_outputs.iter().find(|o| o.is_current).or_else(|| detected_outputs.first()) {
                    config.video.target = primary.name.clone();
                    config.video.scale = "none".to_string();
                    let _ = config.save();
                }
            }
        }

        let engine = Arc::new(ReplayEngine::new(config.clone())?);

        // Inicia el búfer de repetición inmediatamente
        if let Err(e) = engine.start_replay() {
            eprintln!(
                "Aviso: no se pudo iniciar el búfer de repetición automáticamente: {}",
                e
            );
        } else {
            println!(
                "🎬 Búfer de repetición activo ({}s rodantes en RAM)",
                engine.config().replay.duration_secs
            );
        }

        let (tx, mut rx) = tokio::sync::mpsc::channel::<ipc::IpcCommand>(32);

        let _ = sane_rec::update_niri_shortcuts(
            &config.shortcuts.save_replay,
            &config.shortcuts.toggle_record,
        );
        sane_rec::ipc::reload_windows_hotkeys(
            &config.shortcuts.save_replay,
            &config.shortcuts.toggle_record,
        );

        // Escuchar atajos globales (Windows GetAsyncKeyState/RegisterHotKey y Linux /dev/input/event*)
        sane_rec::ipc::spawn_global_hotkeys_listener();

        // Tarea del listener IPC
        let _listener_task = tokio::spawn(async move {
            if let Err(e) = ipc::start_listener(tx).await {
                eprintln!("Error en listener IPC: {}", e);
            }
        });

        println!(
            "● sane-rec daemon iniciado escuchando en {}",
            ipc::socket_path().display()
        );

        let engine_loop = engine.clone();
        #[cfg(unix)]
        let mut sigterm = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;

        loop {
            tokio::select! {
                cmd_opt = rx.recv() => {
                    match cmd_opt {
                        Some(cmd) => {
                            let should_stop = dispatch_ipc_command(&engine_loop, cmd).await;
                            if should_stop {
                                println!("Detención solicitada vía IPC. Cerrando daemon...");
                                break;
                            }
                        }
                        None => {
                            eprintln!("El listener IPC se cerró o falló al enlazar el puerto/socket. Terminando daemon.");
                            let _ = engine_loop.stop_replay();
                            let _ = engine_loop.stop_continuous_recording();
                            break;
                        }
                    }
                }
                _ = tokio::signal::ctrl_c() => {
                    println!("\nSeñal SIGINT recibida, cerrando sane-rec daemon...");
                    let _ = engine_loop.stop_replay();
                    let _ = engine_loop.stop_continuous_recording();
                    break;
                }
                _ = async {
                    #[cfg(unix)]
                    {
                        sigterm.recv().await
                    }
                    #[cfg(not(unix))]
                    {
                        std::future::pending::<Option<()>>().await
                    }
                } => {
                    println!("\nSeñal SIGTERM recibida, cerrando sane-rec daemon...");
                    let _ = engine_loop.stop_replay();
                    let _ = engine_loop.stop_continuous_recording();
                    break;
                }
            }
        }

        #[cfg(target_os = "linux")]
        {
            let _ = std::fs::remove_file(ipc::socket_path());
        }
        Ok::<(), Box<dyn std::error::Error>>(())
    })
}

fn build_ipc_clips_list(output_dir: &std::path::Path, limit: usize) -> Vec<serde_json::Value> {
    let raw = sane_rec::get_recent_clips(output_dir);
    let mut base_by_stem: std::collections::HashMap<String, (PathBuf, u64)> =
        std::collections::HashMap::new();
    let mut discord_by_base: std::collections::HashMap<String, (PathBuf, u64)> =
        std::collections::HashMap::new();

    struct Entry {
        filename: String,
        stem: String,
        path: PathBuf,
        size_bytes: u64,
        modified_unix: u64,
    }

    let mut entries = Vec::with_capacity(raw.len());
    for c in raw {
        let Some(stem) = c.path.file_stem().and_then(|s| s.to_str()).map(String::from) else {
            continue;
        };
        let meta = std::fs::metadata(&c.path).ok();
        let size_bytes = meta.as_ref().map(|m| m.len()).unwrap_or(0);
        let modified_unix = c
            .modified
            .or_else(|| meta.and_then(|m| m.modified().ok()))
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        if let Some(base_stem) = stem.strip_suffix("_discord") {
            discord_by_base.insert(base_stem.to_string(), (c.path.clone(), size_bytes));
        } else {
            base_by_stem.insert(stem.clone(), (c.path.clone(), size_bytes));
        }
        entries.push(Entry {
            filename: c.name,
            stem,
            path: c.path,
            size_bytes,
            modified_unix,
        });
    }

    let mut items = Vec::with_capacity(entries.len());
    for e in entries {
        let is_discord = e.stem.ends_with("_discord");
        let path_str = e.path.to_string_lossy().into_owned();
        let (discord_path, discord_size_bytes, pair_path, pair_size_bytes) = if is_discord {
            let base_stem = e.stem.strip_suffix("_discord").unwrap_or(&e.stem);
            let orig = base_by_stem.get(base_stem);
            (
                Some(path_str.clone()),
                Some(e.size_bytes),
                orig.map(|(p, _)| p.to_string_lossy().into_owned()),
                orig.map(|(_, sz)| *sz),
            )
        } else {
            let twin = discord_by_base.get(&e.stem);
            let twin_path = twin.map(|(p, _)| p.to_string_lossy().into_owned());
            let twin_size = twin.map(|(_, sz)| *sz);
            (twin_path.clone(), twin_size, twin_path, twin_size)
        };
        items.push((
            e.modified_unix,
            e.filename.clone(),
            serde_json::json!({
                "filename": e.filename,
                "path": path_str,
                "discord_path": discord_path,
                "size_bytes": e.size_bytes,
                "discord_size_bytes": discord_size_bytes,
                "modified_unix": e.modified_unix,
                "is_discord": is_discord,
                "pair_path": pair_path,
                "pair_size_bytes": pair_size_bytes,
            }),
        ));
    }

    items.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    items.into_iter().take(limit.clamp(1, 160)).map(|(_, _, v)| v).collect()
}

fn delete_clip_in_dir(output_dir: &std::path::Path, raw_path: &str) -> Result<(), String> {
    let base_canon = std::fs::canonicalize(output_dir)
        .map_err(|e| format!("Carpeta de clips no disponible: {e}"))?;
    let target_canon = std::fs::canonicalize(raw_path.trim())
        .map_err(|e| format!("Clip no encontrado: {e}"))?;
    if !target_canon.starts_with(&base_canon) || !target_canon.is_file() {
        return Err("Ruta de clip fuera de la carpeta de sane-rec".to_string());
    }
    sane_rec::delete_clip(&target_canon).map_err(|e| format!("No se pudo eliminar el clip: {e}"))
}

/// Procesa las acciones IPC recibidas y envía la respuesta adecuada.
/// Retorna `true` si el comando solicitó detener el daemon.
async fn dispatch_ipc_command(engine: &Arc<ReplayEngine>, cmd: ipc::IpcCommand) -> bool {
    let action = cmd.action.clone();
    let mut should_exit = false;

    match action.as_str() {
        "save" => {
            static LAST_IPC_SAVE_MS: std::sync::atomic::AtomicU64 =
                std::sync::atomic::AtomicU64::new(0);
            static IPC_CLOCK: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
            let now_ms = IPC_CLOCK.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64;
            let prev_ms = LAST_IPC_SAVE_MS.load(std::sync::atomic::Ordering::SeqCst);
            if prev_ms != 0 && now_ms.saturating_sub(prev_ms) < 400 {
                cmd.ok("Replay ya en proceso de guardado");
                return false;
            }
            LAST_IPC_SAVE_MS.store(now_ms, std::sync::atomic::Ordering::SeqCst);

            let eng = engine.clone();
            tokio::task::spawn_blocking(move || {
                match eng.save_clip() {
                    Ok(path) => {
                        cmd.ok_with_data(
                            format!("Replay guardado en {}", path.display()),
                            serde_json::json!({ "path": path.to_string_lossy() }),
                        );
                    }
                    Err(e) => cmd.error(format!("Error guardando replay: {}", e)),
                }
            });
        }
        "status" => {
            let status = engine.get_status();
            if let Ok(val) = serde_json::to_value(&status) {
                cmd.ok_with_data("Current status", val);
            } else {
                cmd.error("Failed to serialize engine status");
            }
        }
        action if action == "list_clips" || action.starts_with("list_clips:") => {
            let limit = action
                .strip_prefix("list_clips:")
                .and_then(|s| s.trim().parse::<usize>().ok())
                .unwrap_or(96)
                .clamp(1, 160);
            let output_dir = engine.config().storage.output_dir;
            let clips = build_ipc_clips_list(&output_dir, limit);
            cmd.ok_with_data(
                "Clips listados",
                serde_json::json!({
                    "output_dir": output_dir.to_string_lossy(),
                    "clips": clips,
                }),
            );
        }
        action if action.starts_with("delete_clip:") => {
            let raw_path = action.trim_start_matches("delete_clip:");
            let output_dir = engine.config().storage.output_dir;
            match delete_clip_in_dir(&output_dir, raw_path) {
                Ok(()) => cmd.ok("Clip eliminado"),
                Err(e) => cmd.error(e),
            }
        }
        "record" | "record_toggle" => {
            static LAST_IPC_RECORD_MS: std::sync::atomic::AtomicU64 =
                std::sync::atomic::AtomicU64::new(0);
            static IPC_CLOCK: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
            let now_ms = IPC_CLOCK.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64;
            let prev_ms = LAST_IPC_RECORD_MS.load(std::sync::atomic::Ordering::SeqCst);
            if prev_ms != 0 && now_ms.saturating_sub(prev_ms) < 1200 {
                let is_rec = engine.is_recording();
                cmd.ok(if is_rec {
                    "Grabación continua iniciada"
                } else {
                    "Grabación continua detenida"
                });
                return false;
            }
            let result = engine.toggle_continuous_recording();
            let finished_ms = IPC_CLOCK.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64;
            LAST_IPC_RECORD_MS.store(finished_ms, std::sync::atomic::Ordering::SeqCst);
            match result {
                Ok(recording) => {
                    cmd.ok(if recording {
                        "Grabación continua iniciada"
                    } else {
                        "Grabación continua detenida"
                    });
                }
                Err(e) => cmd.error(format!("Error en grabación: {}", e)),
            }
        }
        "record_start" => match engine.start_continuous_recording() {
            Ok(path) => cmd.ok(format!("Grabación iniciada en {}", path.display())),
            Err(e) => cmd.error(format!("Error iniciando grabación: {}", e)),
        },
        "record_stop" => match engine.stop_continuous_recording() {
            Ok(path) => cmd.ok(format!("Grabación guardada en {}", path.display())),
            Err(e) => cmd.error(format!("Error deteniendo grabación: {}", e)),
        },
        "toggle_replay" => {
            static LAST_IPC_REPLAY_MS: std::sync::atomic::AtomicU64 =
                std::sync::atomic::AtomicU64::new(0);
            static IPC_CLOCK: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
            let now_ms = IPC_CLOCK.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64;
            let prev_ms = LAST_IPC_REPLAY_MS.load(std::sync::atomic::Ordering::SeqCst);
            if prev_ms != 0 && now_ms.saturating_sub(prev_ms) < 1200 {
                let is_run = engine.is_running();
                cmd.ok(if is_run {
                    "Búfer de replay iniciado"
                } else {
                    "Búfer de replay detenido"
                });
                return false;
            }
            let result = engine.toggle_replay();
            let finished_ms = IPC_CLOCK.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64;
            LAST_IPC_REPLAY_MS.store(finished_ms, std::sync::atomic::Ordering::SeqCst);
            match result {
                Ok(running) => {
                    cmd.ok(if running {
                        "Búfer de replay iniciado"
                    } else {
                        "Búfer de replay detenido"
                    });
                }
                Err(e) => cmd.error(format!("Error en búfer: {}", e)),
            }
        }
        "start_replay" => match engine.start_replay() {
            Ok(()) => cmd.ok("Búfer de replay iniciado"),
            Err(e) => cmd.error(format!("Error iniciando búfer: {}", e)),
        },
        "stop_replay" => match engine.stop_replay() {
            Ok(()) => cmd.ok("Búfer de replay detenido"),
            Err(e) => cmd.error(format!("Error deteniendo búfer: {}", e)),
        },
        "stop" => {
            let _ = engine.stop_replay();
            let _ = engine.stop_continuous_recording();
            cmd.ok("sane-rec daemon detenido exitosamente");
            should_exit = true;
        }
        "reload_config" => {
            match Config::load() {
                Ok(cfg) => {
                    let was_running = engine.is_running();
                    let prev_cfg = engine.config();
                    let capture_params_changed = prev_cfg.video != cfg.video
                        || prev_cfg.profile != cfg.profile
                        || prev_cfg.audio.capture_desktop != cfg.audio.capture_desktop
                        || prev_cfg.audio.capture_mic != cfg.audio.capture_mic
                        || prev_cfg.audio.codec != cfg.audio.codec;

                    let _ = sane_rec::update_niri_shortcuts(
                        &cfg.shortcuts.save_replay,
                        &cfg.shortcuts.toggle_record,
                    );
                    sane_rec::ipc::reload_windows_hotkeys(
                        &cfg.shortcuts.save_replay,
                        &cfg.shortcuts.toggle_record,
                    );

                    engine.set_volume_system(cfg.audio.volume_system);
                    engine.set_volume_mic(cfg.audio.volume_mic);
                    engine.update_config(cfg);

                    if was_running && capture_params_changed {
                        let _ = engine.stop_replay();
                        let _ = engine.start_replay();
                    }

                    cmd.ok("Configuración recargada exitosamente");
                }
                Err(e) => {
                    cmd.error(format!("Error al leer archivo de configuración: {}", e));
                }
            }
        }
        action if action.starts_with("set_profile:") => {
            let prof = action.trim_start_matches("set_profile:").trim();
            let mut cfg = engine.config();
            cfg.profile.active_profile = prof.to_string();
            cfg.profile.selected_hardware_profile = None;
            if let Some(codec) = default_codec_for_profile(prof) {
                cfg.video.codec = codec.to_string();
            }
            let _ = cfg.save();
            engine.update_config(cfg);
            cmd.ok(format!("Perfil cambiado a {}", prof));
        }
        action if action.starts_with("set_quality_tier:") => {
            let tier = action.trim_start_matches("set_quality_tier:").trim();
            let parsed_tier = match tier.parse::<sane_rec::config::QualityTier>() {
                Ok(t) => t,
                Err(_) => {
                    cmd.error("Nivel de calidad inválido");
                    return should_exit;
                }
            };
            let mut cfg = engine.config();
            cfg.profile.quality_tier = parsed_tier;
            let was_running = engine.is_running();
            if let Err(e) = cfg.save() {
                cmd.error(format!("Error guardando nivel de calidad: {}", e));
                return should_exit;
            }
            engine.update_config(cfg);
            if was_running {
                let _ = engine.stop_replay();
                let _ = engine.start_replay();
            }
            cmd.ok(format!("Nivel de calidad cambiado a {}", tier));
        }
        action if action.starts_with("set_output_dir:") => {
            let dir_str = action.trim_start_matches("set_output_dir:").trim();
            if dir_str.is_empty() {
                cmd.error("Carpeta de salida inválida");
                return should_exit;
            }
            let dir = PathBuf::from(dir_str);
            let _ = std::fs::create_dir_all(&dir);
            let mut cfg = engine.config();
            cfg.storage.output_dir = dir;
            let _ = cfg.save();
            engine.update_config(cfg);
            cmd.ok(format!("Carpeta de salida actualizada a {}", dir_str));
        }
        action if action.starts_with("set_duration:") => {
            let dur_str = action.trim_start_matches("set_duration:").trim();
            if let Ok(dur) = dur_str.parse::<u32>() {
                if dur == 0 {
                    cmd.error("Duración inválida");
                    return should_exit;
                }
                engine.update_duration(dur);
                cmd.ok(format!("Duración del búfer actualizada a {}s", dur));
            } else {
                cmd.error("Duración inválida");
            }
        }
        action if action.starts_with("set_fps:") => {
            let fps_str = action.trim_start_matches("set_fps:").trim();
            if let Ok(fps) = fps_str.parse::<u32>() {
                if fps == 0 {
                    cmd.error("Tasa de FPS inválida");
                    return should_exit;
                }
                let was_running = engine.is_running();
                let mut cfg = engine.config();
                cfg.video.fps = fps;
                let _ = cfg.save();
                engine.update_config(cfg);
                if was_running {
                    let _ = engine.stop_replay();
                    let _ = engine.start_replay();
                }
                cmd.ok(format!("Tasa de refresco fijada a {} FPS", fps));
            } else {
                cmd.error("Tasa de FPS inválida");
            }
        }
        action if action.starts_with("set_max_memory:") => {
            let ram_str = action.trim_start_matches("set_max_memory:").trim();
            if let Ok(ram) = ram_str.parse::<u32>() {
                if ram == 0 {
                    cmd.error("Límite de RAM inválido");
                    return should_exit;
                }
                engine.update_max_memory(ram);
                cmd.ok(format!("Límite de memoria RAM actualizado a {} MB", ram));
            } else {
                cmd.error("Límite de RAM inválido");
            }
        }
        action if action.starts_with("set_volume_system:") => {
            let volume_str = action.trim_start_matches("set_volume_system:").trim();
            match volume_str.parse::<f32>() {
                Ok(volume) => {
                    if !volume.is_finite() || !(0.0..=1.0).contains(&volume) {
                        cmd.error("Volumen del sistema inválido");
                        return should_exit;
                    }
                    engine.set_volume_system(volume);
                    let mut cfg = engine.config();
                    cfg.audio.volume_system = volume;
                    let _ = cfg.save();
                    cmd.ok("Volumen del sistema actualizado");
                }
                Err(_) => cmd.error("Volumen del sistema inválido"),
            }
        }
        action if action.starts_with("set_volume_mic:") => {
            let volume_str = action.trim_start_matches("set_volume_mic:").trim();
            match volume_str.parse::<f32>() {
                Ok(volume) => {
                    if !volume.is_finite() || !(0.0..=1.0).contains(&volume) {
                        cmd.error("Volumen del micrófono inválido");
                        return should_exit;
                    }
                    engine.set_volume_mic(volume);
                    let mut cfg = engine.config();
                    cfg.audio.volume_mic = volume;
                    let _ = cfg.save();
                    cmd.ok("Volumen del micrófono actualizado");
                }
                Err(_) => cmd.error("Volumen del micrófono inválido"),
            }
        }
        action if action.starts_with("set_capture_desktop:") => {
            let val_str = action.trim_start_matches("set_capture_desktop:").trim();
            let enabled = match val_str.to_lowercase().as_str() {
                "true" | "1" | "on" => true,
                "false" | "0" | "off" => false,
                _ => {
                    cmd.error("Valor inválido para capture_desktop");
                    return should_exit;
                }
            };
            let was_running = engine.is_running();
            let mut cfg = engine.config();
            let prev = cfg.audio.capture_desktop;
            let changed = prev != enabled;
            cfg.audio.capture_desktop = enabled;
            let _ = cfg.save();
            engine.update_config(cfg);
            if was_running && changed {
                let _ = engine.stop_replay();
                let _ = engine.start_replay();
            }
            cmd.ok(format!("Capture desktop actualizado a {}", enabled));
        }
        action if action.starts_with("set_capture_mic:") => {
            let val_str = action.trim_start_matches("set_capture_mic:").trim();
            let enabled = match val_str.to_lowercase().as_str() {
                "true" | "1" | "on" => true,
                "false" | "0" | "off" => false,
                _ => {
                    cmd.error("Valor inválido para capture_mic");
                    return should_exit;
                }
            };
            let was_running = engine.is_running();
            let mut cfg = engine.config();
            let prev = cfg.audio.capture_mic;
            let changed = prev != enabled;
            cfg.audio.capture_mic = enabled;
            let _ = cfg.save();
            engine.update_config(cfg);
            if was_running && changed {
                let _ = engine.stop_replay();
                let _ = engine.start_replay();
            }
            cmd.ok(format!("Capture mic actualizado a {}", enabled));
        }
        other => {
            cmd.error(format!("Acción desconocida: {}", other));
        }
    }

    should_exit
}

/// Notifica al daemon en segundo plano que recargue la configuración en un hilo desacoplado
/// para nunca bloquear el hilo de interfaz gráfica (UI Slint).
fn notify_daemon_reload_async(daemon_flag: &Arc<std::sync::atomic::AtomicBool>) {
    if daemon_flag.load(std::sync::atomic::Ordering::SeqCst) {
        std::thread::spawn(|| {
            let _ = ipc::send_command_sync("reload_config");
        });
    }
}

/// Códec por defecto asociado a un perfil de codificación.
fn default_codec_for_profile(profile: &str) -> Option<&'static str> {
    match profile {
        "sane-safe" | "sanesafe" | "cpu" | "x264" => Some("libx264"),
        "amd-vaapi" | "amd-hardware" | "amdhardware" | "amd" | "vaapi" => {
            #[cfg(target_os = "windows")]
            {
                Some("h264_amf")
            }
            #[cfg(not(target_os = "windows"))]
            {
                Some("h264_vaapi")
            }
        }
        "nvidia-nvenc" | "nvidia-hardware" | "nvidiahardware" | "nvidia" | "nvenc" => {
            Some("h264_nvenc")
        }
        "intel-qsv" | "intel-hardware" | "intelhardware" | "intel" | "qsv" => Some("h264_qsv"),
        _ => None,
    }
}

fn open_clip_external(target: &std::path::Path) {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        let path_arg = target.to_string_lossy().to_string();
        let _ = std::process::Command::new("cmd")
            .args(["/C", "start", "", &path_arg])
            .creation_flags(0x08000000)
            .spawn();
    }

    #[cfg(not(target_os = "windows"))]
    {
        if std::process::Command::new("mpv").arg(target).spawn().is_err() {
            let _ = std::process::Command::new("xdg-open").arg(target).spawn();
        }
    }
}

/// Ejecuta la interfaz gráfica moderna Slint.
fn run_gui(start_hidden: bool) -> Result<(), Box<dyn std::error::Error>> {
    #[allow(unused_mut)]
    let mut config = Config::load().unwrap_or_default();
    if let Some(codec) = default_codec_for_profile(&config.profile.active_profile) {
        if config.video.codec != codec {
            config.video.codec = codec.to_string();
            let _ = config.save();
        }
    }

    let out_str = config.storage.output_dir.to_string_lossy().to_string();
    if out_str.starts_with("/mnt/Files") && !std::path::Path::new("/mnt/Files").exists() {
        config.storage.output_dir = sane_rec::config::default_output_dir();
        let _ = config.save();
    }

    #[cfg(target_os = "windows")]
    {
        if out_str.starts_with("/mnt/") || out_str.starts_with("/home/") || !config.storage.output_dir.is_absolute() {
            config.storage.output_dir = sane_rec::config::default_output_dir();
            let _ = config.save();
        }
    }

    let perf_mode = config.ui.performance_mode;
    if perf_mode {
        if let Err(e) = slint::BackendSelector::new()
            .renderer_name("software".into())
            .select()
        {
            eprintln!("Modo rendimiento: renderizador software no disponible: {e}");
        }
    }

    let ui = AppWindow::new()?;
    ui.set_is_windows(cfg!(target_os = "windows"));
    ui.set_app_version(format!("v{}", env!("CARGO_PKG_VERSION")).into());
    ui.set_welcome_modal_open(config.ui.seen_welcome_version.trim() != env!("CARGO_PKG_VERSION"));

    // Inicializar propiedades de la ventana desde la configuración en memoria (<1ms)
    ui.set_active_profile(config.profile.active_profile.clone().into());
    ui.set_quality_tier(config.profile.quality_tier.to_string().into());
    ui.set_custom_section_expanded(config.profile.active_profile == "custom");

    // Inicializar temas de la comunidad (~/.config/sane-rec/themes/) y aplicar tema activo
    sane_rec::init_default_themes();
    apply_theme_to_ui(&ui, &config);
    ui.set_performance_mode(perf_mode);
    ui.global::<Theme>().set_performance_mode(perf_mode);
    let tray_enabled = start_hidden || config.ui.minimize_to_tray;
    let tray_active = Arc::new(std::sync::atomic::AtomicBool::new(tray_enabled));
    let window_visible_flag = Arc::new(std::sync::atomic::AtomicBool::new(!start_hidden));
    ui.set_minimize_to_tray(config.ui.minimize_to_tray);
    let tray = SaneTray::new()?;
    tray.set_tray_visible(tray_enabled);
    {
        let tray_active_close = tray_active.clone();
        let window_vis_close = window_visible_flag.clone();
        ui.window().on_close_requested(move || {
            window_vis_close.store(false, std::sync::atomic::Ordering::Relaxed);
            if tray_active_close.load(std::sync::atomic::Ordering::SeqCst) {
                slint::CloseRequestResponse::HideWindow
            } else {
                let _ = slint::quit_event_loop();
                slint::CloseRequestResponse::HideWindow
            }
        });
    }
    ui.set_watermark_mode(config.video.watermark_mode.clone().into());
    ui.set_crash_log_path(
        sane_rec::crash_handler::get_crash_log_path()
            .to_string_lossy()
            .to_string()
            .into(),
    );
    ui.set_output_path(
        config
            .storage
            .output_dir
            .to_string_lossy()
            .to_string()
            .into(),
    );
    ui.set_replay_duration(config.replay.duration_secs as i32);
    ui.set_selected_fps(config.video.fps as i32);
    ui.set_selected_format(config.storage.format.clone().into());
    ui.set_dual_clip(config.storage.dual_clip);
    ui.set_benchmark_mode(config.storage.benchmark_mode);
    ui.set_discord_target_mb(config.storage.discord_target_mb as i32);
    ui.set_selected_screen(config.video.target.clone().into());
    let initial_resolution = if config.video.scale.is_empty() || config.video.scale == "none" {
        "Nativa (100%)".to_string()
    } else {
        config.video.scale.clone()
    };
    ui.set_selected_resolution(initial_resolution.into());
    ui.set_audio_system(config.audio.capture_desktop);
    ui.set_audio_mic(config.audio.capture_mic);
    ui.set_volume_system(config.audio.volume_system);
    ui.set_volume_mic(config.audio.volume_mic);
    ui.set_shortcut_save(config.shortcuts.save_replay.clone().into());
    ui.set_shortcut_record(config.shortcuts.toggle_record.clone().into());
    ui.set_custom_save_text(config.shortcuts.save_replay.clone().into());
    ui.set_custom_record_text(config.shortcuts.toggle_record.clone().into());
    ui.set_max_memory_mb(config.replay.max_memory_mb as i32);
    ui.set_custom_codec(config.video.codec.clone().into());
    ui.set_custom_preset(config.video.preset.clone().into());
    ui.set_custom_crf(config.video.crf as i32);
    ui.set_changelog_text(
        sane_rec::clean_changelog_markdown(sane_rec::get_embedded_changelog()).into(),
    );

    // Configuración adaptativa de textos de Backend y Driver en la UI
    #[cfg(target_os = "windows")]
    {
        ui.set_backend_title("Windows DXGI".into());
        ui.set_backend_subtitle("WASAPI • Activo".into());
    }
    #[cfg(not(target_os = "windows"))]
    {
        let is_hyprland = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").is_ok()
            || std::env::var("XDG_CURRENT_DESKTOP")
                .map(|d| d.to_lowercase().contains("hyprland"))
                .unwrap_or(false);

        if is_hyprland {
            ui.set_backend_title("Wayland / Hyprland".into());
        } else {
            ui.set_backend_title("Wayland / niri".into());
        }
        ui.set_backend_subtitle(format!("PipeWire • {} FPS", config.video.fps).into());
    }

    // Inicializar perfiles de hardware locales (~/.config/sane-rec/profiles/)
    sane_rec::profiles_manager::init_default_profiles();
    update_profiles_model(&ui);

    // Carga instantánea de la galería usando solo metadatos de archivos (<2ms),
    // resolviendo duraciones con ffprobe de forma asíncrona en segundo plano.
    update_gallery_model(&ui, &config.storage.output_dir);

    // Candado atómico para evitar que múltiples clics abran diálogos superpuestos o bloqueen la UI
    let dialog_open_guard = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let daemon_running_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let clip_player = Arc::new(sane_rec::ClipPlayer::new());
    let frame_in_flight = Arc::new(std::sync::atomic::AtomicBool::new(false));

    let engine = Arc::new(ReplayEngine::new(config.clone()).map_err(|e| e.to_string())?);
    let local_engine = Some(engine.clone());

    // Hilo de arranque en segundo plano: descubrimiento de pantallas, ventanas, audio,
    // sincronización de atajos y verificación de estado del daemon sin bloquear la ventana (<100ms).
    {
        let ui_weak_init = ui.as_weak();
        let engine_init = engine.clone();
        let config_init = config.clone();
        let daemon_flag_bg = daemon_running_flag.clone();
        std::thread::spawn(move || {
            let _ = sane_rec::update_niri_shortcuts(
                &config_init.shortcuts.save_replay,
                &config_init.shortcuts.toggle_record,
            );
            sane_rec::ipc::reload_windows_hotkeys(
                &config_init.shortcuts.save_replay,
                &config_init.shortcuts.toggle_record,
            );

            let detected_outputs = sane_rec::get_connected_outputs();
            let windows = sane_rec::get_open_windows();
            let (monitors, microphones) = sane_rec::get_audio_devices();

            if !detected_outputs.is_empty() {
                let mut cfg = engine_init.config();
                let target = cfg.video.target.trim().to_string();
                let is_generic = target.is_empty() || target == "portal" || target == "desktop";
                let is_custom_geom_or_window = target.starts_with("area:")
                    || target.starts_with("geom:")
                    || target.starts_with("window:")
                    || target.starts_with("title=")
                    || (target.contains(',') && target.contains('x'));
                let matches_existing = detected_outputs.iter().any(|o| o.name == target);

                if is_generic || (!is_custom_geom_or_window && !matches_existing) {
                    if let Some(primary) = detected_outputs
                        .iter()
                        .find(|o| o.is_current)
                        .or_else(|| detected_outputs.first())
                    {
                        cfg.video.target = primary.name.clone();
                        cfg.video.scale = "none".to_string();
                        let _ = cfg.save();
                        engine_init.update_config(cfg);
                    }
                }
            }

            let final_cfg = engine_init.config();
            let ui_weak_models = ui_weak_init.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ui) = ui_weak_models.upgrade() {
                    apply_screens_to_ui(&ui, &detected_outputs, &final_cfg);
                    apply_windows_to_ui(&ui, windows);
                    apply_audio_devices_to_ui(&ui, monitors, microphones);
                }
            });

            // Verificar estado del daemon en segundo plano
            let is_ext_daemon = ipc::send_command_sync("status").is_ok();
            daemon_flag_bg.store(is_ext_daemon, std::sync::atomic::Ordering::SeqCst);

            if !is_ext_daemon {
                sane_rec::ipc::spawn_global_hotkeys_listener();

                let engine_for_ipc = engine_init.clone();
                let ui_weak_ipc = ui_weak_init.clone();
                let rt = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(r) => r,
                    Err(_) => return,
                };

                rt.block_on(async move {
                    let (tx, mut rx) = tokio::sync::mpsc::channel::<ipc::IpcCommand>(16);
                    let _ = tokio::spawn(async move {
                        let _ = ipc::start_listener(tx).await;
                    });

                    while let Some(cmd) = rx.recv().await {
                        let action = cmd.action.clone();
                        if action == "show" {
                            cmd.ok("Ventana mostrada");
                            let ui_weak_clone = ui_weak_ipc.clone();
                            let _ = slint::invoke_from_event_loop(move || {
                                if let Some(ui) = ui_weak_clone.upgrade() {
                                    let _ = ui.show();
                                    ui.window().request_redraw();
                                }
                            });
                            continue;
                        }
                        let was_running = engine_for_ipc.is_running();

                        if action == "save" {
                            if !was_running {
                                cmd.error("El búfer de repetición no está activo");
                                let ui_weak_clone = ui_weak_ipc.clone();
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(ui) = ui_weak_clone.upgrade() {
                                        show_toast(
                                            &ui,
                                            "warning",
                                            "Activa el 'Daemon replay' primero para guardar clips",
                                        );
                                    }
                                });
                            } else {
                                let eng = engine_for_ipc.clone();
                                let ui_weak_clone = ui_weak_ipc.clone();
                                let out_dir = engine_for_ipc.config().storage.output_dir;
                                tokio::task::spawn_blocking(move || match eng.save_clip() {
                                    Ok(path) => {
                                        cmd.ok_with_data(
                                            format!("Replay guardado en {}", path.display()),
                                            serde_json::json!({ "path": path.to_string_lossy() }),
                                        );
                                        let _ = slint::invoke_from_event_loop(move || {
                                            if let Some(ui) = ui_weak_clone.upgrade() {
                                                update_gallery_model(&ui, &out_dir);
                                                show_toast(&ui, "save", "Replay guardado mediante atajo global");
                                            }
                                        });
                                    }
                                    Err(e) => {
                                        cmd.error(format!("Error guardando replay: {}", e));
                                        let _ = slint::invoke_from_event_loop(move || {
                                            if let Some(ui) = ui_weak_clone.upgrade() {
                                                show_toast(&ui, "warning", &format!("{}", e));
                                            }
                                        });
                                    }
                                });
                            }
                            continue;
                        }

                        let should_exit = dispatch_ipc_command(&engine_for_ipc, cmd).await;
                        if should_exit {
                            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                            let _ = slint::invoke_from_event_loop(|| {
                                let _ = slint::quit_event_loop();
                            });
                            break;
                        }

                        let status = engine_for_ipc.get_status();
                        let out_dir = engine_for_ipc.config().storage.output_dir;
                        let ui_weak_clone = ui_weak_ipc.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(ui) = ui_weak_clone.upgrade() {
                                ui.set_is_running(status.is_running);
                                ui.set_is_recording(status.is_recording);
                                if action.starts_with("delete_clip:") {
                                    update_gallery_model(&ui, &out_dir);
                                } else if action == "save" {
                                    if was_running {
                                        update_gallery_model(&ui, &out_dir);
                                        show_toast(&ui, "save", "Replay guardado mediante atajo global");
                                    } else {
                                        show_toast(
                                            &ui,
                                            "warning",
                                            "Activa el 'Daemon replay' primero para guardar clips",
                                        );
                                    }
                                } else if action == "record" || action == "record_toggle" {
                                    if status.is_recording {
                                        show_toast(&ui, "record", "Grabación continua iniciada");
                                    } else {
                                        update_gallery_model(&ui, &out_dir);
                                        show_toast(&ui, "stop", "Grabación continua guardada");
                                    }
                                }
                            }
                        });
                    }
                });
            }
        });
    }

    // Callback save-clip
    {
        let ui_weak = ui.as_weak();
        let engine_clone = local_engine.clone();
        let output_dir = config.storage.output_dir.clone();
        let daemon_flag = daemon_running_flag.clone();
        let is_saving = Arc::new(std::sync::atomic::AtomicBool::new(false));
        ui.on_save_clip(move || {
            let ui_weak = ui_weak.clone();
            if is_saving.compare_exchange(false, true, std::sync::atomic::Ordering::SeqCst, std::sync::atomic::Ordering::SeqCst).is_err() {
                if let Some(ui) = ui_weak.upgrade() {
                    show_toast(&ui, "warning", "Ya se está guardando un replay...");
                }
                return;
            }

            let is_daemon = daemon_flag.load(std::sync::atomic::Ordering::SeqCst);
            let engine_clone = engine_clone.clone();
            let output_dir = output_dir.clone();
            let is_saving_flag = is_saving.clone();

            std::thread::spawn(move || {
                let res = if is_daemon {
                    ipc::send_command_sync("save").and_then(|resp| {
                        if !resp.is_ok() {
                            return Err(ipc::IpcError::Custom(
                                resp.message.unwrap_or_else(|| "Error guardando replay".to_string()),
                            ));
                        }
                        resp.data
                            .and_then(|d| d.get("path").and_then(|p| p.as_str().map(PathBuf::from)))
                            .filter(|path| !path.as_os_str().is_empty())
                            .ok_or_else(|| ipc::IpcError::Custom("La respuesta no contiene una ruta válida".into()))
                    })
                } else if let Some(ref eng) = engine_clone {
                    eng.save_clip()
                        .map_err(|e| ipc::IpcError::Custom(e.to_string()))
                } else {
                    Err(ipc::IpcError::Custom("No engine available".into()))
                };

                is_saving_flag.store(false, std::sync::atomic::Ordering::SeqCst);

                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = ui_weak.upgrade() {
                        match res {
                            Ok(path) => {
                                if let Some(filename) = path.file_name().and_then(|n| n.to_str()) {
                                    ui.set_last_saved_clip(filename.into());
                                    show_toast(&ui, "save", &format!("Replay guardado: {}", filename));
                                }
                                let out_dir = resolve_active_output_dir(&engine_clone, &output_dir);
                                update_gallery_model(&ui, &out_dir);
                            }
                            Err(e) => {
                                show_toast(&ui, "warning", &format!("No se pudo guardar clip: {}", e));
                            }
                        }
                    }
                });
            });
        });
    }

    let status_snapshot = Arc::new(std::sync::Mutex::new(None::<EngineStatus>));
    let status_epoch = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let replay_toggling = Arc::new(std::sync::atomic::AtomicBool::new(false));

    // Callback toggle-replay
    {
        let ui_weak = ui.as_weak();
        let engine_clone = local_engine.clone();
        let daemon_flag = daemon_running_flag.clone();
        let status_snapshot_for_toggle = status_snapshot.clone();
        let status_epoch_for_toggle = status_epoch.clone();
        let replay_toggling_for_toggle = replay_toggling.clone();
        ui.on_toggle_replay(move || {
            if replay_toggling_for_toggle.swap(true, std::sync::atomic::Ordering::SeqCst) {
                return;
            }
            let current_running = ui_weak.upgrade().map(|u| u.get_is_running()).unwrap_or(false);
            let is_daemon = daemon_flag.load(std::sync::atomic::Ordering::SeqCst);
            let ui_weak = ui_weak.clone();
            let engine_for_task = engine_clone.clone();
            status_epoch_for_toggle.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if let Ok(mut snapshot) = status_snapshot_for_toggle.lock() {
                *snapshot = None;
            }
            let status_epoch = status_epoch_for_toggle.clone();
            let status_snapshot = status_snapshot_for_toggle.clone();
            let replay_toggling = replay_toggling_for_toggle.clone();
            std::thread::spawn(move || {
                let result = if is_daemon {
                    let action = if current_running { "stop_replay" } else { "start_replay" };
                    ipc::send_command_sync(action)
                        .map_err(|e| e.to_string())
                        .and_then(|resp| if resp.is_ok() {
                            Ok(!current_running)
                        } else {
                            Err(resp.message.unwrap_or_else(|| "Error en búfer".to_string()))
                        })
                } else if let Some(ref eng) = engine_for_task {
                    if eng.is_running() {
                        eng.stop_replay().map(|_| false).map_err(|e| e.to_string())
                    } else {
                        eng.start_replay().map(|_| true).map_err(|e| e.to_string())
                    }
                } else {
                    Err("No engine available".to_string())
                };
                let actual_state = match &result {
                    Ok(is_running) => *is_running,
                    Err(_) if is_daemon => false,
                    Err(_) => engine_for_task.as_ref().map(|eng| eng.is_running()).unwrap_or(false),
                };
                status_epoch.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if let Ok(mut snapshot) = status_snapshot.lock() {
                    *snapshot = None;
                }
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = ui_weak.upgrade() {
                        match result {
                            Ok(is_running) => {
                                ui.set_is_running(is_running);
                                ui.set_buffer_status(if is_running { "Búfer Activo".into() } else { "Detenido".into() });
                                show_toast(&ui, "memory", if is_running {
                                    "Búfer de repetición en RAM activado"
                                } else {
                                    "Búfer de repetición detenido"
                                });
                            }
                            Err(error) => {
                                ui.set_is_running(actual_state);
                                show_toast(&ui, "warning", &format!("No se pudo cambiar el búfer: {}", error));
                            }
                        }
                    }
                    replay_toggling.store(false, std::sync::atomic::Ordering::SeqCst);
                });
            });
        });
    }

    // Callback select-profile
    {
        let ui_weak = ui.as_weak();
        let engine_clone = local_engine.clone();
        let daemon_flag = daemon_running_flag.clone();
        ui.on_select_profile(move |prof_str| {
            let prof = prof_str.as_str();
            let codec = default_codec_for_profile(prof);
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_active_profile(prof.into());
                ui.set_selected_profile_name("".into());
                ui.set_active_system_profile("".into());
                if let Some(codec) = codec {
                    ui.set_custom_codec(codec.into());
                }
            }
            if let Some(ref eng) = engine_clone {
                let was_running = eng.is_running();
                let mut cfg = eng.config();
                cfg.profile.active_profile = prof.to_string();
                cfg.profile.selected_hardware_profile = None;
                if let Some(codec) = codec {
                    cfg.video.codec = codec.to_string();
                }
                let _ = cfg.save();
                eng.update_config(cfg);
                if !daemon_flag.load(std::sync::atomic::Ordering::SeqCst) && was_running {
                    let _ = eng.stop_replay();
                    let _ = eng.start_replay();
                }
            } else if let Ok(mut cfg) = Config::load() {
                cfg.profile.active_profile = prof.to_string();
                cfg.profile.selected_hardware_profile = None;
                if let Some(codec) = codec {
                    cfg.video.codec = codec.to_string();
                }
                let _ = cfg.save();
            }
            notify_daemon_reload_async(&daemon_flag);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let engine_clone = local_engine.clone();
        let daemon_flag = daemon_running_flag.clone();
        ui.on_set_quality_tier(move |tier_str| {
            let tier = tier_str.trim().to_ascii_lowercase();
            if !matches!(tier.as_str(), "low" | "medium" | "high") {
                if let Some(ui) = ui_weak.upgrade() {
                    show_toast(&ui, "warning", "Nivel de calidad inválido");
                }
                return;
            }
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_quality_tier(tier.clone().into());
            }

            let parsed_tier = tier.parse::<sane_rec::config::QualityTier>().unwrap_or_default();
            let engine = engine_clone.clone();
            let daemon_flag = daemon_flag.clone();
            std::thread::spawn(move || {
                if let Some(eng) = engine {
                    let was_running = eng.is_running();
                    let mut cfg = eng.config();
                    cfg.profile.quality_tier = parsed_tier;
                    if let Err(e) = cfg.save() {
                        eprintln!("Error guardando nivel de calidad: {}", e);
                        return;
                    }
                    eng.update_config(cfg);
                    if !daemon_flag.load(std::sync::atomic::Ordering::SeqCst) && was_running {
                        let _ = eng.stop_replay();
                        let _ = eng.start_replay();
                    }
                } else if let Ok(mut cfg) = Config::load() {
                    cfg.profile.quality_tier = parsed_tier;
                    let _ = cfg.save();
                }
                if daemon_flag.load(std::sync::atomic::Ordering::SeqCst) {
                    let _ = ipc::send_command_sync(&format!("set_quality_tier:{}", tier));
                }
            });
        });
    }

    // Callback select-output-dir (Asíncrono en hilo separado con RAII Guard para nunca bloquear)
    {
        let ui_weak = ui.as_weak();
        let engine_clone = local_engine.clone();
        let guard = dialog_open_guard.clone();
        let daemon_flag = daemon_running_flag.clone();
        ui.on_select_output_dir(move || {
            if guard
                .compare_exchange(
                    false,
                    true,
                    std::sync::atomic::Ordering::SeqCst,
                    std::sync::atomic::Ordering::SeqCst,
                )
                .is_err()
            {
                return;
            }

            let ui_weak_bg = ui_weak.clone();
            let engine_bg = engine_clone.clone();
            let guard_bg = guard.clone();
            let daemon_flag_bg = daemon_flag.clone();

            std::thread::spawn(move || {
                struct ResetDialogGuard(Arc<std::sync::atomic::AtomicBool>);
                impl Drop for ResetDialogGuard {
                    fn drop(&mut self) {
                        self.0.store(false, std::sync::atomic::Ordering::SeqCst);
                    }
                }
                let _raii_guard = ResetDialogGuard(guard_bg);

                #[cfg(target_os = "windows")]
                let selected_path: Option<PathBuf> = {
                    use std::os::windows::process::CommandExt;
                    let ps_script = "Add-Type -AssemblyName System.Windows.Forms; $f = New-Object System.Windows.Forms.FolderBrowserDialog; $f.Description = 'Seleccionar carpeta de clips'; $f.ShowNewFolderButton = $true; if ($f.ShowDialog() -eq 'OK') { Write-Output $f.SelectedPath }";
                    let output = std::process::Command::new("powershell")
                        .args(["-NoProfile", "-Sta", "-Command", ps_script])
                        .creation_flags(0x08000000)
                        .output();
                    match output {
                        Ok(out) if out.status.success() => {
                            let path_str = String::from_utf8_lossy(&out.stdout).trim().to_string();
                            if !path_str.is_empty() {
                                Some(PathBuf::from(path_str))
                            } else {
                                None
                            }
                        }
                        _ => None,
                    }
                };

                #[cfg(not(target_os = "windows"))]
                let selected_path: Option<PathBuf> = {
                    let output = std::process::Command::new("zenity")
                        .arg("--file-selection")
                        .arg("--directory")
                        .arg("--title=Seleccionar carpeta de Replays")
                        .output();
                    match output {
                        Ok(out) if out.status.success() => {
                            let path_str = String::from_utf8_lossy(&out.stdout).trim().to_string();
                            if !path_str.is_empty() {
                                Some(PathBuf::from(path_str))
                            } else {
                                None
                            }
                        }
                        _ => None,
                    }
                };

                if let Some(dir) = selected_path {
                    let _ = std::fs::create_dir_all(&dir);
                    if let Some(ref eng) = engine_bg {
                        let mut cfg = eng.config();
                        cfg.storage.output_dir = dir.clone();
                        let _ = cfg.save();
                        eng.update_config(cfg);
                    } else if let Ok(mut cfg) = Config::load() {
                        cfg.storage.output_dir = dir.clone();
                        let _ = cfg.save();
                    }
                    if daemon_flag_bg.load(std::sync::atomic::Ordering::SeqCst) {
                        let _ = ipc::send_command_sync(&format!("set_output_dir:{}", dir.to_string_lossy()));
                    }
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = ui_weak_bg.upgrade() {
                            ui.set_output_path(dir.to_string_lossy().to_string().into());
                            update_gallery_model(&ui, &dir);
                            show_toast(&ui, "folder", &format!("Carpeta seleccionada: {}", dir.display()));
                        }
                    });
                }
            });
        });
    }

    // Callback change-output-dir (Edición manual, botón Guardar ruta o tecla Enter en la ruta)
    {
        let ui_weak = ui.as_weak();
        let engine_clone = local_engine.clone();
        let daemon_flag = daemon_running_flag.clone();
        ui.on_change_output_dir(move |path_str| {
            let trimmed = path_str.trim();
            if trimmed.is_empty() {
                return;
            }
            let dir = PathBuf::from(trimmed);
            let _ = std::fs::create_dir_all(&dir);
            if let Some(ref eng) = engine_clone {
                let mut cfg = eng.config();
                cfg.storage.output_dir = dir.clone();
                let _ = cfg.save();
                eng.update_config(cfg);
            } else if let Ok(mut cfg) = Config::load() {
                cfg.storage.output_dir = dir.clone();
                let _ = cfg.save();
            }
            if daemon_flag.load(std::sync::atomic::Ordering::SeqCst) {
                let _ = ipc::send_command_sync(&format!("set_output_dir:{}", dir.to_string_lossy()));
            }
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_output_path(dir.to_string_lossy().to_string().into());
                update_gallery_model(&ui, &dir);
                show_toast(&ui, "folder", &format!("Carpeta de salida: {}", dir.display()));
            }
        });
    }

    // Callback toggle-recording (Grabación continua)
    {
        let ui_weak = ui.as_weak();
        let engine_clone = local_engine.clone();
        let output_dir_rec = config.storage.output_dir.clone();
        let daemon_flag = daemon_running_flag.clone();
        let is_toggling = Arc::new(std::sync::atomic::AtomicBool::new(false));
        ui.on_toggle_recording(move || {
            let ui_weak = ui_weak.clone();
            if is_toggling
                .compare_exchange(
                    false,
                    true,
                    std::sync::atomic::Ordering::SeqCst,
                    std::sync::atomic::Ordering::SeqCst,
                )
                .is_err()
            {
                return;
            }

            let is_daemon = daemon_flag.load(std::sync::atomic::Ordering::SeqCst);
            let engine_clone = engine_clone.clone();
            let output_dir_rec = output_dir_rec.clone();
            let is_toggling_flag = is_toggling.clone();

            std::thread::spawn(move || {
                let is_recording = if is_daemon {
                    if let Ok(resp) = ipc::send_command_sync("record_toggle") {
                        resp.message.map_or(false, |m| m.contains("iniciada"))
                    } else {
                        false
                    }
                } else if let Some(ref eng) = engine_clone {
                    eng.toggle_continuous_recording().unwrap_or(false)
                } else {
                    false
                };

                is_toggling_flag.store(false, std::sync::atomic::Ordering::SeqCst);

                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = ui_weak.upgrade() {
                        ui.set_is_recording(is_recording);
                        let out_dir = resolve_active_output_dir(&engine_clone, &output_dir_rec);
                        if is_recording {
                            show_toast(
                                &ui,
                                "record",
                                &format!("Grabación continua iniciada ({})", ui.get_shortcut_record()),
                            );
                        } else {
                            show_toast(&ui, "stop", "Grabación continua finalizada y guardada");
                            update_gallery_model(&ui, &out_dir);
                        }
                    }
                });
            });
        });
    }

    // Callbacks para la Galería, Reproducción y Eliminación de Clips
    {
        let output_dir = config.storage.output_dir.clone();
        let engine_clone = local_engine.clone();
        let clip_player_clone = clip_player.clone();
        let frame_in_flight_clone = frame_in_flight.clone();
        let ui_weak = ui.as_weak();
        ui.on_play_clip(move |path_str| {
            let current_dir = resolve_active_output_dir(&engine_clone, &output_dir);
            let p = PathBuf::from(path_str.as_str());
            let target = if p.is_absolute() && p.exists() {
                p
            } else {
                current_dir.join(path_str.as_str())
            };

            if !target.exists() {
                if let Some(ui) = ui_weak.upgrade() {
                    show_toast(&ui, "warning", "El clip seleccionado no existe");
                }
                return;
            }

            let title = target
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_else(|| target.to_string_lossy().to_string());
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_player_open(true);
                ui.set_player_title(title.into());
                ui.set_player_path(target.to_string_lossy().as_ref().into());
                ui.set_player_playing(true);
                ui.set_player_position(0.0);
                ui.set_player_duration(0.0);
                ui.set_player_time_text("00:00 / 00:00".into());
            }

            let ui_weak_frame = ui_weak.clone();
            let frame_in_flight_for_frame = frame_in_flight_clone.clone();
            frame_in_flight_for_frame.store(false, std::sync::atomic::Ordering::Release);
            let on_frame = move |frame: sane_rec::PlayerFrame| {
                if frame.rgb_data.len() != (frame.width as usize * frame.height as usize * 3) {
                    return;
                }
                if frame_in_flight_for_frame.swap(true, std::sync::atomic::Ordering::AcqRel) {
                    return;
                }
                // Construye el buffer de píxeles en el hilo worker (fuera del event loop UI)
                let buf = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::clone_from_slice(
                    &frame.rgb_data,
                    frame.width,
                    frame.height,
                );
                let ui_weak_for_frame = ui_weak_frame.clone();
                let frame_flight = frame_in_flight_for_frame.clone();
                if slint::invoke_from_event_loop(move || {
                    if let Some(ui) = ui_weak_for_frame.upgrade() {
                        ui.set_player_frame(slint::Image::from_rgb8(buf));
                    }
                    frame_flight.store(false, std::sync::atomic::Ordering::Release);
                })
                .is_err()
                {
                    frame_in_flight_for_frame.store(false, std::sync::atomic::Ordering::Release);
                }
            };

            let ui_weak_state = ui_weak.clone();
            let on_state = move |state: sane_rec::PlayerState| {
                let ui_weak_for_state = ui_weak_state.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = ui_weak_for_state.upgrade() {
                        ui.set_player_playing(state.playing);
                        ui.set_player_position(state.position_secs);
                        ui.set_player_duration(state.duration_secs);
                        ui.set_player_time_text(
                            format!(
                                "{} / {}",
                                sane_rec::format_time_mmss(state.position_secs),
                                sane_rec::format_time_mmss(state.duration_secs)
                            )
                            .into(),
                        );
                        if let Some(err) = state.error {
                            show_toast(&ui, "warning", &err);
                        }
                    }
                });
            };

            clip_player_clone.open(target, on_frame, on_state);
        });
    }

    {
        let clip_player_clone = clip_player.clone();
        ui.on_player_toggle_play(move || {
            clip_player_clone.toggle_play_pause();
        });
    }

    {
        let clip_player_clone = clip_player.clone();
        let ui_weak = ui.as_weak();
        ui.on_player_seek(move |pos| {
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_player_position(pos);
            }
            clip_player_clone.seek(pos);
        });
    }

    {
        let clip_player_clone = clip_player.clone();
        let ui_weak = ui.as_weak();
        ui.on_player_set_volume(move |vol| {
            let v = vol.clamp(0.0, 1.0);
            clip_player_clone.set_volume(v);
            clip_player_clone.set_muted(false);
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_player_volume(v);
                ui.set_player_muted(false);
            }
        });
    }

    {
        let clip_player_clone = clip_player.clone();
        let ui_weak = ui.as_weak();
        ui.on_player_toggle_mute(move || {
            let muted = clip_player_clone.toggle_mute();
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_player_muted(muted);
            }
        });
    }

    {
        let clip_player_clone = clip_player.clone();
        let ui_weak = ui.as_weak();
        ui.on_player_close(move || {
            clip_player_clone.stop();
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_player_open(false);
                ui.set_player_playing(false);
                ui.set_player_frame(slint::Image::default());
            }
        });
    }

    {
        let clip_player_clone = clip_player.clone();
        let ui_weak = ui.as_weak();
        let output_dir = config.storage.output_dir.clone();
        let engine_clone = local_engine.clone();
        ui.on_player_open_external(move |path| {
            clip_player_clone.stop();
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_player_open(false);
                ui.set_player_playing(false);
                ui.set_player_frame(slint::Image::default());
            }

            let current_dir = resolve_active_output_dir(&engine_clone, &output_dir);
            let p = PathBuf::from(path.as_str());
            let target = if p.is_absolute() && p.exists() {
                p
            } else {
                current_dir.join(path.as_str())
            };
            open_clip_external(&target);
        });
    }

    {
        let output_dir = config.storage.output_dir.clone();
        let engine_clone = local_engine.clone();
        ui.on_open_clip_folder(move |path_str| {
            let current_dir = resolve_active_output_dir(&engine_clone, &output_dir);
            let p = PathBuf::from(path_str.as_str());
            let target_file = if p.is_absolute() && p.exists() {
                p.clone()
            } else {
                current_dir.join(path_str.as_str())
            };
            let target_dir = target_file
                .parent()
                .map(|parent| parent.to_path_buf())
                .unwrap_or(current_dir);

            #[cfg(target_os = "windows")]
            {
                use std::os::windows::process::CommandExt;
                if target_file.exists() {
                    let path_arg = target_file.to_string_lossy().to_string();
                    let _ = std::process::Command::new("explorer.exe")
                        .args(["/select,", &path_arg])
                        .creation_flags(0x08000000)
                        .spawn();
                } else {
                    let dir_arg = target_dir.to_string_lossy().to_string();
                    let _ = std::process::Command::new("explorer.exe")
                        .arg(&dir_arg)
                        .creation_flags(0x08000000)
                        .spawn();
                }
            }

            #[cfg(not(target_os = "windows"))]
            {
                if std::process::Command::new("cosmic-files").arg(&target_dir).spawn().is_err() {
                    let _ = std::process::Command::new("xdg-open").arg(target_dir).spawn();
                }
            }
        });
    }

    {
        let output_dir = config.storage.output_dir.clone();
        let engine_clone = local_engine.clone();
        ui.on_open_output_folder(move || {
            let current_dir = resolve_active_output_dir(&engine_clone, &output_dir);
            #[cfg(target_os = "windows")]
            {
                use std::os::windows::process::CommandExt;
                let path_arg = current_dir.to_string_lossy().to_string();
                let _ = std::process::Command::new("explorer.exe")
                    .arg(&path_arg)
                    .creation_flags(0x08000000)
                    .spawn();
            }

            #[cfg(not(target_os = "windows"))]
            {
                if std::process::Command::new("cosmic-files").arg(&current_dir).spawn().is_err() {
                    let _ = std::process::Command::new("xdg-open").arg(&current_dir).spawn();
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let output_dir = config.storage.output_dir.clone();
        let engine_clone = local_engine.clone();
        ui.on_refresh_gallery(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let current_dir = resolve_active_output_dir(&engine_clone, &output_dir);
                update_gallery_model(&ui, &current_dir);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let output_dir = config.storage.output_dir.clone();
        let engine_clone = local_engine.clone();
        ui.on_delete_clip(move |path_str| {
            let current_dir = resolve_active_output_dir(&engine_clone, &output_dir);
            let p = PathBuf::from(path_str.as_str());
            let target = if p.is_absolute() && p.exists() {
                p
            } else {
                current_dir.join(path_str.as_str())
            };

            match sane_rec::delete_clip(&target) {
                Ok(()) => {
                    if let Some(ui) = ui_weak.upgrade() {
                        update_gallery_model(&ui, &current_dir);
                        show_toast(&ui, "delete", "Clip eliminado correctamente");
                    }
                }
                Err(e) => {
                    if let Some(ui) = ui_weak.upgrade() {
                        show_toast(&ui, "warning", &format!("No se pudo eliminar: {}", e));
                    }
                }
            }
        });
    }

    // Callbacks para selección de Fuentes (Slurp y Ventanas)
    {
        let ui_weak = ui.as_weak();
        let engine_clone = local_engine.clone();
        let daemon_flag = daemon_running_flag.clone();
        ui.on_select_area_slurp(move || {
            if let Some(geo) = sane_rec::run_interactive_slurp() {
                if let Some(ui) = ui_weak.upgrade() {
                    ui.set_selected_screen(format!("area:{}", geo).into());
                    ui.set_selected_resolution(geo.clone().into());
                    ui.set_capture_mode(2);
                }
                if let Some(ref eng) = engine_clone {
                    let was_running = eng.is_running();
                    let mut cfg = eng.config();
                    cfg.video.target = format!("area:{}", geo);
                    let _ = cfg.save();
                    eng.update_config(cfg);
                    if was_running {
                        let _ = eng.stop_replay();
                        let _ = eng.start_replay();
                    }
                } else if let Ok(mut cfg) = Config::load() {
                    cfg.video.target = format!("area:{}", geo);
                    let _ = cfg.save();
                }
                notify_daemon_reload_async(&daemon_flag);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        ui.on_refresh_windows(move || {
            if let Some(ui) = ui_weak.upgrade() {
                update_windows_model(&ui);
                let windows = sane_rec::get_open_windows();
                if let Some(focused) = windows.iter().find(|w| w.is_focused) {
                    ui.set_selected_window(focused.title.clone().into());
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let engine_clone = local_engine.clone();
        let daemon_flag = daemon_running_flag.clone();
        ui.on_select_screen(move |screen_name, res| {
            let screen = screen_name.as_str();
            let resolution = res.as_str();
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_capture_mode(0);
                ui.set_selected_screen(screen.into());
                ui.set_selected_resolution(resolution.into());
                ui.set_selected_window("".into());
                show_toast(&ui, "monitor", &format!("Monitor seleccionado: {} ({})", screen, resolution));
            }
            if let Some(ref eng) = engine_clone {
                let was_running = eng.is_running();
                let mut cfg = eng.config();
                cfg.video.target = screen.to_string();
                cfg.video.scale = "none".to_string();
                let _ = cfg.save();
                eng.update_config(cfg);
                if was_running {
                    let _ = eng.stop_replay();
                    let _ = eng.start_replay();
                }
            } else if let Ok(mut cfg) = Config::load() {
                cfg.video.target = screen.to_string();
                cfg.video.scale = "none".to_string();
                let _ = cfg.save();
            }
            notify_daemon_reload_async(&daemon_flag);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let engine_clone = local_engine.clone();
        let daemon_flag = daemon_running_flag.clone();
        ui.on_select_window(move |title, app_id| {
            #[cfg(target_os = "windows")]
            let chosen = if !title.is_empty() {
                title.as_str()
            } else {
                app_id.as_str()
            };
            #[cfg(not(target_os = "windows"))]
            let chosen = if !app_id.is_empty() {
                app_id.as_str()
            } else {
                title.as_str()
            };
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_capture_mode(1);
                ui.set_selected_window(if !title.is_empty() { title.clone() } else { app_id.clone() });
                show_toast(&ui, "window", &format!("Ventana seleccionada: {}", if !title.is_empty() { title.as_str() } else { chosen }));
            }
            let target = format!("window:{}", chosen);
            if let Some(ref eng) = engine_clone {
                let was_running = eng.is_running();
                let mut cfg = eng.config();
                cfg.video.target = target;
                let _ = cfg.save();
                eng.update_config(cfg);
                if was_running {
                    let _ = eng.stop_replay();
                    let _ = eng.start_replay();
                }
            } else if let Ok(mut cfg) = Config::load() {
                cfg.video.target = target;
                let _ = cfg.save();
            }
            notify_daemon_reload_async(&daemon_flag);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let engine_clone = local_engine.clone();
        let daemon_flag = daemon_running_flag.clone();
        ui.on_select_audio_sink(move |sink_name| {
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_audio_sink(sink_name.clone());
                ui.set_audio_system(true);
                show_toast(&ui, "volume_up", &format!("Audio del PC: {}", sink_name));
            }
            if let Some(ref eng) = engine_clone {
                let mut cfg = eng.config();
                cfg.audio.capture_desktop = true;
                let _ = cfg.save();
                eng.update_config(cfg);
            } else if let Ok(mut cfg) = Config::load() {
                cfg.audio.capture_desktop = true;
                let _ = cfg.save();
            }
            notify_daemon_reload_async(&daemon_flag);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let engine_clone = local_engine.clone();
        let daemon_flag = daemon_running_flag.clone();
        ui.on_select_audio_mic(move |mic_name| {
            let is_active = mic_name.as_str() != "Desactivado";
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_audio_mic(is_active);
                if is_active {
                    ui.set_audio_mic_source(mic_name.clone());
                    show_toast(&ui, "mic", &format!("Micrófono: {}", mic_name));
                } else {
                    show_toast(&ui, "mic", "Micrófono desactivado");
                }
            }
            if let Some(ref eng) = engine_clone {
                let mut cfg = eng.config();
                cfg.audio.capture_mic = is_active;
                let _ = cfg.save();
                eng.update_config(cfg);
            } else if let Ok(mut cfg) = Config::load() {
                cfg.audio.capture_mic = is_active;
                let _ = cfg.save();
            }
            notify_daemon_reload_async(&daemon_flag);
        });
    }

    // Callbacks de persistencia y ajuste dinámico de volumen (desacoplados y con throttle anti-tormenta)
    {
        let ui_weak = ui.as_weak();
        let engine_clone = local_engine.clone();
        let daemon_flag = daemon_running_flag.clone();
        let throttler = VolumeThrottler::new(
            std::time::Duration::from_millis(90),
            move |vol| {
                if daemon_flag.load(std::sync::atomic::Ordering::SeqCst) {
                    let _ = ipc::send_command_sync(&format!("set_volume_system:{}", vol));
                } else if let Some(ref eng) = engine_clone {
                    eng.set_volume_system(vol);
                    let mut cfg = eng.config();
                    cfg.audio.volume_system = vol;
                    let _ = cfg.save();
                } else if let Ok(mut cfg) = Config::load() {
                    cfg.audio.volume_system = vol;
                    let _ = cfg.save();
                    ReplayEngine::apply_sink_input_volume("sane_rec_system", vol);
                }
            },
        );
        ui.on_set_volume_system(move |vol| {
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_volume_system(vol);
            }
            throttler.push(vol);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let engine_clone = local_engine.clone();
        let daemon_flag = daemon_running_flag.clone();
        let throttler = VolumeThrottler::new(
            std::time::Duration::from_millis(90),
            move |vol| {
                if daemon_flag.load(std::sync::atomic::Ordering::SeqCst) {
                    let _ = ipc::send_command_sync(&format!("set_volume_mic:{}", vol));
                } else if let Some(ref eng) = engine_clone {
                    eng.set_volume_mic(vol);
                    let mut cfg = eng.config();
                    cfg.audio.volume_mic = vol;
                    let _ = cfg.save();
                } else if let Ok(mut cfg) = Config::load() {
                    cfg.audio.volume_mic = vol;
                    let _ = cfg.save();
                    ReplayEngine::apply_sink_input_volume("sane_rec_mic", vol);
                }
            },
        );
        ui.on_set_volume_mic(move |vol| {
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_volume_mic(vol);
            }
            throttler.push(vol);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let engine_clone = local_engine.clone();
        let daemon_flag = daemon_running_flag.clone();
        ui.on_toggle_audio_system(move |active| {
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_audio_system(active);
            }
            if let Some(ref eng) = engine_clone {
                let mut cfg = eng.config();
                cfg.audio.capture_desktop = active;
                let _ = cfg.save();
                eng.update_config(cfg);
            } else if let Ok(mut cfg) = Config::load() {
                cfg.audio.capture_desktop = active;
                let _ = cfg.save();
            }
            notify_daemon_reload_async(&daemon_flag);
        });
    }

    {
        let ui_weak = ui.as_weak();
        let engine_clone = local_engine.clone();
        let daemon_flag = daemon_running_flag.clone();
        ui.on_toggle_audio_mic(move |active| {
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_audio_mic(active);
            }
            if let Some(ref eng) = engine_clone {
                let mut cfg = eng.config();
                cfg.audio.capture_mic = active;
                let _ = cfg.save();
                eng.update_config(cfg);
            } else if let Ok(mut cfg) = Config::load() {
                cfg.audio.capture_mic = active;
                let _ = cfg.save();
            }
            notify_daemon_reload_async(&daemon_flag);
        });
    }

    // Callback select-replay-duration
    {
        let ui_weak = ui.as_weak();
        let engine_clone = local_engine.clone();
        let daemon_flag = daemon_running_flag.clone();
        ui.on_select_replay_duration(move |dur| {
            let d = dur as u32;
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_replay_duration(dur);
                show_toast(&ui, "memory", &format!("Búfer de repetición fijado a {}s", d));
            }
            if daemon_flag.load(std::sync::atomic::Ordering::SeqCst) {
                let _ = ipc::send_command_sync(&format!("set_duration:{}", d));
            } else if let Some(ref eng) = engine_clone {
                eng.update_duration(d);
            } else if let Ok(mut cfg) = Config::load() {
                cfg.replay.duration_secs = d;
                let _ = cfg.save();
            }
        });
    }

    // Callback select-fps
    {
        let ui_weak = ui.as_weak();
        let engine_clone = local_engine.clone();
        let daemon_flag = daemon_running_flag.clone();
        ui.on_select_fps(move |fps| {
            let fps_val = fps as u32;
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_selected_fps(fps);
                #[cfg(not(target_os = "windows"))]
                ui.set_backend_subtitle(format!("PipeWire • {} FPS", fps_val).into());
                show_toast(&ui, "speed", &format!("Tasa de refresco fijada a {} FPS", fps_val));
            }
            if let Some(ref eng) = engine_clone {
                let was_running = eng.is_running();
                let mut cfg = eng.config();
                cfg.video.fps = fps_val;
                let _ = cfg.save();
                eng.update_config(cfg);
                if !daemon_flag.load(std::sync::atomic::Ordering::SeqCst) && was_running {
                    let _ = eng.stop_replay();
                    let _ = eng.start_replay();
                }
            } else if let Ok(mut cfg) = Config::load() {
                cfg.video.fps = fps_val;
                let _ = cfg.save();
            }
            notify_daemon_reload_async(&daemon_flag);
        });
    }

    // Callback update-shortcuts
    {
        let ui_weak = ui.as_weak();
        let engine_clone = local_engine.clone();
        let daemon_flag = daemon_running_flag.clone();
        ui.on_update_shortcuts(move |save_key, rec_key| {
            let save_str = save_key.as_str().trim();
            let rec_str = rec_key.as_str().trim();

            if !save_str.is_empty() && save_str.eq_ignore_ascii_case(rec_str) {
                if let Some(ui) = ui_weak.upgrade() {
                    show_toast(
                        &ui,
                        "warning",
                        "El atajo de Guardar Replay y Grabar no pueden ser la misma tecla",
                    );
                }
                return;
            }

            let _ = sane_rec::update_niri_shortcuts(save_str, rec_str);
            sane_rec::ipc::reload_hotkeys(save_str, rec_str);

            if let Some(ref eng) = engine_clone {
                let mut cfg = eng.config();
                cfg.shortcuts.save_replay = save_str.to_string();
                cfg.shortcuts.toggle_record = rec_str.to_string();
                let _ = cfg.save();
                eng.update_config(cfg);
            } else if let Ok(mut cfg) = Config::load() {
                cfg.shortcuts.save_replay = save_str.to_string();
                cfg.shortcuts.toggle_record = rec_str.to_string();
                let _ = cfg.save();
            }
            notify_daemon_reload_async(&daemon_flag);

            let toast_msg = format!("Atajos globales actualizados ({}, {})", save_str, rec_str);

            if let Some(ui) = ui_weak.upgrade() {
                ui.set_shortcut_save(save_str.into());
                ui.set_shortcut_record(rec_str.into());
                ui.set_custom_save_text(save_str.into());
                ui.set_custom_record_text(rec_str.into());
                show_toast(&ui, "keyboard", &toast_msg);
            }
        });
    }

    // Callback set-custom-codec
    {
        let ui_weak = ui.as_weak();
        let engine_clone = local_engine.clone();
        let daemon_flag = daemon_running_flag.clone();
        ui.on_set_custom_codec(move |codec| {
            let c = codec.as_str();
            if let Some(ref eng) = engine_clone {
                let mut cfg = eng.config();
                cfg.video.codec = c.to_string();
                cfg.profile.selected_hardware_profile = None;
                let _ = cfg.save();
                eng.update_config(cfg);
            } else if let Ok(mut cfg) = Config::load() {
                cfg.video.codec = c.to_string();
                cfg.profile.selected_hardware_profile = None;
                let _ = cfg.save();
            }
            notify_daemon_reload_async(&daemon_flag);
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_custom_codec(c.into());
                ui.set_selected_profile_name("".into());
                ui.set_active_system_profile("".into());
                show_toast(&ui, "settings", &format!("Códec personalizado: {}", c));
            }
        });
    }

    // Callback set-custom-preset
    {
        let ui_weak = ui.as_weak();
        let engine_clone = local_engine.clone();
        let daemon_flag = daemon_running_flag.clone();
        ui.on_set_custom_preset(move |preset| {
            let p = preset.as_str();
            if let Some(ref eng) = engine_clone {
                let mut cfg = eng.config();
                cfg.video.preset = p.to_string();
                cfg.profile.selected_hardware_profile = None;
                let _ = cfg.save();
                eng.update_config(cfg);
            } else if let Ok(mut cfg) = Config::load() {
                cfg.video.preset = p.to_string();
                cfg.profile.selected_hardware_profile = None;
                let _ = cfg.save();
            }
            notify_daemon_reload_async(&daemon_flag);
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_custom_preset(p.into());
                ui.set_selected_profile_name("".into());
                ui.set_active_system_profile("".into());
                show_toast(&ui, "bolt", &format!("Preset CPU: {}", p));
            }
        });
    }

    // Callback set-custom-crf
    {
        let ui_weak = ui.as_weak();
        let engine_clone = local_engine.clone();
        let daemon_flag = daemon_running_flag.clone();
        ui.on_set_custom_crf(move |crf| {
            let c = crf as u32;
            if let Some(ref eng) = engine_clone {
                let mut cfg = eng.config();
                cfg.video.crf = c;
                cfg.profile.selected_hardware_profile = None;
                let _ = cfg.save();
                eng.update_config(cfg);
            } else if let Ok(mut cfg) = Config::load() {
                cfg.video.crf = c;
                cfg.profile.selected_hardware_profile = None;
                let _ = cfg.save();
            }
            notify_daemon_reload_async(&daemon_flag);
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_custom_crf(crf);
                ui.set_selected_profile_name("".into());
                ui.set_active_system_profile("".into());
                show_toast(&ui, "tune", &format!("Calidad CRF: {}", c));
            }
        });
    }

    // Callback set-custom-max-ram
    {
        let ui_weak = ui.as_weak();
        let engine_clone = local_engine.clone();
        let daemon_flag = daemon_running_flag.clone();
        ui.on_set_custom_max_ram(move |max_ram| {
            let ram = max_ram as u32;
            if daemon_flag.load(std::sync::atomic::Ordering::SeqCst) {
                let _ = ipc::send_command_sync(&format!("set_max_memory:{}", ram));
            } else if let Some(ref eng) = engine_clone {
                eng.update_max_memory(ram);
            } else if let Ok(mut cfg) = Config::load() {
                cfg.replay.max_memory_mb = ram;
                let _ = cfg.save();
            }
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_max_memory_mb(max_ram);
                show_toast(&ui, "memory", &format!("Límite búfer RAM: {} MB", ram));
            }
        });
    }

    // -------------------------------------------------------------------------
    // Callbacks del Gestor de Perfiles de Hardware (~/.config/sane-rec/profiles/)
    // -------------------------------------------------------------------------
    {
        let ui_weak = ui.as_weak();
        let engine_clone = local_engine.clone();
        let daemon_flag = daemon_running_flag.clone();
        ui.on_load_hardware_profile(move |name| {
            let Some(ui) = ui_weak.upgrade() else { return; };
            match sane_rec::profiles_manager::load_profile(name.as_str()) {
                Ok(profile) => {
                    ui.set_custom_codec(profile.codec.clone().into());
                    ui.set_custom_preset(profile.preset.clone().into());
                    ui.set_custom_crf(profile.crf as i32);
                    ui.set_max_memory_mb(profile.max_memory_mb as i32);
                    ui.set_selected_fps(profile.fps as i32);
                    ui.set_selected_resolution(profile.resolution.clone().into());
                    ui.set_audio_track_mode(profile.audio_track_mode as i32);
                    ui.set_active_profile("custom".into());
                    ui.set_custom_section_expanded(true);
                    ui.set_selected_profile_name(name.clone());
                    ui.set_active_system_profile(name.clone());

                    if let Some(ref eng) = engine_clone {
                        let was_running = eng.is_running();
                        let mut cfg = eng.config();
                        cfg.video.codec = profile.codec;
                        cfg.video.preset = profile.preset;
                        cfg.video.crf = profile.crf;
                        cfg.video.fps = profile.fps;
                        cfg.video.scale = profile.resolution;
                        cfg.replay.max_memory_mb = profile.max_memory_mb as u32;
                        cfg.profile.active_profile = "custom".to_string();
                        cfg.profile.selected_hardware_profile = Some(name.to_string());
                        let _ = cfg.save();
                        eng.update_config(cfg);
                        if !daemon_flag.load(std::sync::atomic::Ordering::SeqCst) && was_running {
                            let _ = eng.stop_replay();
                            let _ = eng.start_replay();
                        }
                    } else if let Ok(mut cfg) = Config::load() {
                        cfg.video.codec = profile.codec;
                        cfg.video.preset = profile.preset;
                        cfg.video.crf = profile.crf;
                        cfg.video.fps = profile.fps;
                        cfg.video.scale = profile.resolution;
                        cfg.replay.max_memory_mb = profile.max_memory_mb as u32;
                        cfg.profile.active_profile = "custom".to_string();
                        cfg.profile.selected_hardware_profile = Some(name.to_string());
                        let _ = cfg.save();
                    }
                    notify_daemon_reload_async(&daemon_flag);
                    show_toast(&ui, "settings", &format!("Perfil '{}' cargado correctamente", profile.name));
                }
                Err(e) => {
                    show_toast(&ui, "warning", &format!("Error al cargar perfil: {}", e));
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let engine_clone = local_engine.clone();
        let daemon_flag = daemon_running_flag.clone();
        ui.on_load_system_profile(move |name| {
            let Some(ui) = ui_weak.upgrade() else { return; };
            match sane_rec::profiles_manager::load_profile(name.as_str()) {
                Ok(profile) => {
                    ui.set_custom_codec(profile.codec.clone().into());
                    ui.set_custom_preset(profile.preset.clone().into());
                    ui.set_custom_crf(profile.crf as i32);
                    ui.set_max_memory_mb(profile.max_memory_mb as i32);
                    ui.set_selected_fps(profile.fps as i32);
                    ui.set_selected_resolution(profile.resolution.clone().into());
                    ui.set_audio_track_mode(profile.audio_track_mode as i32);
                    ui.set_active_profile("custom".into());
                    ui.set_custom_section_expanded(true);
                    ui.set_selected_profile_name(name.clone());
                    ui.set_active_system_profile(name.clone());

                    if let Some(ref eng) = engine_clone {
                        let was_running = eng.is_running();
                        let mut cfg = eng.config();
                        cfg.video.codec = profile.codec;
                        cfg.video.preset = profile.preset;
                        cfg.video.crf = profile.crf;
                        cfg.video.fps = profile.fps;
                        cfg.video.scale = profile.resolution;
                        cfg.replay.max_memory_mb = profile.max_memory_mb as u32;
                        cfg.profile.active_profile = "custom".to_string();
                        cfg.profile.selected_hardware_profile = Some(name.to_string());
                        let _ = cfg.save();
                        eng.update_config(cfg);
                        if !daemon_flag.load(std::sync::atomic::Ordering::SeqCst) && was_running {
                            let _ = eng.stop_replay();
                            let _ = eng.start_replay();
                        }
                    } else if let Ok(mut cfg) = Config::load() {
                        cfg.video.codec = profile.codec;
                        cfg.video.preset = profile.preset;
                        cfg.video.crf = profile.crf;
                        cfg.video.fps = profile.fps;
                        cfg.video.scale = profile.resolution;
                        cfg.replay.max_memory_mb = profile.max_memory_mb as u32;
                        cfg.profile.active_profile = "custom".to_string();
                        cfg.profile.selected_hardware_profile = Some(name.to_string());
                        let _ = cfg.save();
                    }
                    notify_daemon_reload_async(&daemon_flag);
                    show_toast(&ui, "settings", &format!("Perfil '{}' cargado correctamente", profile.name));
                }
                Err(e) => {
                    show_toast(&ui, "warning", &format!("Error al cargar perfil: {}", e));
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        ui.on_save_hardware_profile(move |name| {
            let Some(ui) = ui_weak.upgrade() else { return; };
            let profile_name = if name.trim().is_empty() {
                "Mi-Perfil-Personalizado".to_string()
            } else {
                name.trim().to_string()
            };
            let profile = sane_rec::profiles_manager::HardwareProfile {
                name: profile_name.clone(),
                description: format!("Perfil personalizado configurado para {}", profile_name),
                target_device: "Dispositivo actual".to_string(),
                codec: ui.get_custom_codec().to_string(),
                preset: ui.get_custom_preset().to_string(),
                crf: ui.get_custom_crf() as u32,
                fps: ui.get_selected_fps() as u32,
                resolution: ui.get_selected_resolution().to_string(),
                max_memory_mb: ui.get_max_memory_mb() as u64,
                audio_track_mode: ui.get_audio_track_mode() as u32,
                quality_tier: None,
            };

            match sane_rec::profiles_manager::save_profile(&profile) {
                Ok(_) => {
                    update_profiles_model(&ui);
                    show_toast(&ui, "save", &format!("Perfil '{}' guardado", profile_name));
                }
                Err(e) => {
                    show_toast(&ui, "warning", &format!("Error al guardar perfil: {}", e));
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let guard = dialog_open_guard.clone();
        ui.on_export_hardware_profile(move |name| {
            if guard
                .compare_exchange(
                    false,
                    true,
                    std::sync::atomic::Ordering::SeqCst,
                    std::sync::atomic::Ordering::SeqCst,
                )
                .is_err()
            {
                return;
            }
            let Some(ui) = ui_weak.upgrade() else {
                guard.store(false, std::sync::atomic::Ordering::SeqCst);
                return;
            };
            let profile_res = sane_rec::profiles_manager::load_profile(name.as_str());
            let profile = match profile_res {
                Ok(p) => p,
                Err(_) => sane_rec::profiles_manager::HardwareProfile {
                    name: name.to_string(),
                    description: "Perfil exportado de sane-rec".to_string(),
                    target_device: "Dispositivo actual".to_string(),
                    codec: ui.get_custom_codec().to_string(),
                    preset: ui.get_custom_preset().to_string(),
                    crf: ui.get_custom_crf() as u32,
                    fps: ui.get_selected_fps() as u32,
                    resolution: ui.get_selected_resolution().to_string(),
                    max_memory_mb: ui.get_max_memory_mb() as u64,
                    audio_track_mode: ui.get_audio_track_mode() as u32,
                    quality_tier: None,
                },
            };

            let default_filename = format!("{}.toml", name.trim().replace(' ', "_"));
            let ui_weak_bg = ui_weak.clone();
            let guard_bg = guard.clone();

            std::thread::spawn(move || {
                struct ResetDialogGuard(Arc<std::sync::atomic::AtomicBool>);
                impl Drop for ResetDialogGuard {
                    fn drop(&mut self) {
                        self.0.store(false, std::sync::atomic::Ordering::SeqCst);
                    }
                }
                let _raii_guard = ResetDialogGuard(guard_bg);

                #[cfg(target_os = "windows")]
                let output_path: Option<std::path::PathBuf> = {
                    use std::os::windows::process::CommandExt;
                    let ps_script = format!(
                        "Add-Type -AssemblyName System.Windows.Forms; $dlg = New-Object System.Windows.Forms.SaveFileDialog; $dlg.Title = 'Exportar Perfil de Hardware'; $dlg.Filter = 'Archivos TOML (*.toml)|*.toml'; $dlg.FileName = '{}'; if ($dlg.ShowDialog() -eq 'OK') {{ Write-Output $dlg.FileName }}",
                        default_filename
                    );
                    let output = std::process::Command::new("powershell")
                        .args(["-NoProfile", "-Sta", "-Command", &ps_script])
                        .creation_flags(0x08000000)
                        .output();
                    match output {
                        Ok(o) if o.status.success() => {
                            let path_str = String::from_utf8_lossy(&o.stdout).trim().to_string();
                            if !path_str.is_empty() {
                                Some(std::path::PathBuf::from(path_str))
                            } else {
                                None
                            }
                        }
                        _ => None,
                    }
                };

                #[cfg(not(target_os = "windows"))]
                let output_path: Option<std::path::PathBuf> = {
                    let output = std::process::Command::new("zenity")
                        .args([
                            "--file-selection",
                            "--save",
                            "--confirm-overwrite",
                            "--title=Exportar Perfil de Hardware",
                            &format!("--filename={}", default_filename),
                        ])
                        .output();
                    match output {
                        Ok(o) if o.status.success() => {
                            let path_str = String::from_utf8_lossy(&o.stdout).trim().to_string();
                            if !path_str.is_empty() {
                                Some(std::path::PathBuf::from(path_str))
                            } else {
                                None
                            }
                        }
                        _ => None,
                    }
                };

                if let Some(path) = output_path {
                    let res = sane_rec::profiles_manager::export_profile(&profile, &path);
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = ui_weak_bg.upgrade() {
                            match res {
                                Ok(_) => {
                                    show_toast(&ui, "save", &format!("Perfil exportado a {}", path.display()));
                                }
                                Err(e) => {
                                    show_toast(&ui, "warning", &format!("Error al exportar: {}", e));
                                }
                            }
                        }
                    });
                }
            });
        });
    }

    {
        let ui_weak = ui.as_weak();
        let engine_clone = local_engine.clone();
        let guard = dialog_open_guard.clone();
        let daemon_flag = daemon_running_flag.clone();
        ui.on_import_hardware_profile(move || {
            if guard
                .compare_exchange(
                    false,
                    true,
                    std::sync::atomic::Ordering::SeqCst,
                    std::sync::atomic::Ordering::SeqCst,
                )
                .is_err()
            {
                return;
            }
            let ui_weak_bg = ui_weak.clone();
            let engine_bg = engine_clone.clone();
            let guard_bg = guard.clone();
            let daemon_flag_bg = daemon_flag.clone();

            std::thread::spawn(move || {
                struct ResetDialogGuard(Arc<std::sync::atomic::AtomicBool>);
                impl Drop for ResetDialogGuard {
                    fn drop(&mut self) {
                        self.0.store(false, std::sync::atomic::Ordering::SeqCst);
                    }
                }
                let _raii_guard = ResetDialogGuard(guard_bg);

                #[cfg(target_os = "windows")]
                let input_path: Option<std::path::PathBuf> = {
                    use std::os::windows::process::CommandExt;
                    let ps_script = "Add-Type -AssemblyName System.Windows.Forms; $dlg = New-Object System.Windows.Forms.OpenFileDialog; $dlg.Title = 'Seleccionar Perfil de Hardware (.toml)'; $dlg.Filter = 'Archivos TOML (*.toml)|*.toml'; if ($dlg.ShowDialog() -eq 'OK') { Write-Output $dlg.FileName }";
                    let output = std::process::Command::new("powershell")
                        .args(["-NoProfile", "-Sta", "-Command", ps_script])
                        .creation_flags(0x08000000)
                        .output();
                    match output {
                        Ok(o) if o.status.success() => {
                            let path_str = String::from_utf8_lossy(&o.stdout).trim().to_string();
                            if !path_str.is_empty() {
                                Some(std::path::PathBuf::from(path_str))
                            } else {
                                None
                            }
                        }
                        _ => None,
                    }
                };

                #[cfg(not(target_os = "windows"))]
                let input_path: Option<std::path::PathBuf> = {
                    let output = std::process::Command::new("zenity")
                        .args([
                            "--file-selection",
                            "--title=Seleccionar Perfil de Hardware (.toml)",
                            "--file-filter=Archivos TOML (*.toml) | *.toml",
                        ])
                        .output();
                    match output {
                        Ok(o) if o.status.success() => {
                            let path_str = String::from_utf8_lossy(&o.stdout).trim().to_string();
                            if !path_str.is_empty() {
                                Some(std::path::PathBuf::from(path_str))
                            } else {
                                None
                            }
                        }
                        _ => None,
                    }
                };

                if let Some(path) = input_path {
                    let import_res = sane_rec::profiles_manager::import_profile(&path);
                    let _ = slint::invoke_from_event_loop(move || {
                        let Some(ui) = ui_weak_bg.upgrade() else { return; };
                        match import_res {
                            Ok(profile) => {
                                if let Some(ref eng) = engine_bg {
                                    let was_running = eng.is_running();
                                    let mut cfg = eng.config();
                                    cfg.video.codec = profile.codec.clone();
                                    cfg.video.preset = profile.preset.clone();
                                    cfg.video.crf = profile.crf;
                                    cfg.video.fps = profile.fps;
                                    cfg.video.scale = profile.resolution.clone();
                                    cfg.replay.max_memory_mb = profile.max_memory_mb as u32;
                                    cfg.profile.active_profile = "custom".to_string();
                                    cfg.profile.selected_hardware_profile = Some(profile.name.clone());
                                    let _ = cfg.save();
                                    eng.update_config(cfg);
                                    if !daemon_flag_bg.load(std::sync::atomic::Ordering::SeqCst) && was_running {
                                        let _ = eng.stop_replay();
                                        let _ = eng.start_replay();
                                    }
                                } else if let Ok(mut cfg) = Config::load() {
                                    cfg.video.codec = profile.codec.clone();
                                    cfg.video.preset = profile.preset.clone();
                                    cfg.video.crf = profile.crf;
                                    cfg.video.fps = profile.fps;
                                    cfg.video.scale = profile.resolution.clone();
                                    cfg.replay.max_memory_mb = profile.max_memory_mb as u32;
                                    cfg.profile.active_profile = "custom".to_string();
                                    cfg.profile.selected_hardware_profile = Some(profile.name.clone());
                                    let _ = cfg.save();
                                }
                                notify_daemon_reload_async(&daemon_flag_bg);
                                update_profiles_model(&ui);
                                ui.set_selected_profile_name(profile.name.clone().into());
                                ui.set_active_system_profile(profile.name.clone().into());
                                ui.set_custom_codec(profile.codec.clone().into());
                                ui.set_custom_preset(profile.preset.clone().into());
                                ui.set_custom_crf(profile.crf as i32);
                                ui.set_max_memory_mb(profile.max_memory_mb as i32);
                                ui.set_selected_fps(profile.fps as i32);
                                ui.set_selected_resolution(profile.resolution.clone().into());
                                ui.set_audio_track_mode(profile.audio_track_mode as i32);
                                ui.set_active_profile("custom".into());
                                ui.set_custom_section_expanded(true);
                                show_toast(&ui, "check", &format!("Perfil '{}' importado exitosamente", profile.name));
                            }
                            Err(e) => {
                                show_toast(&ui, "warning", &format!("Error al importar perfil: {}", e));
                            }
                        }
                    });
                }
            });
        });
    }

    {
        let ui_weak = ui.as_weak();
        ui.on_refresh_hardware_profiles(move || {
            if let Some(ui) = ui_weak.upgrade() {
                update_profiles_model(&ui);
                show_toast(&ui, "refresh", "Lista de perfiles actualizada");
            }
        });
    }

    // -------------------------------------------------------------------------
    // Motor de Temas Reactivo y Temas de la Comunidad (~/.config/sane-rec/themes/)
    // -------------------------------------------------------------------------
    {
        let ui_weak = ui.as_weak();
        let engine_clone = local_engine.clone();
        ui.on_select_theme(move |theme_str| {
            let Some(ui) = ui_weak.upgrade() else { return; };
            let theme_id = theme_str.trim().to_string();

            let mut updated_cfg = if let Some(ref eng) = engine_clone {
                eng.config()
            } else {
                Config::load().unwrap_or_default()
            };

            updated_cfg.ui.theme = theme_id.clone();
            if theme_id == "custom" && updated_cfg.ui.custom_theme_name.is_none() {
                let available = sane_rec::list_community_themes();
                updated_cfg.ui.custom_theme_name = available
                    .first()
                    .cloned()
                    .or_else(|| Some("Community-Cyberpunk".to_string()));
            }

            let _ = updated_cfg.save();
            if let Some(ref eng) = engine_clone {
                eng.update_config(updated_cfg.clone());
            }

            apply_theme_to_ui(&ui, &updated_cfg);

            let label = match theme_id.as_str() {
                "dark" => "Sane Dark",
                "light" => "Sane Light",
                "oled" => "OLED Pitch Black",
                "minecraft" => "Minecraft",
                "fortnite" => "Fortnite",
                "rutaahorro" => "RutaAhorro (Día)",
                "rutaahorro-dark" => "RutaAhorro (Noche)",
                "custom" => updated_cfg
                    .ui
                    .custom_theme_name
                    .as_deref()
                    .unwrap_or("Tema de la Comunidad"),
                other => other,
            };
            show_toast(&ui, "tune", &format!("Tema aplicado: {}", label));
        });
    }

    {
        let ui_weak = ui.as_weak();
        let engine_clone = local_engine.clone();
        ui.on_select_community_theme(move |name_str| {
            let Some(ui) = ui_weak.upgrade() else { return; };
            let name = name_str.trim().to_string();
            if name.is_empty() {
                return;
            }

            let mut updated_cfg = if let Some(ref eng) = engine_clone {
                eng.config()
            } else {
                Config::load().unwrap_or_default()
            };

            updated_cfg.ui.theme = "custom".to_string();
            updated_cfg.ui.custom_theme_name = Some(name.clone());
            let _ = updated_cfg.save();
            if let Some(ref eng) = engine_clone {
                eng.update_config(updated_cfg.clone());
            }

            apply_theme_to_ui(&ui, &updated_cfg);
            show_toast(&ui, "tune", &format!("Tema de la comunidad: {}", name));
        });
    }

    {
        let ui_weak = ui.as_weak();
        let engine_clone = local_engine.clone();
        ui.on_dismiss_welcome(move |dont_show_again| {
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_welcome_modal_open(false);
            }
            if dont_show_again {
                if let Some(ref eng) = engine_clone {
                    let mut cfg = eng.config();
                    cfg.ui.seen_welcome_version = env!("CARGO_PKG_VERSION").to_string();
                    let _ = cfg.save();
                    eng.update_config(cfg);
                } else if let Ok(mut cfg) = Config::load() {
                    cfg.ui.seen_welcome_version = env!("CARGO_PKG_VERSION").to_string();
                    let _ = cfg.save();
                }
            }
        });
    }

    // -------------------------------------------------------------------------
    // Auto-actualizador: Verificación no bloqueante y 1-clic update
    // -------------------------------------------------------------------------
    {
        let ui_weak = ui.as_weak();
        std::thread::spawn(move || {
            if let Some(info) = sane_rec::updater::check_for_updates() {
                let cleaned_notes = sane_rec::clean_changelog_markdown(&info.body);
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = ui_weak.upgrade() {
                        ui.set_update_version(info.version.into());
                        ui.set_update_release_notes(cleaned_notes.into());
                        ui.set_has_update(true);
                    }
                });
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        ui.on_trigger_update(move || {
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_is_updating(true);
                show_toast(&ui, "rocket", "Descargando e instalando actualización...");
            }
            let ui_weak2 = ui_weak.clone();
            std::thread::spawn(move || {
                let res = sane_rec::updater::perform_update();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = ui_weak2.upgrade() {
                        ui.set_is_updating(false);
                        match res {
                            Ok(v) => {
                                ui.set_has_update(false);
                                show_toast(&ui, "check", &format!("¡Actualizado a {}! Reinicia la app para aplicar cambios.", v));
                            }
                            Err(e) => {
                                show_toast(&ui, "warning", &format!("Error al actualizar: {}", e));
                            }
                        }
                    }
                });
            });
        });
    }

    // -------------------------------------------------------------------------
    // Modo Doble Clip & Compresor Discord
    // -------------------------------------------------------------------------
    {
        let ui_weak = ui.as_weak();
        let engine_clone = local_engine.clone();
        let daemon_flag = daemon_running_flag.clone();
        ui.on_toggle_dual_clip(move |enabled| {
            if let Some(ref eng) = engine_clone {
                let mut cfg = eng.config();
                cfg.storage.dual_clip = enabled;
                let _ = cfg.save();
                eng.update_config(cfg);
            } else if let Ok(mut cfg) = Config::load() {
                cfg.storage.dual_clip = enabled;
                let _ = cfg.save();
            }
            notify_daemon_reload_async(&daemon_flag);

            if let Some(ui) = ui_weak.upgrade() {
                ui.set_dual_clip(enabled);
                let msg = if enabled {
                    "Modo Doble Clip activado (copia Discord automática)"
                } else {
                    "Modo Doble Clip desactivado"
                };
                show_toast(&ui, "chat", msg);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let engine_clone = local_engine.clone();
        let daemon_flag = daemon_running_flag.clone();
        ui.on_toggle_benchmark_mode(move |enabled| {
            if let Some(ref eng) = engine_clone {
                let mut cfg = eng.config();
                cfg.storage.benchmark_mode = enabled;
                let _ = cfg.save();
                eng.update_config(cfg);
            } else if let Ok(mut cfg) = Config::load() {
                cfg.storage.benchmark_mode = enabled;
                let _ = cfg.save();
            }
            notify_daemon_reload_async(&daemon_flag);

            if let Some(ui) = ui_weak.upgrade() {
                ui.set_benchmark_mode(enabled);
                let msg = if enabled {
                    "Modo Benchmark activado: Generará .benchmark.txt al grabar/guardar"
                } else {
                    "Modo Benchmark desactivado"
                };
                show_toast(&ui, "bolt", msg);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let engine_clone = local_engine.clone();
        ui.on_toggle_performance_mode(move |enabled| {
            if let Some(ref eng) = engine_clone {
                let mut cfg = eng.config();
                cfg.ui.performance_mode = enabled;
                let _ = cfg.save();
                eng.update_config(cfg);
            } else if let Ok(mut cfg) = Config::load() {
                cfg.ui.performance_mode = enabled;
                let _ = cfg.save();
            }

            if let Some(ui) = ui_weak.upgrade() {
                ui.set_performance_mode(enabled);
                ui.global::<Theme>().set_performance_mode(enabled);
                let msg = if enabled {
                    "Modo rendimiento activado. Reinicia sane-rec para aplicarlo."
                } else {
                    "Modo rendimiento desactivado. Reinicia sane-rec para volver al modo normal."
                };
                show_toast(&ui, "bolt", msg);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let tray_weak = tray.as_weak();
        let tray_active_cb = tray_active.clone();
        let engine_clone = local_engine.clone();
        ui.on_toggle_minimize_to_tray(move |enabled| {
            tray_active_cb.store(enabled, std::sync::atomic::Ordering::SeqCst);
            if let Some(ref eng) = engine_clone {
                let mut cfg = eng.config();
                cfg.ui.minimize_to_tray = enabled;
                let _ = cfg.save();
                eng.update_config(cfg);
            } else if let Ok(mut cfg) = Config::load() {
                cfg.ui.minimize_to_tray = enabled;
                let _ = cfg.save();
            }

            if let Some(t) = tray_weak.upgrade() {
                t.set_tray_visible(enabled);
            }
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_minimize_to_tray(enabled);
                let msg = if enabled {
                    "Minimizar a la bandeja activado."
                } else {
                    "Minimizar a la bandeja desactivado."
                };
                show_toast(&ui, "info", msg);
            }
        });

        let ui_weak_tray = ui.as_weak();
        tray.on_open_window(move || {
            if let Some(ui) = ui_weak_tray.upgrade() {
                let _ = ui.show();
                ui.window().request_redraw();
            }
        });
        tray.on_save_clip(|| {
            std::thread::spawn(|| {
                let _ = ipc::send_command_sync("save");
            });
        });
        tray.on_toggle_replay(|| {
            std::thread::spawn(|| {
                let _ = ipc::send_command_sync("toggle_replay");
            });
        });
        tray.on_toggle_recording(|| {
            std::thread::spawn(|| {
                let _ = ipc::send_command_sync("record_toggle");
            });
        });
        tray.on_quit(|| {
            let _ = slint::quit_event_loop();
        });
    }

    {
        let ui_weak = ui.as_weak();
        let engine_clone = local_engine.clone();
        let daemon_flag = daemon_running_flag.clone();
        ui.on_select_watermark_mode(move |mode| {
            let mode_str = match mode.as_str() {
                "discord" => "discord",
                "all" => "all",
                _ => "off",
            };
            if let Some(ref eng) = engine_clone {
                let mut cfg = eng.config();
                cfg.video.watermark_mode = mode_str.to_string();
                let _ = cfg.save();
                eng.update_config(cfg);
            } else if let Ok(mut cfg) = Config::load() {
                cfg.video.watermark_mode = mode_str.to_string();
                let _ = cfg.save();
            }
            notify_daemon_reload_async(&daemon_flag);

            if let Some(ui) = ui_weak.upgrade() {
                ui.set_watermark_mode(mode_str.into());
            }
        });
    }

    ui.on_open_logs_folder(move || {
        std::thread::spawn(move || {
            let dir = sane_rec::crash_handler::get_crash_log_path()
                .parent()
                .map(|p| p.to_path_buf())
                .unwrap_or_else(|| PathBuf::from("."));
            let _ = std::fs::create_dir_all(&dir);
            #[cfg(target_os = "windows")]
            let _ = sane_rec::discovery::new_hidden_command("explorer").arg(&dir).spawn();
            #[cfg(not(target_os = "windows"))]
            let _ = std::process::Command::new("xdg-open").arg(&dir).spawn();
        });
    });

    ui.on_open_github_repo(move || {
        std::thread::spawn(move || {
            const REPO_URL: &str = "https://github.com/RCarrascoO/sane-rec";
            #[cfg(target_os = "windows")]
            let _ = sane_rec::discovery::new_hidden_command("cmd")
                .args(["/C", "start", "", REPO_URL])
                .spawn();
            #[cfg(not(target_os = "windows"))]
            let _ = std::process::Command::new("xdg-open").arg(REPO_URL).spawn();
        });
    });

    {
        let ui_weak = ui.as_weak();
        let engine_clone = local_engine.clone();
        let daemon_flag = daemon_running_flag.clone();
        ui.on_set_discord_target_mb(move |target_mb| {
            let mb = target_mb.max(1) as u32;
            if let Some(ref eng) = engine_clone {
                let mut cfg = eng.config();
                cfg.storage.discord_target_mb = mb;
                let _ = cfg.save();
                eng.update_config(cfg);
            } else if let Ok(mut cfg) = Config::load() {
                cfg.storage.discord_target_mb = mb;
                let _ = cfg.save();
            }
            notify_daemon_reload_async(&daemon_flag);

            if let Some(ui) = ui_weak.upgrade() {
                ui.set_discord_target_mb(mb as i32);
                show_toast(&ui, "chat", &format!("Límite para Discord fijado a {} MB", mb));
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let engine_clone = local_engine.clone();
        let out_dir_clone = config.storage.output_dir.clone();
        ui.on_compress_clip_for_discord(move |path_str| {
            let path = PathBuf::from(path_str.as_str());
            let target_mb = Config::load()
                .map(|c| c.storage.discord_target_mb)
                .unwrap_or_else(|_| {
                    if let Some(ref eng) = engine_clone {
                        eng.config().storage.discord_target_mb
                    } else {
                        10
                    }
                });

            if let Some(ui) = ui_weak.upgrade() {
                show_toast(&ui, "chat", "Generando versión optimizada para Discord...");
            }

            let ui_weak_bg = ui_weak.clone();
            let target_dir = resolve_active_output_dir(&engine_clone, &out_dir_clone);

            std::thread::spawn(move || {
                let out_path = sane_rec::get_discord_clip_path(&path);
                match sane_rec::compress_to_target_size(&path, &out_path, target_mb as f64) {
                    Ok(out) => {
                        let size_mb = out
                            .metadata()
                            .map(|m| (m.len() as f64) / (1024.0 * 1024.0))
                            .unwrap_or(0.0);
                        #[allow(unused_variables)]
                        let filename = out
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("clip_discord.mp4");

                        #[cfg(not(target_os = "windows"))]
                        {
                            let _ = notify_rust::Notification::new()
                                .appname("sane-rec")
                                .summary("Versión Discord Lista")
                                .body(&format!("Guardado: {}\nPeso: {:.1} MB", filename, size_mb))
                                .icon("video-x-generic")
                                .show();
                        }

                        sane_rec::engine::play_feedback_sound("message");
                        copy_file_to_clipboard(&out);

                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(ui) = ui_weak_bg.upgrade() {
                                update_gallery_model(&ui, &target_dir);
                                show_toast(&ui, "chat", &format!("Clip Discord listo: {:.1} MB (Copiado)", size_mb));
                            }
                        });
                    }
                    Err(e) => {
                        sane_rec::crash_handler::write_crash_report("Error al comprimir clip para Discord", &e);
                    }
                }
            });
        });
    }

    // Inicia monitor de picos de audio en tiempo real para calibración visual (VU meter)
    let audio_monitor = if perf_mode {
        None
    } else {
        let mon = std::sync::Arc::new(sane_rec::AudioPeakMonitor::new(None, None));
        if start_hidden {
            mon.set_paused(true);
        }
        Some(mon)
    };

    // Temporizador Slint para actualizar métricas en vivo y medidores VU.
    // Solo redibuja picos de audio cuando el usuario está en la pestaña Audio (active_view == 2)
    // y el valor cambió > 0.008, evitando que MSI Afterburner / RivaTuner (RTSS) enganche a sane-rec como juego 3D activo.
    {
        let snapshot = status_snapshot.clone();
        let replay_toggling = replay_toggling.clone();
        let epoch_counter = status_epoch.clone();
        let engine = local_engine.clone();
        let daemon_flag = daemon_running_flag.clone();
        let vis_flag = window_visible_flag.clone();
        let status_thread_interval_ms = if perf_mode { 1000 } else { 500 };
        std::thread::spawn(move || loop {
            let epoch = epoch_counter.load(std::sync::atomic::Ordering::SeqCst);
            let is_daemon = daemon_flag.load(std::sync::atomic::Ordering::SeqCst);
            let status = if is_daemon {
                ipc::send_command_sync("status")
                    .ok()
                    .and_then(|resp| resp.data)
                    .and_then(|data| serde_json::from_value::<EngineStatus>(data).ok())
            } else {
                engine.as_ref().map(|eng| eng.get_status())
            };
            let idle_hidden = !is_daemon
                && !vis_flag.load(std::sync::atomic::Ordering::Relaxed)
                && status.as_ref().is_some_and(|s| !s.is_running && !s.is_recording);
            if !replay_toggling.load(std::sync::atomic::Ordering::SeqCst) {
                if let Ok(mut current) = snapshot.lock() {
                    if is_daemon && status.is_none() {
                        *current = None;
                    } else if epoch == epoch_counter.load(std::sync::atomic::Ordering::SeqCst) {
                        *current = status;
                    }
                }
            }
            let sleep_ms = if idle_hidden { 1500 } else { status_thread_interval_ms };
            std::thread::sleep(std::time::Duration::from_millis(sleep_ms));
        });
    }

    let _timer = {
        let ui_weak = ui.as_weak();
        #[cfg(target_os = "windows")]
        let engine_clone = local_engine.clone();
        let audio_mon_clone = audio_monitor.clone();
        #[cfg(target_os = "windows")]
        let daemon_flag = daemon_running_flag.clone();
        let status_snapshot = status_snapshot.clone();
        let replay_toggling = replay_toggling.clone();
        let timer = slint::Timer::default();
        let mut ticks: u32 = 0;
        let mut last_sys_peak: f32 = -1.0;
        let mut last_mic_peak: f32 = -1.0;
        let mut last_is_running: Option<bool> = None;
        let mut last_is_recording: Option<bool> = None;
        let mut last_max_memory_mb: Option<i32> = None;
        let mut last_ram_usage = String::new();
        let mut last_buffer_status = String::new();
        let mut last_recording_time = String::new();
        #[cfg(target_os = "windows")]
        let watchdog_busy = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let status_epoch = status_epoch.clone();
        let timer_interval_ms = if perf_mode { 1000 } else { 66 };
        let status_tick_mod = if perf_mode { 1 } else { 8 };
        let tray_weak_timer = tray.as_weak();
        let vis_flag_timer = window_visible_flag.clone();
        let mut last_window_active: Option<bool> = None;
        timer.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(timer_interval_ms),
            move || {
                let Some(ui) = ui_weak.upgrade() else {
                    return;
                };
                let window_visible = ui.window().is_visible();
                let window_active = window_visible && !ui.window().is_minimized();
                vis_flag_timer.store(window_active, std::sync::atomic::Ordering::Relaxed);
                if last_window_active != Some(window_active) {
                    last_window_active = Some(window_active);
                    if let Some(ref audio_mon) = audio_mon_clone {
                        audio_mon.set_paused(!window_active);
                    }
                }

                // Actualiza VU meters en Inicio (active_view == 0) o con el modal de audio abierto.
                // Solo dispara set_* si cambió > 0.006 (en silencio = 0 redibujos, anti-RTSS).
                if window_active && (ui.get_active_view() == 0 || ui.get_audio_modal_open()) {
                    if let Some(ref audio_mon) = audio_mon_clone {
                        let sys_peak = audio_mon.system_peak();
                        let mic_peak = audio_mon.mic_peak();
                        if (sys_peak - last_sys_peak).abs() > 0.006 {
                            ui.set_system_volume_peak(sys_peak);
                            last_sys_peak = sys_peak;
                        }
                        if (mic_peak - last_mic_peak).abs() > 0.006 {
                            ui.set_mic_volume_peak(mic_peak);
                            last_mic_peak = mic_peak;
                        }
                    }
                }

                ticks += 1;
                // Cada 500ms consulta el estado del motor y actualiza contadores
                if ticks % status_tick_mod == 0 {
                    let epoch = status_epoch.load(std::sync::atomic::Ordering::SeqCst);
                    let status_opt = status_snapshot.lock().ok().and_then(|status| status.clone());

                    if let Some(ref status) = status_opt {
                        if let Some(t) = tray_weak_timer.upgrade() {
                            t.set_replay_active(status.is_running);
                            t.set_recording(status.is_recording);
                        }
                    }

                    if window_active
                        && !replay_toggling.load(std::sync::atomic::Ordering::SeqCst)
                        && epoch == status_epoch.load(std::sync::atomic::Ordering::SeqCst)
                    {
                        if let Some(status) = status_opt {
                        if last_is_running != Some(status.is_running) {
                            last_is_running = Some(status.is_running);
                            ui.set_is_running(status.is_running);
                        }
                        if last_is_recording != Some(status.is_recording) {
                            last_is_recording = Some(status.is_recording);
                            ui.set_is_recording(status.is_recording);
                        }
                        let max_memory_mb = status.max_memory_mb as i32;
                        if last_max_memory_mb != Some(max_memory_mb) {
                            last_max_memory_mb = Some(max_memory_mb);
                            ui.set_max_memory_mb(max_memory_mb);
                        }
                        let ram_usage = format!("~{:.1} MB", status.ram_usage_mb);
                        if last_ram_usage != ram_usage {
                            ui.set_ram_usage(ram_usage.as_str().into());
                            last_ram_usage = ram_usage;
                        }
                        let buf_text = if status.is_running {
                            format!(
                                "Búfer Activo ({}s / {}s)",
                                status.current_buffer_secs, status.duration_secs
                            )
                        } else {
                            "Detenido".to_string()
                        };
                        if last_buffer_status != buf_text {
                            ui.set_buffer_status(buf_text.as_str().into());
                            last_buffer_status = buf_text;
                        }

                        // Actualización dinámica del contador de tiempo de grabación continua
                        let time_str = if status.is_recording {
                            let s = status.recording_elapsed_secs;
                            if s >= 3600 {
                                format!("{:02}:{:02}:{:02}", s / 3600, (s % 3600) / 60, s % 60)
                            } else {
                                format!("{:02}:{:02}", s / 60, s % 60)
                            }
                        } else {
                            "00:00".to_string()
                        };
                        if last_recording_time != time_str {
                            ui.set_recording_time(time_str.as_str().into());
                            last_recording_time = time_str;
                        }
                    }
                    }

                    #[cfg(target_os = "windows")]
                    {
                        let is_daemon = daemon_flag.load(std::sync::atomic::Ordering::SeqCst);
                        if !is_daemon {
                            if let Some(ref eng) = engine_clone {
                                if eng.win_video_stale() {
                                    if !watchdog_busy.load(std::sync::atomic::Ordering::SeqCst) {
                                        watchdog_busy.store(true, std::sync::atomic::Ordering::SeqCst);
                                        let eng_clone = eng.clone();
                                        let busy_clone = watchdog_busy.clone();
                                        std::thread::spawn(move || {
                                            let _ = eng_clone.stop_replay();
                                            let _ = eng_clone.start_replay();
                                            busy_clone.store(false, std::sync::atomic::Ordering::SeqCst);
                                        });
                                    }
                                }
                            }
                        }
                    }
                }
                if !window_active { return; }
            },
        );
        timer
    };

    if !start_hidden {
        ui.show()?;
    }
    slint::run_event_loop_until_quit()?;
    drop(tray);
    clip_player.stop();
    // Cierre limpio del motor local (nunca tocar módulos de un daemon externo)
    if !daemon_running_flag.load(std::sync::atomic::Ordering::SeqCst) {
        if let Some(ref eng) = local_engine {
            if eng.is_recording() {
                let _ = eng.stop_continuous_recording();
            }
            if eng.is_running() {
                let _ = eng.stop_replay();
            }
        }
        #[cfg(target_os = "linux")]
        {
            let _ = std::fs::remove_file(ipc::socket_path());
        }
    }
    Ok(())
}

/// Aplica la lista de pantallas descubiertas a la UI Slint.
fn apply_screens_to_ui(ui: &AppWindow, outputs: &[sane_rec::OutputInfo], cfg: &Config) {
    if !outputs.is_empty() {
        ui.set_selected_screen(cfg.video.target.clone().into());
        if cfg.video.scale.is_empty() || cfg.video.scale == "none" {
            ui.set_selected_resolution("Nativa (100%)".into());
        } else {
            ui.set_selected_resolution(cfg.video.scale.clone().into());
        }
        let entries: Vec<OutputEntry> = outputs
            .iter()
            .map(|o| {
                let badge = if o.is_current { "Principal" } else { "Conectado" };
                let res = if o.width > 0 && o.height > 0 {
                    format!("{}x{}", o.width, o.height)
                } else {
                    "1920x1080".to_string()
                };
                OutputEntry {
                    name: o.name.clone().into(),
                    description: o.description.clone().into(),
                    badge: badge.into(),
                    resolution: res.into(),
                }
            })
            .collect();
        ui.set_available_screens(std::rc::Rc::new(slint::VecModel::from(entries)).into());
    }
}

/// Actualiza las pantallas disponibles leyendo las salidas con discovery.
#[allow(dead_code)]
fn update_screens_model(ui: &AppWindow) {
    let outputs = sane_rec::get_connected_outputs();
    let cfg = Config::load().unwrap_or_default();
    apply_screens_to_ui(ui, &outputs, &cfg);
}

/// Aplica la lista de ventanas descubiertas a la UI Slint.
fn apply_windows_to_ui(ui: &AppWindow, windows: Vec<sane_rec::WindowInfo>) {
    if !windows.is_empty() {
        let entries: Vec<WindowEntry> = windows
            .into_iter()
            .map(|w| {
                let badge = if w.is_focused { "Enfocada" } else { "Ventana" };
                WindowEntry {
                    id: w.id as i32,
                    title: w.title.into(),
                    app_id: w.app_id.into(),
                    badge: badge.into(),
                }
            })
            .collect();
        ui.set_available_windows(std::rc::Rc::new(slint::VecModel::from(entries)).into());
    }
}

/// Actualiza la lista de ventanas activas detectadas en el compositor.
fn update_windows_model(ui: &AppWindow) {
    let windows = sane_rec::get_open_windows();
    apply_windows_to_ui(ui, windows);
}

/// Aplica las opciones de salida y micrófonos descubiertos a la UI Slint.
fn apply_audio_devices_to_ui(
    ui: &AppWindow,
    monitors: Vec<sane_rec::AudioDeviceInfo>,
    microphones: Vec<sane_rec::AudioDeviceInfo>,
) {
    if !monitors.is_empty() {
        let sink_entries: Vec<AudioDeviceEntry> = monitors
            .iter()
            .map(|m| {
                let badge = if m.is_default { "Por defecto" } else { "Salida" };
                AudioDeviceEntry {
                    name: m.name.clone().into(),
                    description: m.description.clone().into(),
                    badge: badge.into(),
                    is_default: m.is_default,
                }
            })
            .collect();
        ui.set_available_sinks(std::rc::Rc::new(slint::VecModel::from(sink_entries)).into());

        let default_sink = monitors.iter().find(|m| m.is_default).unwrap_or(&monitors[0]);
        ui.set_audio_sink(default_sink.description.clone().into());
    } else {
        ui.set_audio_sink("Audio del sistema (Predeterminado)".into());
    }

    let mut mic_entries: Vec<AudioDeviceEntry> = microphones
        .iter()
        .map(|m| {
            let badge = if m.is_default { "Por defecto" } else { "Entrada" };
            AudioDeviceEntry {
                name: m.name.clone().into(),
                description: m.description.clone().into(),
                badge: badge.into(),
                is_default: m.is_default,
            }
        })
        .collect();

    mic_entries.push(AudioDeviceEntry {
        name: "Desactivado".into(),
        description: "Desactivado (Solo audio de juego)".into(),
        badge: "Mudo".into(),
        is_default: false,
    });
    ui.set_available_mics(std::rc::Rc::new(slint::VecModel::from(mic_entries)).into());

    if let Some(first_mic) = microphones.iter().find(|m| m.is_default).or_else(|| microphones.first()) {
        ui.set_audio_mic_source(first_mic.description.clone().into());
    } else {
        ui.set_audio_mic_source("Micrófono predeterminado".into());
    }
}

/// Actualiza las opciones de salida y micrófonos disponibles en PipeWire / PulseAudio / WASAPI.
#[allow(dead_code)]
fn update_audio_devices_model(ui: &AppWindow) {
    let (monitors, microphones) = sane_rec::get_audio_devices();
    apply_audio_devices_to_ui(ui, monitors, microphones);
}

/// Muestra un banner flotante Toast interactivo en la interfaz por 3.5 segundos.
fn show_toast(ui: &AppWindow, icon: &str, message: &str) {
    ui.set_toast_icon(icon.into());
    ui.set_toast_message(message.into());
    ui.set_toast_visible(true);
    let ui_weak = ui.as_weak();
    slint::Timer::single_shot(std::time::Duration::from_millis(3500), move || {
        if let Some(ui) = ui_weak.upgrade() {
            ui.set_toast_visible(false);
        }
    });
}

/// Obtiene la duración real del clip de video formateada como MM:SS usando ffprobe sin ventanas CMD emergentes.
fn get_clip_duration_str(path: &std::path::Path) -> String {
    let ffprobe_bin = sane_rec::resolve_binary("ffprobe");
    let mut cmd = std::process::Command::new(ffprobe_bin);
    cmd.args([
        "-v",
        "error",
        "-show_entries",
        "format=duration",
        "-of",
        "default=noprint_wrappers=1:nokey=1",
    ])
    .arg(path);

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }

    let output = cmd.output();

    if let Ok(out) = output {
        if out.status.success() {
            let s = String::from_utf8_lossy(&out.stdout);
            if let Ok(secs) = s.trim().parse::<f64>() {
                let total_secs = secs.round() as u64;
                let mins = total_secs / 60;
                let rem_secs = total_secs % 60;
                return format!("{:02}:{:02}", mins, rem_secs);
            }
        }
    }
    "00:30".to_string()
}

fn duration_cache() -> &'static std::sync::Mutex<std::collections::HashMap<PathBuf, String>> {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<PathBuf, String>>> =
        std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

fn thumbnail_cache() -> &'static std::sync::Mutex<std::collections::HashMap<PathBuf, Option<sane_rec::thumbnails::ClipThumbData>>> {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<PathBuf, Option<sane_rec::thumbnails::ClipThumbData>>>> =
        std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

fn rgb_to_slint_image(rgb: &[u8], width: u32, height: u32) -> slint::Image {
    let expected = (width as usize) * (height as usize) * 3;
    if width == 0 || height == 0 || rgb.len() < expected {
        return slint::Image::default();
    }
    let buf = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::clone_from_slice(&rgb[..expected], width, height);
    slint::Image::from_rgb8(buf)
}

/// Actualiza el modelo de clips de la galería leyendo únicamente metadatos de archivos (<2ms)
/// y calculando duraciones + miniaturas RGB24 en RAM en segundo plano con caché.
fn update_gallery_model(ui: &AppWindow, output_dir: &std::path::Path) {
    let clips = sane_rec::get_recent_clips(output_dir);
    if clips.is_empty() {
        ui.set_gallery_clips(std::rc::Rc::new(slint::VecModel::default()).into());
        ui.set_discord_clips(std::rc::Rc::new(slint::VecModel::default()).into());
        ui.set_recent_clips(std::rc::Rc::new(slint::VecModel::default()).into());
        ui.set_has_ambient_backdrop(false);
        return;
    }

    let first_clip_path = clips[0].path.clone();
    let mut missing_paths: Vec<PathBuf> = Vec::new();
    let mut missing_thumbs: Vec<PathBuf> = Vec::new();
    let mut cached_first_thumb: Option<sane_rec::thumbnails::ClipThumbData> = None;

    let entries: Vec<ClipEntry> = {
        let cache_guard = duration_cache().lock().ok();
        let thumb_guard = thumbnail_cache().lock().ok();
        clips
            .into_iter()
            .enumerate()
            .map(|(idx, c)| {
                let date_str = c
                    .modified
                    .map(|t| {
                        let dt: chrono::DateTime<chrono::Local> = t.into();
                        dt.format("%d %b %H:%M").to_string()
                    })
                    .unwrap_or_else(|| "Reciente".into());

                let cached_dur = cache_guard
                    .as_ref()
                    .and_then(|map| map.get(&c.path).cloned());
                let duration_text = if let Some(dur) = cached_dur {
                    dur
                } else {
                    missing_paths.push(c.path.clone());
                    "...".to_string()
                };

                let (has_thumbnail, thumbnail) = match thumb_guard
                    .as_ref()
                    .and_then(|map| map.get(&c.path))
                {
                    Some(Some(data)) => {
                        if idx == 0 {
                            cached_first_thumb = Some(data.clone());
                        }
                        (true, rgb_to_slint_image(&data.rgb, data.width, data.height))
                    }
                    Some(None) => (false, slint::Image::default()),
                    None => {
                        if idx < 12 {
                            missing_thumbs.push(c.path.clone());
                        }
                        (false, slint::Image::default())
                    }
                };
                let is_discord = c.name.contains("_discord");

                ClipEntry {
                    filename: c.name.into(),
                    file_size: format!("{:.1} MB", c.size_mb).into(),
                    date_text: date_str.into(),
                    duration_text: duration_text.into(),
                    filepath: c.path.to_string_lossy().to_string().into(),
                    is_discord,
                    has_thumbnail,
                    thumbnail,
                }
            })
            .collect()
    };

    if let Some(ref data) = cached_first_thumb {
        let amb = sane_rec::thumbnails::make_ambient_rgb(
            &data.rgb,
            data.width,
            data.height,
            sane_rec::thumbnails::AMBIENT_W,
            sane_rec::thumbnails::AMBIENT_H,
        );
        ui.set_ambient_backdrop(rgb_to_slint_image(
            &amb,
            sane_rec::thumbnails::AMBIENT_W,
            sane_rec::thumbnails::AMBIENT_H,
        ));
        ui.set_has_ambient_backdrop(true);
    }

    let recent_entries: Vec<ClipEntry> = entries.iter().take(5).cloned().collect();
    let discord_entries: Vec<ClipEntry> = entries.iter().filter(|c| c.is_discord).cloned().collect();
    ui.set_gallery_clips(std::rc::Rc::new(slint::VecModel::from(entries.clone())).into());
    ui.set_discord_clips(std::rc::Rc::new(slint::VecModel::from(discord_entries)).into());
    ui.set_recent_clips(std::rc::Rc::new(slint::VecModel::from(recent_entries)).into());

    if !missing_paths.is_empty() {
        let ui_weak = ui.as_weak();
        std::thread::spawn(move || {
            for path in missing_paths {
                let dur = get_clip_duration_str(&path);
                if let Ok(mut map) = duration_cache().lock() {
                    map.insert(path.clone(), dur.clone());
                }
                let path_str = path.to_string_lossy().to_string();
                let ui_weak_step = ui_weak.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = ui_weak_step.upgrade() {
                        use slint::Model;
                        let gallery = ui.get_gallery_clips();
                        for i in 0..gallery.row_count() {
                            if let Some(mut item) = gallery.row_data(i) {
                                if item.filepath.as_str() == path_str {
                                    item.duration_text = dur.clone().into();
                                    gallery.set_row_data(i, item);
                                }
                            }
                        }
                        let recent = ui.get_recent_clips();
                        for i in 0..recent.row_count() {
                            if let Some(mut item) = recent.row_data(i) {
                                if item.filepath.as_str() == path_str {
                                    item.duration_text = dur.clone().into();
                                    recent.set_row_data(i, item);
                                }
                            }
                        }
                        let discord = ui.get_discord_clips();
                        for i in 0..discord.row_count() {
                            if let Some(mut item) = discord.row_data(i) {
                                if item.filepath.as_str() == path_str {
                                    item.duration_text = dur.clone().into();
                                    discord.set_row_data(i, item);
                                }
                            }
                        }
                    }
                });
            }
        });
    }

    if !missing_thumbs.is_empty() {
        let ui_weak = ui.as_weak();
        std::thread::spawn(move || {
            for path in missing_thumbs {
                let extracted = sane_rec::thumbnails::extract_clip_thumbnail(
                    &path,
                    sane_rec::thumbnails::THUMB_W,
                    sane_rec::thumbnails::THUMB_H,
                );
                if let Ok(mut map) = thumbnail_cache().lock() {
                    map.insert(path.clone(), extracted.clone());
                }
                let Some(data) = extracted else {
                    continue;
                };
                let is_first = path == first_clip_path;
                let amb_rgb = if is_first {
                    Some(sane_rec::thumbnails::make_ambient_rgb(
                        &data.rgb,
                        data.width,
                        data.height,
                        sane_rec::thumbnails::AMBIENT_W,
                        sane_rec::thumbnails::AMBIENT_H,
                    ))
                } else {
                    None
                };
                let path_str = path.to_string_lossy().to_string();
                let ui_weak_step = ui_weak.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = ui_weak_step.upgrade() {
                        use slint::Model;
                        let thumb_img = rgb_to_slint_image(&data.rgb, data.width, data.height);
                        if let Some(amb) = amb_rgb {
                            ui.set_ambient_backdrop(rgb_to_slint_image(
                                &amb,
                                sane_rec::thumbnails::AMBIENT_W,
                                sane_rec::thumbnails::AMBIENT_H,
                            ));
                            ui.set_has_ambient_backdrop(true);
                        }
                        for model in [ui.get_gallery_clips(), ui.get_recent_clips(), ui.get_discord_clips()] {
                            for i in 0..model.row_count() {
                                if let Some(mut item) = model.row_data(i) {
                                    if item.filepath.as_str() == path_str {
                                        item.has_thumbnail = true;
                                        item.thumbnail = thumb_img.clone();
                                        model.set_row_data(i, item);
                                    }
                                }
                            }
                        }
                    }
                });
            }
        });
    }
}

/// Copia la ruta de un archivo de vídeo al portapapeles del sistema (wl-copy en Linux / Set-Clipboard en Windows).
#[allow(dead_code)]
fn copy_file_to_clipboard(path: &std::path::Path) {
    #[cfg(target_os = "linux")]
    {
        let path_str = path.to_string_lossy();
        let _ = std::process::Command::new("wl-copy")
            .arg(path_str.as_ref())
            .spawn();
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        let path_str = path.to_string_lossy().to_string();
        let escaped = path_str.replace("'", "''");
        let ps_cmd = format!("Set-Clipboard -Value '{}'", escaped);
        let _ = std::process::Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &ps_cmd])
            .creation_flags(0x08000000)
            .spawn();
    }
}

/// Resuelve el directorio de salida actual desde el motor en memoria, la configuración en disco o el fallback inicial.
fn resolve_active_output_dir(
    engine: &Option<Arc<ReplayEngine>>,
    fallback: &std::path::Path,
) -> PathBuf {
    if let Some(ref eng) = engine {
        eng.config().storage.output_dir
    } else if let Ok(cfg) = Config::load() {
        cfg.storage.output_dir
    } else {
        fallback.to_path_buf()
    }
}

/// Actualiza el modelo de perfiles de hardware disponibles en la interfaz sin forzar el perfil 0.
fn update_profiles_model(ui: &AppWindow) {
    let profiles = sane_rec::profiles_manager::list_profiles();
    let cfg = Config::load().unwrap_or_default();
    if let Some(ref selected) = cfg.profile.selected_hardware_profile {
        if profiles.iter().any(|p| p == selected) {
            ui.set_selected_profile_name(selected.clone().into());
            ui.set_active_system_profile(selected.clone().into());
        } else {
            ui.set_selected_profile_name("".into());
            ui.set_active_system_profile("".into());
        }
    } else {
        ui.set_selected_profile_name("".into());
        ui.set_active_system_profile("".into());
    }
    let slint_profiles: Vec<slint::SharedString> = profiles.into_iter().map(|s| s.into()).collect();
    ui.set_available_profiles_list(std::rc::Rc::new(slint::VecModel::from(slint_profiles)).into());
}

/// Aplica el tema activo y los tokens de temas de la comunidad al singleton `Theme` y a `AppWindow`.
fn apply_theme_to_ui(ui: &AppWindow, cfg: &Config) {
    let available = sane_rec::list_community_themes();
    let slint_themes: Vec<slint::SharedString> =
        available.iter().cloned().map(|s| s.into()).collect();
    ui.set_community_themes_list(std::rc::Rc::new(slint::VecModel::from(slint_themes)).into());

    let raw_theme = cfg.ui.theme.trim();
    let theme_id = if raw_theme.is_empty() {
        "dark"
    } else if raw_theme == "liquid-glass" {
        "fortnite"
    } else {
        raw_theme
    };

    ui.set_active_theme(theme_id.into());
    let theme_global = ui.global::<Theme>();
    theme_global.set_active_theme(theme_id.into());

    if theme_id == "custom" {
        let chosen_name = cfg
            .ui
            .custom_theme_name
            .clone()
            .filter(|n| !n.trim().is_empty())
            .or_else(|| available.first().cloned())
            .unwrap_or_else(|| "Community-Cyberpunk".to_string());

        ui.set_selected_community_theme(chosen_name.clone().into());

        if let Ok(ct) = sane_rec::load_community_theme(&chosen_name) {
            if let Some((r, g, b, a)) = sane_rec::parse_hex_color(&ct.surface) {
                theme_global.set_custom_surface(slint::Color::from_argb_u8(a, r, g, b));
            }
            if let Some((r, g, b, a)) = sane_rec::parse_hex_color(&ct.surface_container) {
                theme_global.set_custom_surface_container(slint::Color::from_argb_u8(a, r, g, b));
            }
            if let Some((r, g, b, a)) = sane_rec::parse_hex_color(&ct.primary) {
                theme_global.set_custom_primary(slint::Color::from_argb_u8(a, r, g, b));
            }
            if let Some((r, g, b, a)) = sane_rec::parse_hex_color(&ct.on_primary) {
                theme_global.set_custom_on_primary(slint::Color::from_argb_u8(a, r, g, b));
            }
            if let Some((r, g, b, a)) = sane_rec::parse_hex_color(&ct.on_surface) {
                theme_global.set_custom_on_surface(slint::Color::from_argb_u8(a, r, g, b));
            }
            if let Some((r, g, b, a)) = sane_rec::parse_hex_color(&ct.outline) {
                theme_global.set_custom_outline(slint::Color::from_argb_u8(a, r, g, b));
            }
            theme_global.set_custom_radius_scale(ct.corner_radius_scale);
        }
    } else if let Some(ref custom_name) = cfg.ui.custom_theme_name {
        ui.set_selected_community_theme(custom_name.clone().into());
    }
}

/// Coalesce rapid slider updates into a single background worker per interval,
/// always flushing the latest resting value without spawning thread storms.
struct VolumeThrottler {
    latest_bits: std::sync::Arc<std::sync::atomic::AtomicU32>,
    dirty: std::sync::Arc<std::sync::atomic::AtomicBool>,
    running: std::sync::Arc<std::sync::atomic::AtomicBool>,
    interval: std::time::Duration,
    apply: std::sync::Arc<dyn Fn(f32) + Send + Sync + 'static>,
}

impl VolumeThrottler {
    fn new<F>(interval: std::time::Duration, apply: F) -> Self
    where
        F: Fn(f32) + Send + Sync + 'static,
    {
        Self {
            latest_bits: std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0)),
            dirty: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            running: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            interval,
            apply: std::sync::Arc::new(apply),
        }
    }

    fn push(&self, value: f32) {
        use std::sync::atomic::Ordering;
        self.latest_bits.store(value.to_bits(), Ordering::Release);
        self.dirty.store(true, Ordering::Release);
        if self
            .running
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            let latest_bits = self.latest_bits.clone();
            let dirty = self.dirty.clone();
            let running = self.running.clone();
            let interval = self.interval;
            let apply = self.apply.clone();
            std::thread::spawn(move || loop {
                std::thread::sleep(interval);
                if dirty.swap(false, Ordering::AcqRel) {
                    let val = f32::from_bits(latest_bits.load(Ordering::Acquire));
                    apply(val);
                    continue;
                }
                running.store(false, Ordering::Release);
                if dirty.load(Ordering::Acquire)
                    && running
                        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                        .is_ok()
                {
                    continue;
                }
                break;
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_volume_throttler_coalesces_rapid_updates() {
        use std::sync::{
            atomic::{AtomicU32, AtomicUsize, Ordering},
            Arc,
        };
        let calls = Arc::new(AtomicUsize::new(0));
        let last_bits = Arc::new(AtomicU32::new(0));
        let calls_c = calls.clone();
        let last_c = last_bits.clone();

        let throttler = VolumeThrottler::new(std::time::Duration::from_millis(30), move |v| {
            calls_c.fetch_add(1, Ordering::SeqCst);
            last_c.store(v.to_bits(), Ordering::SeqCst);
        });

        for i in 0..50 {
            throttler.push(i as f32 / 49.0);
        }

        std::thread::sleep(std::time::Duration::from_millis(120));
        let count = calls.load(Ordering::SeqCst);
        let final_val = f32::from_bits(last_bits.load(Ordering::SeqCst));
        assert!(count >= 1 && count <= 2, "Expected 1-2 coalesced calls, got {}", count);
        assert!((final_val - 1.0).abs() < 1e-5, "Expected final value 1.0, got {}", final_val);
    }

    #[test]
    fn test_ui_instantiation_and_properties() {
        let ui = AppWindow::new().unwrap();
        assert_eq!(ui.get_active_profile(), "sane-safe");
        assert_eq!(ui.get_is_running(), false);
        assert_eq!(ui.get_replay_duration(), 30);
        assert_eq!(ui.get_selected_format(), "mp4");
        assert_eq!(ui.get_output_path(), "");
        assert_eq!(ui.get_audio_sink(), "Audio del sistema (Predeterminado)");
        assert_eq!(ui.get_audio_mic_source(), "Micrófono predeterminado");

        ui.set_is_running(true);
        assert_eq!(ui.get_is_running(), true);

        ui.set_active_profile("amd-vaapi".into());
        assert_eq!(ui.get_active_profile(), "amd-vaapi");

        // Verificación de la navegación multi-sección
        assert_eq!(ui.get_active_view(), 0);
        ui.set_active_view(1);
        assert_eq!(ui.get_active_view(), 1);
        ui.set_active_view(2);
        assert_eq!(ui.get_active_view(), 2);
        ui.set_active_view(3);
        assert_eq!(ui.get_active_view(), 3);
        ui.set_active_view(4);
        assert_eq!(ui.get_active_view(), 4);

        // Propiedades de fuentes, audio y grabación
        assert_eq!(ui.get_capture_mode(), 0);
        ui.set_capture_mode(1);
        assert_eq!(ui.get_capture_mode(), 1);

        assert_eq!(ui.get_selected_fps(), 60);
        ui.set_selected_fps(30);
        assert_eq!(ui.get_selected_fps(), 30);

        assert_eq!(ui.get_audio_track_mode(), 0);
        ui.set_audio_track_mode(1);
        assert_eq!(ui.get_audio_track_mode(), 1);

        assert_eq!(ui.get_is_recording(), false);
        ui.set_is_recording(true);
        assert_eq!(ui.get_is_recording(), true);

        assert_eq!(ui.get_shortcut_save(), "F10");
        assert_eq!(ui.get_shortcut_record(), "F9");
        ui.set_shortcut_save("Ctrl+F12".into());
        assert_eq!(ui.get_shortcut_save(), "Ctrl+F12");
        ui.set_shortcut_save("F10".into());

        // Verificación de sincronización de galería vacía (elimina mock data)
        use slint::Model;
        let empty_dir = std::env::temp_dir().join(format!("sane_rec_empty_gal_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&empty_dir);
        update_gallery_model(&ui, &empty_dir);
        assert_eq!(ui.get_gallery_clips().row_count(), 0);
        assert_eq!(ui.get_recent_clips().row_count(), 0);
        assert_eq!(ui.get_system_volume_peak(), 0.0);
        assert_eq!(ui.get_recording_time(), "00:00");
        assert_eq!(ui.get_toast_visible(), false);
        assert_eq!(ui.get_shortcut_save(), "F10");
        assert_eq!(ui.get_shortcut_record(), "F9");
        assert_eq!(ui.get_max_memory_mb(), 150);
        assert_eq!(ui.get_custom_codec(), "libx264");
        assert_eq!(ui.get_custom_preset(), "ultrafast");
        assert_eq!(ui.get_custom_crf(), 23);

        // Modo doble clip y compresión Discord
        assert_eq!(ui.get_dual_clip(), false);
        ui.set_dual_clip(true);
        assert_eq!(ui.get_dual_clip(), true);

        assert_eq!(ui.get_discord_target_mb(), 20);
        ui.set_discord_target_mb(50);
        assert_eq!(ui.get_discord_target_mb(), 50);

        // Verificación de propiedades de Backend multiplataforma
        assert_eq!(ui.get_backend_title(), "Wayland / niri");
        ui.set_backend_title("Windows DXGI".into());
        assert_eq!(ui.get_backend_title(), "Windows DXGI");
        ui.set_backend_subtitle("WASAPI • Activo".into());
        assert_eq!(ui.get_backend_subtitle(), "WASAPI • Activo");

        // Verificación del Motor de Temas Reactivo y Temas de la Comunidad (Fase 3 + Fortnite)
        assert_eq!(ui.get_active_theme(), "dark");
        let theme_global = ui.global::<Theme>();
        assert_eq!(theme_global.get_active_theme(), "dark");

        let mut cfg = Config::default();
        cfg.ui.theme = "oled".to_string();
        apply_theme_to_ui(&ui, &cfg);
        assert_eq!(ui.get_active_theme(), "oled");
        assert_eq!(theme_global.get_active_theme(), "oled");

        cfg.ui.theme = "fortnite".to_string();
        apply_theme_to_ui(&ui, &cfg);
        assert_eq!(ui.get_active_theme(), "fortnite");
        assert_eq!(theme_global.get_active_theme(), "fortnite");
        assert!(theme_global.get_is_fortnite());

        // Compatibilidad hacia atrás desde "liquid-glass" -> "fortnite"
        cfg.ui.theme = "liquid-glass".to_string();
        apply_theme_to_ui(&ui, &cfg);
        assert_eq!(ui.get_active_theme(), "fortnite");

        sane_rec::init_default_themes();
        cfg.ui.theme = "custom".to_string();
        cfg.ui.custom_theme_name = Some("Community-Cyberpunk".to_string());
        apply_theme_to_ui(&ui, &cfg);
        assert_eq!(ui.get_active_theme(), "custom");
        assert_eq!(ui.get_selected_community_theme(), "Community-Cyberpunk");
        assert!(ui.get_community_themes_list().row_count() >= 2);
        assert!((theme_global.get_custom_radius_scale() - 0.5).abs() < f32::EPSILON);

        // Snapshot determinista de los 7 temas de fábrica + performance-mode (reutiliza el mismo EventLoop Winit)
        theme_tests::assert_all_seven_themes_snapshot(&ui);

        let _ = std::fs::remove_dir_all(&empty_dir);
    }

    #[test]
    fn test_cli_parsing() {
        // Por defecto: sin argumentos
        let cli_default = Cli::try_parse_from(["sane-rec"]).unwrap();
        assert_eq!(cli_default.command, None);
        assert!(!cli_default.start_hidden);

        // Arranque oculto en bandeja
        let cli_hidden = Cli::try_parse_from(["sane-rec", "--start-hidden"]).unwrap();
        assert_eq!(cli_hidden.command, None);
        assert!(cli_hidden.start_hidden);

        // Subcomando daemon
        let cli_daemon = Cli::try_parse_from(["sane-rec", "daemon"]).unwrap();
        assert_eq!(cli_daemon.command, Some(Commands::Daemon));

        // Subcomando save
        let cli_save = Cli::try_parse_from(["sane-rec", "save"]).unwrap();
        assert_eq!(cli_save.command, Some(Commands::Save));

        // Subcomando record (toggle por defecto)
        let cli_record = Cli::try_parse_from(["sane-rec", "record"]).unwrap();
        assert_eq!(
            cli_record.command,
            Some(Commands::Record {
                action: RecordAction::Toggle
            })
        );

        // Subcomando record start
        let cli_record_start = Cli::try_parse_from(["sane-rec", "record", "start"]).unwrap();
        assert_eq!(
            cli_record_start.command,
            Some(Commands::Record {
                action: RecordAction::Start
            })
        );

        // Subcomando record stop
        let cli_record_stop = Cli::try_parse_from(["sane-rec", "record", "stop"]).unwrap();
        assert_eq!(
            cli_record_stop.command,
            Some(Commands::Record {
                action: RecordAction::Stop
            })
        );

        // Subcomando status
        let cli_status = Cli::try_parse_from(["sane-rec", "status"]).unwrap();
        assert_eq!(cli_status.command, Some(Commands::Status));

        // Subcomando stop
        let cli_stop = Cli::try_parse_from(["sane-rec", "stop"]).unwrap();
        assert_eq!(cli_stop.command, Some(Commands::Stop));
    }

    #[test]
    fn test_ipc_list_clips_pairs_and_delete_blocks_traversal() {
        let base = std::env::temp_dir().join(format!("sane_rec_ipc_clips_{}", std::process::id()));
        let outside = std::env::temp_dir().join(format!("sane_rec_outside_{}.mp4", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let orig = base.join("Replay_1.mp4");
        let disc = base.join("Replay_1_discord.mp4");
        std::fs::write(&orig, vec![0u8; 4096]).unwrap();
        std::fs::write(&disc, vec![0u8; 1024]).unwrap();
        std::fs::write(&outside, vec![0u8; 512]).unwrap();

        let list = build_ipc_clips_list(&base, 10);
        assert_eq!(list.len(), 2);
        let orig_item = list.iter().find(|v| v["filename"] == "Replay_1.mp4").unwrap();
        assert_eq!(orig_item["is_discord"], false);
        assert_eq!(orig_item["discord_path"], disc.to_string_lossy().as_ref());
        assert_eq!(orig_item["pair_size_bytes"], 1024);

        let disc_item = list.iter().find(|v| v["filename"] == "Replay_1_discord.mp4").unwrap();
        assert_eq!(disc_item["is_discord"], true);
        assert_eq!(disc_item["pair_path"], orig.to_string_lossy().as_ref());
        assert_eq!(disc_item["pair_size_bytes"], 4096);

        assert!(delete_clip_in_dir(&base, &outside.to_string_lossy()).is_err());
        assert!(outside.exists());
        assert!(delete_clip_in_dir(&base, &disc.to_string_lossy()).is_ok());
        assert!(!disc.exists());

        let _ = std::fs::remove_file(&outside);
        let _ = std::fs::remove_dir_all(&base);
    }
}

#[cfg(test)]
mod theme_tests;
