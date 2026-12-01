# Hoja de Ruta (Roadmap) — sane-rec (Actualizado v0.8.8 / Plan v0.8.9 – v1.0.0)

Documento oficial de planificación técnica y evolución de la arquitectura para **sane-rec**.

```
                       HOJA DE RUTA SANE-REC (EVOLUCIÓN)
  ┌──────────────────────────────────────────────────────────────────┐
  │ 1. BACKEND & COMPRESSOR UPDATE (Base sólida, YAGNI & Eficiencia) │ [✅ COMPLETADO v0.7.3]
  │    • Limpieza de código muerto (GStreamer), YAGNI & optimización │
  │    • Smart Dual-Clip: Zero clones si peso <= target & -threads 2 │
  │    • Estabilización VA-API (renderD128) y blindaje multi-shell   │
  │    • Telemetría forense expandida (VRAM, GPU, CLI ejecutada)     │
  ├──────────────────────────────────────────────────────────────────┤
  │ 2. GRAPHICS UPDATE (Aceleración Hardware AMD/Intel/Nvidia Win)   │ [✅ COMPLETADO v0.7.6]
  │    • AMD Radeon & Intel QSV: Mapeo AMF/QSV Zero B-Frames         │
  │    • Nvidia NVENC: Sincronía A/V WASAPI y normalización de códec │
  │    • HEVC Fix: Inyección VPS/SPS/PPS (hvc1) + hevc_mp4toannexb   │
  │    • Resiliencia DXGI: Compuerta MPEG-TS + Watchdog + GdiGrab    │
  ├──────────────────────────────────────────────────────────────────┤
  │ 3. OPTIMIZACIÓN, MODO RENDIMIENTO, REPRODUCTOR & MARCA DE AGUA   │ [✅ COMPLETADO v0.8.8]
  │    • Calidad granular QualityTier (4x3 perfiles de codificación) │
  │    • Modo Rendimiento (0% GPU en UI, throttling & compact rail)  │
  │    • Reproductor embebido nativo (`ffmpeg + cpal`) con seek/pause│
  │    • Compatibilidad robusta FFmpeg 9.x y MP4 fragmentado anti-cor│
  │    • Marca de agua opt-in (`sane-rec` corner watermark)         │
  ├──────────────────────────────────────────────────────────────────┤
  │ 4. HIGIENE, DIAGNÓSTICO TRANSPARENTE & INFORMACIÓN UI            │ [🚧 EN CURSO v0.8.9]
  │    • Cero clips de 0 KB / toasts reales y consistencia de estado │
  │    • Fallback robusto `GetAsyncKeyState` y hotkeys globales      │
  │    • Aviso 720p60 del reproductor y control de aceleración       │
  │    • Tarjeta de logs de diagnóstico, benchmarks y créditos GitHub│
  ├──────────────────────────────────────────────────────────────────┤
  │ 5. REWORK COMPLETO DE UI SLINT & SYSTEM TRAY MULTIPLATAFORMA     │ [⏳ PRÓXIMA FASE v0.9.x]
  │    • Rediseño total de la experiencia visual en Slint (M3 Expr.) │
  │    • System Tray nativo: SNI D-Bus (Linux) y NotifyIconW (Win32) │
  │    • Cierre a segundo plano sin interrumpir búfer ni hotkeys     │
  ├──────────────────────────────────────────────────────────────────┤
  │ 6. CONSOLIDACIÓN ESTABLE (v1.0.0)                                │ [🔮 FUTURO v1.0.0]
  │    • Graduación definitiva de funciones experimentales          │
  │    • Investigación avanzada Windows Graphics Capture (WGC API)   │
  │    • Empaquetado oficial AUR (Arch Linux) y winget (Windows)     │
  └──────────────────────────────────────────────────────────────────┘
```

---

## 1. Backend & Compressor Update (Limpieza, YAGNI y Eficiencia) — ✅ COMPLETADA (v0.7.3)

Esta fase se consolidó y certificó en la versión **v0.7.3**, estableciendo una base sólida de rendimiento, limpieza de dependencias obsoletas y solución definitiva a los problemas de ciclo de vida, compresión y concurrencia:

- **Eliminación de Código Muerto y Sobreingeniería (Doctrina Ponytail):**
  - **Poda de GStreamer:** Eliminadas más de 183 líneas de perfiles y pipelines muertos de GStreamer en [`src/profiles.rs`](file:///mnt/Files/Proyectos/sane-rec/src/profiles.rs) que habían quedado en desuso tras la consolidación de `wf-recorder` (Linux) y `ffmpeg` directo (Windows).
  - Reducción de superficie de mantenimiento y código más predecible.

- **Discord Compressor Inteligente y Eficiente ([`src/compressor.rs`](file:///mnt/Files/Proyectos/sane-rec/src/compressor.rs)):**
  - **Zero Clones Redundantes (Smart Bypass):** Verificación de tamaño previo (`metadata().len() <= target_bytes`). Si el clip original ya pesa menos o igual al tamaño objetivo configurado (ej. 15 MB), no se genera ningún archivo clon `_discord.mp4` redundante ni se duplica espacio en disco.
  - **Límite Estricto de Hilos CPU (`-threads 2`):** La transcodificación secundaria limita a 2 hilos el uso de CPU para eliminar caídas de FPS o microstuttering durante gameplay intenso en segundo plano.
  - **Manejo No Intrusivo de Avisos:** En caso de omisión o interrupción menor de compresión, se eliminaron las alertas críticas falsas (banners rojos), sustituyéndolas por avisos informativos discretos en stderr.

- **Estabilización de VA-API y Ciclo de Vida en Linux ([`src/engine.rs`](file:///mnt/Files/Proyectos/sane-rec/src/engine.rs)):**
  - **Nodo DRM Explícito (`-d /dev/dri/renderD128`):** Vinculación directa al nodo de renderizado por hardware, eliminando cuelgues del encoder en GPUs AMD Radeon (Polaris / RX 570) y sistemas multi-GPU.
  - **Framerate Constante (`-r <fps>`):** Inyección de tasa de cuadros fija en `wf-recorder` para que el codificador no quede suspendido esperando eventos de daño de pantalla (damage events) del compositor Wayland.
  - **Fallback no Destructivo:** En caso de falla de hardware, la degradación a `SaneSafe` (CPU) opera temporalmente en memoria para la sesión activa sin sobreescribir ni corromper de forma permanente el archivo `config.toml` del usuario.

- **Blindaje Multi-Shell contra Rebotes de Atajos (Anti-Chatter / Anti-Race Condition):**
  - **Diagnóstico y Solución de la Carrera Niri + Evdev:** Se resolvió la colisión donde Niri y el listener global del kernel competían al presionar `F9`, despachando dos eventos en microsegundos y cancelando grabaciones a los 0.01 segundos (archivo de 48 bytes).
  - **Guarda de Tiempo Mínimo (1200 ms):** Inyección de guarda de ejecución mínima de 1.2 segundos en `toggle_continuous_recording()` y `toggle_replay()`.
  - **Debounce de Finalización:** Se elevó el debounce IPC a 1200 ms calculado sobre la hora en que el proceso termina de inicializarse, aislando el comportamiento contra colisiones en Niri, Hyprland, Sway, KDE y GNOME.

- **Telemetría Forense y Benchmark Expansivo ([`src/benchmark.rs`](file:///mnt/Files/Proyectos/sane-rec/src/benchmark.rs)):**
  - Detección precisa de hardware gráfico (GPU y memoria VRAM leída desde sysfs en Linux).
  - Registro de la línea de comandos exacta ejecutada por el motor.
  - Eliminación del falso positivo de clip abortado en pruebas rápidas (<0.5s), reconociendo ahora clips válidos de corta duración con veredicto en verde.

---

## 2. Graphics Update (Aceleración por Hardware AMD, Intel & Nvidia en Windows) — ✅ COMPLETADA (v0.7.4 – v0.7.6)

Esta fase se consolidó entre **v0.7.4** y **v0.7.6**, unificando la aceleración por GPU dedicada en Windows, la sincronía de audio WASAPI y la resiliencia del búfer DXGI:

- **v0.7.4:** Mapeo de encoders hardware en Windows (`h264_amf`, `h264_nvenc`, `h264_qsv`), soporte HEVC `hvc1` con `hevc_mp4toannexb`, sincronía A/V con `aresample` y fallback no destructivo.
- **v0.7.5:** Hotfix de audio WASAPI (eliminación de `-use_wallclock_as_timestamps 1` y `first_pts=0`) + hot-swap y reconexión automática de dispositivos de audio a 1 Hz (`WinCapture` y `audio_monitor.rs`).
- **v0.7.6:** Compuerta de vídeo real MPEG-TS (`PID 0x100` PUSI) en `save_clip()`, watchdog con auto-reinicio no bloqueante y fallback automático a `GdiGrab` tras 2 stalls DXGI en 60s, `-stats_period 5` para conservar errores en telemetría, desacople de Discord Compressor en grabaciones continuas (`<10 MB` estricto) y normalización de códec al arranque.

---

## 3. Estabilización, Modo Rendimiento, Reproductor Nativo, FFmpeg 9.x & Marca de Agua — ✅ COMPLETADA (v0.8.0 – v0.8.8)

Esta etapa de evolución consolidó el salto de rendimiento, usabilidad y robustez técnica de `sane-rec` entre las versiones **v0.8.0** y **v0.8.8**:

- **Perfiles de Calidad Granular (`QualityTier` 4×3):**
  - Introducción de esquemas predefinidos de codificación optimizados para equilibrar nitidez y consumo de recursos según el perfil de hardware del usuario.
- **Modo Rendimiento (Performance Mode & Throttling):**
  - Reducción del uso de CPU y GPU en la interfaz de usuario al mínimo (`0% GPU` en reposo).
  - Throttling inteligente del temporizador de Slint (de 50 ms a 250 ms en reposo / estado oculto) y panel compacto lateral (`compact rail`).
- **Reproductor Embebido Nativo (`ffmpeg + cpal`):**
  - Reproductor multimedia integrado directamente en Slint utilizando decodificación FFmpeg desacoplada y pipeline de audio CPAL, permitiendo previsualizar clips guardados con controles de reproducción (pausa, seek, control de volumen) sin depender de reproductores externos.
- **Compatibilidad con FFmpeg 9.x y MP4 Fragmentado (`fragmented MP4`):**
  - Adaptación completa a las nuevas especificaciones de flujos y argumentos de FFmpeg 9.x.
  - Implementación de contenedores MP4 fragmentados para garantizar que, ante cierres abruptos o caídas de proceso, los archivos de vídeo grabados no pierdan sus metadatos (`moov atom`) ni queden corruptos.
- **Marca de Agua Opt-in (`Opt-in Corner Watermark`):**
  - Inyección opcional y no invasiva de la marca de agua distintiva de `sane-rec` en una esquina del vídeo durante la grabación o compresión.

---

## 4. Higiene, Diagnóstico Transparente e Información UI — 🚧 EN CURSO (v0.8.9)

La versión **v0.8.9** se enfoca en pulir la estabilidad general, la experiencia de usuario y la visibilidad de diagnóstico forense:

- **Higiene contra Clips de 0 KB:**
  - Garantía estricta de que ningún comando de guardado de repetición genere archivos vacíos o corruptos, acompañados de notificaciones toast reales y informativas.
- **Fallback Robusto `GetAsyncKeyState` & Hotkeys Globales:**
  - Refuerzo en la escucha de atajos de teclado globales en Windows y Linux para evitar la pérdida de eventos bajo alta carga de juego.
- **Aviso 720p60 del Reproductor y Control de Rendimiento:**
  - Optimización de la decodificación del reproductor embebido con avisos de resolución recomendada y control de decodificación por hardware para evitar tirones.
- **Tarjeta de Logs, Benchmarks y Créditos GitHub:**
  - Nueva sección unificada en la interfaz para visualizar los logs de ejecución en tiempo real, resultados de benchmarks de hardware y accesos directos al repositorio oficial.

---

## 5. Rework Completo de UI Slint & System Tray Multiplataforma — ⏳ PRÓXIMA FASE (v0.9.x)

Esta fase representará un salto estructural en la interfaz de usuario y la integración con el sistema operativo:

- **Rediseño Total de la Interfaz Slint:**
  - Renovación completa de componentes siguiendo Material Design 3 Expressive, optimizando la fluidez, la legibilidad y la customización visual.
- **System Tray Multiplataforma Nativo:**
  - **Linux:** Integración completa con el estándar `StatusNotifierItem` (SNI sobre D-Bus `org.kde.StatusNotifierItem`), compatible con Niri, Waybar, Hyprland, KDE y GNOME.
  - **Windows:** Integración nativa Win32 mediante `Shell_NotifyIconW` con icono en la bandeja de system tray.
- **Cierre a Segundo Plano (Close-to-Tray):**
  - Al cerrar la ventana principal, la aplicación se minimiza de forma transparente a la bandeja del sistema, manteniendo el búfer circular en RAM y la escucha de hotkeys activos sin consumir recursos de renderizado gráfico innecesarios.

---

## 6. Consolidación Estable — 🔮 FUTURO (v1.0.0)

La culminación del desarrollo hacia la versión estable **v1.0.0**:

- **Graduación de Funciones Experimentales:**
  - Certificación definitiva de todas las características introducidas desde v0.7.x hasta v0.9.x como estables y listas para producción.
- **Investigación Avanzada Windows Graphics Capture (WGC API):**
  - Prototipado y evaluación de la API moderna WGC en Windows para la captura nativa por hardware con menor overhead y compatibilidad HDR.
- **Empaquetado Oficial Comunitario:**
  - Publicación y mantenimiento de paquetes oficiales en AUR (Arch Linux User Repository) y winget (Windows Package Manager).
