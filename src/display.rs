use std::fs;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;

use crate::win32::{
    self, CREATE_NO_WINDOW, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME, DISPLAYCONFIG_DEVICE_INFO_HEADER,
    DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_TARGET_DEVICE_NAME, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED,
    DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS,
    DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED, DISPLAYCONFIG_PATH_INFO, ERROR_SUCCESS,
    QDC_ONLY_ACTIVE_PATHS,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisplayMode {
    PcScreen,
    SecondScreen,
    Extend,
    Duplicate,
}

impl DisplayMode {
    pub fn title(self) -> &'static str {
        match self {
            DisplayMode::PcScreen => "PC Screen",
            DisplayMode::SecondScreen => "Second Screen",
            DisplayMode::Extend => "Extend",
            DisplayMode::Duplicate => "Duplicate",
        }
    }

    pub fn state_value(self) -> &'static str {
        match self {
            DisplayMode::PcScreen => "internal",
            DisplayMode::SecondScreen => "external",
            DisplayMode::Extend => "extend",
            DisplayMode::Duplicate => "clone",
        }
    }

    fn from_state_value(s: &str) -> Option<Self> {
        [Self::PcScreen, Self::SecondScreen, Self::Extend, Self::Duplicate]
            .into_iter()
            .find(|m| m.state_value() == s)
    }

    pub fn switch_arg(self) -> &'static str {
        match self {
            DisplayMode::PcScreen => "/internal",
            DisplayMode::SecondScreen => "/external",
            DisplayMode::Extend => "/extend",
            DisplayMode::Duplicate => "/clone",
        }
    }
}

/// Which pair of modes the toggle flips between. PC Screen is always one side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TogglePair {
    /// Mode 1: PC Screen <-> Second Screen (default)
    Second,
    /// Mode 2: PC Screen <-> Extend
    Extend,
    /// Mode 3: PC Screen <-> Duplicate
    Duplicate,
}

impl TogglePair {
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "1" | "second" | "external" => Some(Self::Second),
            "2" | "extend" => Some(Self::Extend),
            "3" | "duplicate" | "clone" => Some(Self::Duplicate),
            _ => None,
        }
    }

    pub fn other(self) -> DisplayMode {
        match self {
            Self::Second => DisplayMode::SecondScreen,
            Self::Extend => DisplayMode::Extend,
            Self::Duplicate => DisplayMode::Duplicate,
        }
    }

    /// From PC Screen go to the pair's other mode; from anything else go back to PC Screen.
    pub fn target_from(self, current: DisplayMode) -> DisplayMode {
        if current == DisplayMode::PcScreen { self.other() } else { DisplayMode::PcScreen }
    }
}

fn state_file_path() -> PathBuf {
    let base = std::env::temp_dir();
    base.join("display_mode.txt")
}

fn is_internal_technology(tech: u32) -> bool {
    matches!(
        tech,
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL
            | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED
            | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED
            | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS
    )
}

/// One currently active monitor, as reported by Windows.
#[derive(Clone, Debug)]
pub struct ActiveDisplay {
    pub name: String,
    pub internal: bool,
    /// Identifies the desktop source; several targets sharing one source = duplicate.
    pub source: (u32, i32, u32),
}

/// What Windows is actually driving right now.
#[derive(Clone, Debug, Default)]
pub struct DisplaySnapshot {
    pub displays: Vec<ActiveDisplay>,
}

impl DisplaySnapshot {
    /// Classifies the active topology. `None` when no display is active.
    pub fn mode(&self) -> Option<DisplayMode> {
        let has_internal = self.displays.iter().any(|d| d.internal);
        let has_external = self.displays.iter().any(|d| !d.internal);
        match (has_internal, has_external) {
            (false, false) => None,
            (true, false) => Some(DisplayMode::PcScreen),
            (false, true) => Some(DisplayMode::SecondScreen),
            (true, true) => {
                let mut sources: Vec<_> = self.displays.iter().map(|d| d.source).collect();
                sources.sort_unstable();
                sources.dedup();
                if sources.len() < self.displays.len() {
                    Some(DisplayMode::Duplicate)
                } else {
                    Some(DisplayMode::Extend)
                }
            }
        }
    }

    pub fn summary(&self) -> &'static str {
        self.mode().map_or("No Display", DisplayMode::title)
    }

    /// Comma-separated monitor names, e.g. "Built-in Display, DELL U2720Q".
    pub fn names(&self) -> String {
        if self.displays.is_empty() {
            return "No active monitor detected".to_string();
        }
        self.displays
            .iter()
            .map(|d| d.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    }
}

fn target_friendly_name(path: &DISPLAYCONFIG_PATH_INFO) -> Option<String> {
    let mut req = DISPLAYCONFIG_TARGET_DEVICE_NAME {
        header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
            size: std::mem::size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32,
            adapterId: path.targetInfo.adapterId,
            id: path.targetInfo.id,
        },
        flags: 0,
        outputTechnology: 0,
        edidManufactureId: 0,
        edidProductCodeId: 0,
        connectorInstance: 0,
        monitorFriendlyDeviceName: [0; 64],
        monitorDevicePath: [0; 128],
    };
    let status = unsafe { win32::DisplayConfigGetDeviceInfo(&mut req.header) };
    if status != ERROR_SUCCESS {
        return None;
    }
    let raw = &req.monitorFriendlyDeviceName;
    let len = raw.iter().position(|&c| c == 0).unwrap_or(raw.len());
    let name = String::from_utf16_lossy(&raw[..len]).trim().to_string();
    (!name.is_empty()).then_some(name)
}

/// Queries the active display paths. Returns `None` if Windows refuses the query
/// (this happens transiently while a switch is in progress).
pub fn query_snapshot() -> Option<DisplaySnapshot> {
    let mut num_paths: u32 = 0;
    let mut num_modes: u32 = 0;

    let size_status =
        unsafe { win32::GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut num_paths, &mut num_modes) };
    if size_status != ERROR_SUCCESS {
        return None;
    }
    if num_paths == 0 {
        return Some(DisplaySnapshot::default());
    }

    let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); num_paths as usize];
    let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); num_modes as usize];

    let query_status = unsafe {
        win32::QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut num_paths,
            paths.as_mut_ptr(),
            &mut num_modes,
            modes.as_mut_ptr(),
            std::ptr::null_mut(),
        )
    };
    if query_status != ERROR_SUCCESS {
        return None;
    }
    paths.truncate(num_paths as usize);

    let displays = paths
        .iter()
        .map(|path| {
            let internal = is_internal_technology(path.targetInfo.outputTechnology);
            let name = target_friendly_name(path).unwrap_or_else(|| {
                if internal { "Built-in Display".to_string() } else { "External Display".to_string() }
            });
            let src = &path.sourceInfo;
            ActiveDisplay {
                name,
                internal,
                source: (src.adapterId.LowPart, src.adapterId.HighPart, src.id),
            }
        })
        .collect();

    Some(DisplaySnapshot { displays })
}

/// Inspect active Windows display paths to classify the current display mode.
pub fn detect_current_mode() -> Option<DisplayMode> {
    query_snapshot()?.mode()
}

fn read_state_file() -> Option<DisplayMode> {
    let contents = fs::read_to_string(state_file_path()).ok()?;
    DisplayMode::from_state_value(contents.trim())
}

fn write_state_file(mode: DisplayMode) {
    let _ = fs::write(state_file_path(), format!("{}\r\n", mode.state_value()));
}

/// Picks the mode to switch to, based on the actual topology (falling back to the
/// last confirmed state in `%TEMP%\display_mode.txt`).
pub fn choose_target(pair: TogglePair) -> DisplayMode {
    match detect_current_mode().or_else(read_state_file) {
        Some(mode) => pair.target_from(mode),
        None => pair.other(),
    }
}

/// Asks Windows to switch. Returns false if `DisplaySwitch.exe` could not be launched.
/// This does NOT mean the switch worked; verify with `query_snapshot`.
pub fn request_switch(target: DisplayMode) -> bool {
    Command::new("DisplaySwitch.exe")
        .arg(target.switch_arg())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .is_ok()
}

/// Persist only a mode that was actually observed to be active.
pub fn record_confirmed_mode(mode: DisplayMode) {
    write_state_file(mode);
}
