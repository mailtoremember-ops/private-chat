//! Remembers the window size and position between runs.
//! One line in a text file: x y width height maximized (physical pixels).

use std::fs;
use std::path::PathBuf;

use tauri::{Manager, PhysicalPosition, PhysicalSize, Window};

fn file(window: &Window) -> Option<PathBuf> {
    let dir = window.app_handle().path_resolver().app_data_dir()?;
    Some(dir.join("window.txt"))
}

/// Call once at startup, while the window is still hidden.
pub fn restore(window: &Window) {
    if let Some(saved) = file(window).and_then(|path| fs::read_to_string(path).ok()) {
        apply(window, &saved);
    }
    let _ = window.show();
}

fn apply(window: &Window, saved: &str) {
    let values: Vec<i32> = saved.split_whitespace().filter_map(|v| v.parse().ok()).collect();
    let [x, y, width, height, maximized] = values[..] else {
        return;
    };
    if width <= 0 || height <= 0 {
        return;
    }
    // A monitor may have been disconnected since: keep the title bar reachable.
    let visible = window.available_monitors().is_ok_and(|monitors| {
        monitors.iter().any(|monitor| {
            let origin = monitor.position();
            let size = monitor.size();
            let middle = x + width / 2;
            let top = y + 10;
            middle >= origin.x
                && middle < origin.x + size.width as i32
                && top >= origin.y
                && top < origin.y + size.height as i32
        })
    });
    // Position first: moving to a monitor with another scale resizes the window.
    if visible {
        let _ = window.set_position(PhysicalPosition::new(x, y));
    }
    let _ = window.set_size(PhysicalSize::new(width as u32, height as u32));
    if maximized == 1 {
        let _ = window.maximize();
    }
}

/// Call when the window is about to close.
pub fn save(window: &Window) {
    // A minimized or maximized window does not report its normal bounds.
    if window.is_minimized().unwrap_or(false) {
        let _ = window.unminimize();
    }
    let maximized = window.is_maximized().unwrap_or(false);
    if maximized {
        let _ = window.unmaximize();
    }
    let (Some(path), Ok(position), Ok(size)) =
        (file(window), window.outer_position(), window.inner_size())
    else {
        return;
    };
    let line = format!(
        "{} {} {} {} {}",
        position.x,
        position.y,
        size.width,
        size.height,
        u8::from(maximized)
    );
    let _ = fs::write(path, line);
}
