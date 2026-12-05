#[cfg(target_os = "linux")]
use std::process::Stdio;

#[cfg(target_os = "linux")]
use crate::discovery::new_hidden_command;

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

#[cfg(not(target_os = "linux"))]
pub fn play_feedback_sound(_sound_name: &str) {}
