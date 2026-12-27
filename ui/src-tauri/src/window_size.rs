//! Desktop window-size persistence: the window is resizable, and the size
//! the user chose becomes the default for the next launch.
//!
//! The logical (DPI-independent) inner size is stored as JSON next to the
//! user configuration (`window-size.json`). It is restored in `setup`
//! before the window is shown, saved debounced while resizing, and saved
//! again on close/hide-to-tray/quit. Maximized and minimized states are
//! never stored as a size: a maximized window keeps the last normal size,
//! so restoring never opens a screen-sized "default".

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::{LogicalSize, Manager};

pub const DEFAULT_WIDTH: f64 = 420.0;
pub const DEFAULT_HEIGHT: f64 = 760.0;
pub const MIN_WIDTH: f64 = 360.0;
pub const MIN_HEIGHT: f64 = 560.0;
const MAX_WIDTH: f64 = 7680.0;
const MAX_HEIGHT: f64 = 4320.0;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WindowSize {
    pub width: f64,
    pub height: f64,
}

impl Default for WindowSize {
    fn default() -> Self {
        Self {
            width: DEFAULT_WIDTH,
            height: DEFAULT_HEIGHT,
        }
    }
}

impl WindowSize {
    /// Validate a stored or reported size. Non-finite or absurd values
    /// (corrupt file, minimized window reporting ~0) fall back to the
    /// default; merely out-of-range values are clamped to the limits the
    /// window itself enforces.
    pub fn validated(width: f64, height: f64) -> Self {
        if !width.is_finite() || !height.is_finite() || width < 1.0 || height < 1.0 {
            return Self::default();
        }
        Self {
            width: width.clamp(MIN_WIDTH, MAX_WIDTH).round(),
            height: height.clamp(MIN_HEIGHT, MAX_HEIGHT).round(),
        }
    }

    pub fn from_json(text: &str) -> Self {
        serde_json::from_str::<Self>(text)
            .map(|size| Self::validated(size.width, size.height))
            .unwrap_or_default()
    }

    pub fn to_json(self) -> String {
        serde_json::to_string(&self).unwrap_or_else(|_| {
            format!("{{\"width\":{DEFAULT_WIDTH},\"height\":{DEFAULT_HEIGHT}}}")
        })
    }
}

/// `window-size.json` beside the user config file, so it follows the same
/// per-user location on Windows and Linux and survives upgrades.
pub fn store_path() -> PathBuf {
    let config = crate::user_config_path();
    match config.parent() {
        Some(dir) => dir.join("window-size.json"),
        None => PathBuf::from("window-size.json"),
    }
}

pub fn load_from(path: &Path) -> WindowSize {
    std::fs::read_to_string(path)
        .map(|text| WindowSize::from_json(&text))
        .unwrap_or_default()
}

pub fn save_to(path: &Path, size: WindowSize) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    // Write-then-rename so a crash mid-write cannot leave a corrupt file
    // that the next launch would have to guess at.
    let temp = path.with_extension("json.tmp");
    if std::fs::write(&temp, size.to_json()).is_ok() {
        let _ = std::fs::rename(&temp, path);
    }
}

static LAST_SAVE: Mutex<Option<(Instant, WindowSize)>> = Mutex::new(None);

/// Current logical inner size, unless the window is maximized/minimized
/// (those states must not overwrite the remembered normal size).
fn current_size(window: &tauri::Window) -> Option<WindowSize> {
    if window.is_maximized().unwrap_or(false) || window.is_minimized().unwrap_or(false) {
        return None;
    }
    let scale = window.scale_factor().ok()?;
    let inner = window.inner_size().ok()?;
    let logical = inner.to_logical::<f64>(scale);
    Some(WindowSize::validated(logical.width, logical.height))
}

/// Save now (close, hide-to-tray, quit).
pub fn save_now(window: &tauri::Window) {
    if let Some(size) = current_size(window) {
        save_to(&store_path(), size);
        if let Ok(mut last) = LAST_SAVE.lock() {
            *last = Some((Instant::now(), size));
        }
    }
}

/// Save now from a `WebviewWindow` (tray quit). `Manager::get_window`
/// is behind Tauri's `unstable` feature, which this app does not enable,
/// so callers fetch the stable `get_webview_window` and convert here:
/// `WebviewWindow: AsRef<Webview>` and `Webview::window()` are both
/// stable public API in the pinned Tauri.
pub fn save_now_webview(window: &tauri::WebviewWindow) {
    save_now(&window.as_ref().window());
}

/// Save at most twice a second while the user drags an edge, so the size
/// is already on disk even if the app is killed right after resizing.
pub fn save_debounced(window: &tauri::Window) {
    let Some(size) = current_size(window) else {
        return;
    };
    let now = Instant::now();
    let due = match LAST_SAVE.lock() {
        Ok(mut last) => {
            let due = last.is_none_or(|(at, saved)| {
                saved != size && now.duration_since(at) >= Duration::from_millis(500)
            });
            if due {
                *last = Some((now, size));
            }
            due
        }
        Err(_) => false,
    };
    if due {
        save_to(&store_path(), size);
    }
}

/// Restore the remembered size during setup, before the window is shown.
/// The window starts hidden (`visible: false` in tauri.conf.json) so the
/// user never sees the default size flash and then jump.
pub fn restore(app: &tauri::App) {
    if let Some(window) = app.get_webview_window("main") {
        let size = load_from(&store_path());
        let _ = window.set_size(LogicalSize::new(size.width, size.height));
        let _ = window.center();
        let _ = window.show();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_clamping() {
        assert_eq!(
            WindowSize::default(),
            WindowSize {
                width: 420.0,
                height: 760.0
            }
        );
        assert_eq!(
            WindowSize::validated(640.4, 900.6),
            WindowSize {
                width: 640.0,
                height: 901.0
            }
        );
        assert_eq!(
            WindowSize::validated(100.0, 100.0),
            WindowSize {
                width: MIN_WIDTH,
                height: MIN_HEIGHT
            }
        );
        assert_eq!(
            WindowSize::validated(99_999.0, 99_999.0),
            WindowSize {
                width: MAX_WIDTH,
                height: MAX_HEIGHT
            }
        );
    }

    #[test]
    fn corrupt_values_fall_back_to_default() {
        for (width, height) in [
            (0.0, 0.0),
            (-5.0, 700.0),
            (f64::NAN, 700.0),
            (420.0, f64::INFINITY),
        ] {
            assert_eq!(WindowSize::validated(width, height), WindowSize::default());
        }
        assert_eq!(WindowSize::from_json("not json"), WindowSize::default());
        assert_eq!(WindowSize::from_json("{}"), WindowSize::default());
        assert_eq!(
            WindowSize::from_json("{\"width\":\"wide\"}"),
            WindowSize::default()
        );
    }

    #[test]
    fn json_round_trip() {
        let size = WindowSize::validated(640.0, 900.0);
        assert_eq!(WindowSize::from_json(&size.to_json()), size);
    }

    #[test]
    fn file_round_trip_and_missing_file() {
        let dir = std::env::temp_dir().join(format!("duru-window-size-{}", std::process::id()));
        let path = dir.join("window-size.json");
        assert_eq!(load_from(&path), WindowSize::default());
        save_to(&path, WindowSize::validated(800.0, 600.0));
        assert_eq!(
            load_from(&path),
            WindowSize {
                width: 800.0,
                height: 600.0
            }
        );
        std::fs::write(&path, "garbage").unwrap();
        assert_eq!(load_from(&path), WindowSize::default());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
