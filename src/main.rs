#![windows_subsystem = "windows"]

mod display;
mod overlay;
mod sound;
mod win32;

use display::{DisplayMode, TogglePair};

const MODE_ENV: &str = "DISPLAY_TOGGLE_MODE";

/// Toggle pair from `--mode <1|2|3>` (or `--mode=<n>`), else the
/// `DISPLAY_TOGGLE_MODE` environment variable, else mode 1.
fn toggle_pair(args: &[String]) -> TogglePair {
    let from_args = args.iter().enumerate().find_map(|(i, a)| {
        if let Some(v) = a.strip_prefix("--mode=") {
            Some(v.to_string())
        } else if a == "--mode" {
            args.get(i + 1).cloned()
        } else {
            None
        }
    });
    from_args
        .or_else(|| std::env::var(MODE_ENV).ok())
        .and_then(|v| TogglePair::parse(v.trim()))
        .unwrap_or(TogglePair::Second)
}

fn parse_preview(name: Option<&str>) -> Option<DisplayMode> {
    match name? {
        "pc" | "internal" => Some(DisplayMode::PcScreen),
        "second" | "external" => Some(DisplayMode::SecondScreen),
        "extend" => Some(DisplayMode::Extend),
        "duplicate" | "clone" => Some(DisplayMode::Duplicate),
        _ => None,
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();

    let start = match args.iter().position(|a| a == "--preview") {
        Some(i) => overlay::Start::Preview(
            parse_preview(args.get(i + 1).map(String::as_str))
                .or_else(display::detect_current_mode)
                .unwrap_or(DisplayMode::PcScreen),
        ),
        None => {
            let target = display::choose_target(toggle_pair(&args));
            let launched = display::request_switch(target);
            overlay::Start::Verify(target, launched)
        }
    };

    overlay::show_overlay(start);
}
