// Host front-end state shared by every platform: key bindings, input modes and the GUI action queue.
use std::path::PathBuf;
use std::sync::Mutex;
use log::info;
use winit::keyboard::KeyCode as Key;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputProfile {
    Standard, // Frecce + Z / X
    Wasd,     // W, A, S, D + J / K
    Numpad,   // Numpad 8, 4, 6, 2 + 1 / 2
    Custom,   // Personalizzato da opencdi_controls.ini
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputDeviceMode {
    Gamepad, // Controller CD-i (Gamepad USB / Joystick / Tastiera centrate)
    Mouse,   // Mouse Philips CD-i (Cursore Fisico Host)
}

/// Physical USB gamepad button that can be assigned to any CD-i action (Button 1, Button 2, Button 1+2, or Pad Speed).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GamepadButton {
    South,
    East,
    West,
    North,
    LeftTrigger,
    RightTrigger,
    LeftTrigger2,
    RightTrigger2,
    Start,
    Select,
    LeftThumb,
    RightThumb,
    None,
}

impl GamepadButton {
    pub const ALL: [GamepadButton; 13] = [
        GamepadButton::South,
        GamepadButton::East,
        GamepadButton::West,
        GamepadButton::North,
        GamepadButton::LeftTrigger,
        GamepadButton::RightTrigger,
        GamepadButton::LeftTrigger2,
        GamepadButton::RightTrigger2,
        GamepadButton::Start,
        GamepadButton::Select,
        GamepadButton::LeftThumb,
        GamepadButton::RightThumb,
        GamepadButton::None,
    ];

    pub const fn as_ini_str(self) -> &'static str {
        match self {
            GamepadButton::South => "South",
            GamepadButton::East => "East",
            GamepadButton::West => "West",
            GamepadButton::North => "North",
            GamepadButton::LeftTrigger => "L1",
            GamepadButton::RightTrigger => "R1",
            GamepadButton::LeftTrigger2 => "L2",
            GamepadButton::RightTrigger2 => "R2",
            GamepadButton::Start => "Start",
            GamepadButton::Select => "Select",
            GamepadButton::LeftThumb => "L3",
            GamepadButton::RightThumb => "R3",
            GamepadButton::None => "None",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            GamepadButton::South => "A / Cross (South)",
            GamepadButton::East => "B / Circle (East)",
            GamepadButton::West => "X / Square (West)",
            GamepadButton::North => "Y / Triangle (North)",
            GamepadButton::LeftTrigger => "L1 / LB",
            GamepadButton::RightTrigger => "R1 / RB",
            GamepadButton::LeftTrigger2 => "L2 / LT",
            GamepadButton::RightTrigger2 => "R2 / RT",
            GamepadButton::Start => "Start / Options",
            GamepadButton::Select => "Select / Back / Share",
            GamepadButton::LeftThumb => "L3 (Left Stick Press)",
            GamepadButton::RightThumb => "R3 (Right Stick Press)",
            GamepadButton::None => "Disabled",
        }
    }

    pub fn from_ini_str(s: &str) -> Option<Self> {
        match s.trim().to_ascii_uppercase().as_str() {
            "SOUTH" | "A" | "CROSS" => Some(GamepadButton::South),
            "EAST" | "B" | "CIRCLE" => Some(GamepadButton::East),
            "WEST" | "X" | "SQUARE" => Some(GamepadButton::West),
            "NORTH" | "Y" | "TRIANGLE" => Some(GamepadButton::North),
            "L1" | "LB" | "LEFTTRIGGER" | "LEFTBUMPER" => Some(GamepadButton::LeftTrigger),
            "R1" | "RB" | "RIGHTTRIGGER" | "RIGHTBUMPER" => Some(GamepadButton::RightTrigger),
            "L2" | "LT" | "LEFTTRIGGER2" => Some(GamepadButton::LeftTrigger2),
            "R2" | "RT" | "RIGHTTRIGGER2" => Some(GamepadButton::RightTrigger2),
            "START" | "OPTIONS" | "MENU" => Some(GamepadButton::Start),
            "SELECT" | "BACK" | "SHARE" | "VIEW" => Some(GamepadButton::Select),
            "L3" | "LEFTTHUMB" => Some(GamepadButton::LeftThumb),
            "R3" | "RIGHTTHUMB" => Some(GamepadButton::RightThumb),
            "NONE" | "OFF" | "DISABLED" => Some(GamepadButton::None),
            _ => None,
        }
    }

    pub const fn to_gilrs(self) -> Option<gilrs::Button> {
        match self {
            GamepadButton::South => Some(gilrs::Button::South),
            GamepadButton::East => Some(gilrs::Button::East),
            GamepadButton::West => Some(gilrs::Button::West),
            GamepadButton::North => Some(gilrs::Button::North),
            GamepadButton::LeftTrigger => Some(gilrs::Button::LeftTrigger),
            GamepadButton::RightTrigger => Some(gilrs::Button::RightTrigger),
            GamepadButton::LeftTrigger2 => Some(gilrs::Button::LeftTrigger2),
            GamepadButton::RightTrigger2 => Some(gilrs::Button::RightTrigger2),
            GamepadButton::Start => Some(gilrs::Button::Start),
            GamepadButton::Select => Some(gilrs::Button::Select),
            GamepadButton::LeftThumb => Some(gilrs::Button::LeftThumb),
            GamepadButton::RightThumb => Some(gilrs::Button::RightThumb),
            GamepadButton::None => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GamepadAction {
    Btn1,
    Btn2,
    Btn12,
    SpeedSwitch,
}

pub fn key_to_string(key: Key) -> &'static str {
    match key {
        Key::ArrowUp => "Up",
        Key::ArrowDown => "Down",
        Key::ArrowLeft => "Left",
        Key::ArrowRight => "Right",
        Key::KeyA => "A",
        Key::KeyB => "B",
        Key::KeyC => "C",
        Key::KeyD => "D",
        Key::KeyE => "E",
        Key::KeyF => "F",
        Key::KeyG => "G",
        Key::KeyH => "H",
        Key::KeyI => "I",
        Key::KeyJ => "J",
        Key::KeyK => "K",
        Key::KeyL => "L",
        Key::KeyM => "M",
        Key::KeyN => "N",
        Key::KeyO => "O",
        Key::KeyP => "P",
        Key::KeyQ => "Q",
        Key::KeyR => "R",
        Key::KeyS => "S",
        Key::KeyT => "T",
        Key::KeyU => "U",
        Key::KeyV => "V",
        Key::KeyW => "W",
        Key::KeyX => "X",
        Key::KeyY => "Y",
        Key::KeyZ => "Z",
        Key::Space => "Space",
        Key::Enter => "Enter",
        Key::ShiftLeft => "LeftShift",
        Key::ShiftRight => "RightShift",
        Key::ControlLeft => "LeftCtrl",
        Key::ControlRight => "RightCtrl",
        Key::AltLeft => "LeftAlt",
        Key::AltRight => "RightAlt",
        Key::Tab => "Tab",
        Key::Backspace => "Backspace",
        Key::Numpad0 => "NumPad0",
        Key::Numpad1 => "NumPad1",
        Key::Numpad2 => "NumPad2",
        Key::Numpad3 => "NumPad3",
        Key::Numpad4 => "NumPad4",
        Key::Numpad5 => "NumPad5",
        Key::Numpad6 => "NumPad6",
        Key::Numpad7 => "NumPad7",
        Key::Numpad8 => "NumPad8",
        Key::Numpad9 => "NumPad9",
        _ => "Z",
    }
}

pub fn string_to_key(s: &str) -> Option<Key> {
    let s_upper = s.trim().to_uppercase();
    match s_upper.as_str() {
        "UP" => Some(Key::ArrowUp),
        "DOWN" => Some(Key::ArrowDown),
        "LEFT" => Some(Key::ArrowLeft),
        "RIGHT" => Some(Key::ArrowRight),
        "A" => Some(Key::KeyA),
        "B" => Some(Key::KeyB),
        "C" => Some(Key::KeyC),
        "D" => Some(Key::KeyD),
        "E" => Some(Key::KeyE),
        "F" => Some(Key::KeyF),
        "G" => Some(Key::KeyG),
        "H" => Some(Key::KeyH),
        "I" => Some(Key::KeyI),
        "J" => Some(Key::KeyJ),
        "K" => Some(Key::KeyK),
        "L" => Some(Key::KeyL),
        "M" => Some(Key::KeyM),
        "N" => Some(Key::KeyN),
        "O" => Some(Key::KeyO),
        "P" => Some(Key::KeyP),
        "Q" => Some(Key::KeyQ),
        "R" => Some(Key::KeyR),
        "S" => Some(Key::KeyS),
        "T" => Some(Key::KeyT),
        "U" => Some(Key::KeyU),
        "V" => Some(Key::KeyV),
        "W" => Some(Key::KeyW),
        "X" => Some(Key::KeyX),
        "Y" => Some(Key::KeyY),
        "Z" => Some(Key::KeyZ),
        "SPACE" => Some(Key::Space),
        "ENTER" | "RETURN" => Some(Key::Enter),
        "LEFTSHIFT" | "SHIFT" => Some(Key::ShiftLeft),
        "RIGHTSHIFT" => Some(Key::ShiftRight),
        "LEFTCTRL" | "CTRL" => Some(Key::ControlLeft),
        "RIGHTCTRL" => Some(Key::ControlRight),
        "LEFTALT" | "ALT" => Some(Key::AltLeft),
        "RIGHTALT" => Some(Key::AltRight),
        "TAB" => Some(Key::Tab),
        "BACKSPACE" => Some(Key::Backspace),
        "NUMPAD0" | "KP0" | "0" => Some(Key::Numpad0),
        "NUMPAD1" | "KP1" | "1" => Some(Key::Numpad1),
        "NUMPAD2" | "KP2" | "2" => Some(Key::Numpad2),
        "NUMPAD3" | "KP3" | "3" => Some(Key::Numpad3),
        "NUMPAD4" | "KP4" | "4" => Some(Key::Numpad4),
        "NUMPAD5" | "KP5" | "5" => Some(Key::Numpad5),
        "NUMPAD6" | "KP6" | "6" => Some(Key::Numpad6),
        "NUMPAD7" | "KP7" | "7" => Some(Key::Numpad7),
        "NUMPAD8" | "KP8" | "8" => Some(Key::Numpad8),
        "NUMPAD9" | "KP9" | "9" => Some(Key::Numpad9),
        "ARROWUP" => Some(Key::ArrowUp),
        "ARROWDOWN" => Some(Key::ArrowDown),
        "ARROWLEFT" => Some(Key::ArrowLeft),
        "ARROWRIGHT" => Some(Key::ArrowRight),
        "SHIFTLEFT" => Some(Key::ShiftLeft),
        "SHIFTRIGHT" => Some(Key::ShiftRight),
        "CONTROLLEFT" => Some(Key::ControlLeft),
        "CONTROLRIGHT" => Some(Key::ControlRight),
        "ALTLEFT" => Some(Key::AltLeft),
        "ALTRIGHT" => Some(Key::AltRight),
        // winit-style letter names such as KeyA
        k if k.len() == 4 && k.starts_with("KEY") => string_to_key(&k[3..]),
        _ => None,
    }
}

#[derive(Debug, Clone)]
pub struct KeyBindings {
    pub profile: InputProfile,
    pub input_device: InputDeviceMode,
    pub crosshair: crate::mcd212::CrosshairMode,
    pub mouse_sensitivity: f32,
    pub pad_speed: crate::input_script::PadSpeed,
    pub up: Key,
    pub down: Key,
    pub left: Key,
    pub right: Key,
    pub btn1: Key,
    pub btn2: Key,
    pub btn12: Key,
    pub pad_btn1: GamepadButton,
    pub pad_btn2: GamepadButton,
    pub pad_btn12: GamepadButton,
    pub pad_speed_btn: GamepadButton,
}

impl KeyBindings {
    pub fn new() -> Self {
        let mut bindings = Self {
            profile: InputProfile::Standard,
            input_device: InputDeviceMode::Gamepad,
            crosshair: crate::mcd212::CrosshairMode::Off,
            mouse_sensitivity: 1.00,
            pad_speed: crate::input_script::PadSpeed::Medium,
            up: Key::ArrowUp,
            down: Key::ArrowDown,
            left: Key::ArrowLeft,
            right: Key::ArrowRight,
            btn1: Key::KeyZ,
            btn2: Key::KeyX,
            btn12: Key::KeyC,
            pad_btn1: GamepadButton::South,
            pad_btn2: GamepadButton::East,
            pad_btn12: GamepadButton::West,
            pad_speed_btn: GamepadButton::LeftTrigger,
        };
        bindings.load_from_ini();
        bindings
    }

    pub fn gamepad_button(&self, action: GamepadAction) -> GamepadButton {
        match action {
            GamepadAction::Btn1 => self.pad_btn1,
            GamepadAction::Btn2 => self.pad_btn2,
            GamepadAction::Btn12 => self.pad_btn12,
            GamepadAction::SpeedSwitch => self.pad_speed_btn,
        }
    }

    pub fn set_gamepad_button(&mut self, action: GamepadAction, btn: GamepadButton) {
        match action {
            GamepadAction::Btn1 => self.pad_btn1 = btn,
            GamepadAction::Btn2 => self.pad_btn2 = btn,
            GamepadAction::Btn12 => self.pad_btn12 = btn,
            GamepadAction::SpeedSwitch => self.pad_speed_btn = btn,
        }
    }

    // User choice: apply and write the ini
    pub fn set_profile(&mut self, profile: InputProfile) {
        self.apply_profile(profile);
        self.save_to_ini();
    }

    fn apply_profile(&mut self, profile: InputProfile) {
        self.profile = profile;
        match profile {
            InputProfile::Standard => {
                self.up = Key::ArrowUp;
                self.down = Key::ArrowDown;
                self.left = Key::ArrowLeft;
                self.right = Key::ArrowRight;
                self.btn1 = Key::KeyZ;
                self.btn2 = Key::KeyX;
                self.btn12 = Key::KeyC;
            }
            InputProfile::Wasd => {
                self.up = Key::KeyW;
                self.down = Key::KeyS;
                self.left = Key::KeyA;
                self.right = Key::KeyD;
                self.btn1 = Key::KeyJ;
                self.btn2 = Key::KeyK;
                self.btn12 = Key::KeyU;
            }
            InputProfile::Numpad => {
                self.up = Key::Numpad8;
                self.down = Key::Numpad2;
                self.left = Key::Numpad4;
                self.right = Key::Numpad6;
                self.btn1 = Key::Numpad1;
                self.btn2 = Key::Numpad0;
                self.btn12 = Key::Numpad3;
            }
            InputProfile::Custom => {
                // Keep custom key configuration intact
            }
        }
    }

    pub fn save_to_ini(&self) {
        let prof_str = match self.profile {
            InputProfile::Standard => "Standard",
            InputProfile::Wasd => "WASD",
            InputProfile::Numpad => "Numpad",
            InputProfile::Custom => "Custom",
        };
        let dev_str = match self.input_device {
            InputDeviceMode::Gamepad => "Gamepad",
            InputDeviceMode::Mouse => "Mouse",
        };
        let content = format!(
            "# OpenCDi Controls Configuration\n\
             # Input Device: Gamepad | Mouse (Exclusive active input device)\n\
             input_device={}\n\
             # Lightgun Crosshair Overlay: Off | Auto (when game hides cursor) | Always\n\
             crosshair={}\n\
             # Mouse sensitivity multiplier (0.50 = 50% recommended for modern high-DPI mice)\n\
             mouse_sensitivity={:.2}\n\
             # Philips CD-i Gamepad (22ER9021) 3-level cursor speed: 1 (Slow) | 2 (Medium) | 3 (Fast)\n\
             pad_speed={}\n\
             # Profile: Standard | WASD | Numpad | Custom\n\
             profile={}\n\n\
             # Custom keyboard bindings (active with profile=Custom or as overrides):\n\
             up={}\n\
             down={}\n\
             left={}\n\
             right={}\n\
             btn1={}\n\
             btn2={}\n\
             btn12={}\n\n\
             # USB Gamepad button mapping (South, East, West, North, L1, R1, L2, R2, Start, Select, L3, R3, None):\n\
             gamepad_btn1={}\n\
             gamepad_btn2={}\n\
             gamepad_btn12={}\n\
             gamepad_speed_btn={}\n",
            dev_str,
            self.crosshair.as_ini_str(),
            self.mouse_sensitivity,
            self.pad_speed.level(),
            prof_str,
            key_to_string(self.up),
            key_to_string(self.down),
            key_to_string(self.left),
            key_to_string(self.right),
            key_to_string(self.btn1),
            key_to_string(self.btn2),
            key_to_string(self.btn12),
            self.pad_btn1.as_ini_str(),
            self.pad_btn2.as_ini_str(),
            self.pad_btn12.as_ini_str(),
            self.pad_speed_btn.as_ini_str(),
        );
        let _ = std::fs::write("opencdi_controls.ini", content);
    }

    pub fn load_from_ini(&mut self) {
        if let Ok(content) = std::fs::read_to_string("opencdi_controls.ini") {
            let mut detected_custom = false;
            for line in content.lines() {
                let trimmed = line.trim();
                if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
                    continue;
                }
                let parts: Vec<&str> = trimmed.split('=').map(|s| s.trim()).collect();
                if parts.len() == 2 {
                    match parts[0].to_lowercase().as_str() {
                        "input_device" => match parts[1].to_lowercase().as_str() {
                            "mouse" => self.input_device = InputDeviceMode::Mouse,
                            _ => self.input_device = InputDeviceMode::Gamepad,
                        },
                        "crosshair" => {
                            if let Some(m) = crate::mcd212::CrosshairMode::from_str_opt(parts[1]) {
                                self.crosshair = m;
                            }
                        }
                        "mouse_sensitivity" | "sensitivity" => {
                            let clean = parts[1].trim_end_matches('%');
                            if let Ok(val) = clean.parse::<f32>() {
                                let factor = if val > 5.0 { val / 100.0 } else { val };
                                self.mouse_sensitivity = factor.clamp(0.05, 10.0);
                            }
                        },
                        "pad_speed" => {
                            if let Ok(lvl) = parts[1].parse::<u8>() {
                                self.pad_speed = crate::input_script::PadSpeed::from_level(lvl);
                            } else {
                                self.pad_speed = match parts[1].to_lowercase().as_str() {
                                    "low" | "slow" => crate::input_script::PadSpeed::Low,
                                    "high" | "fast" => crate::input_script::PadSpeed::High,
                                    _ => crate::input_script::PadSpeed::Medium,
                                };
                            }
                        },
                        "profile" => match parts[1].to_lowercase().as_str() {
                            "wasd" => self.apply_profile(InputProfile::Wasd),
                            "numpad" => self.apply_profile(InputProfile::Numpad),
                            "custom" => {
                                self.profile = InputProfile::Custom;
                                detected_custom = true;
                            }
                            _ => self.apply_profile(InputProfile::Standard),
                        },
                        "up" => if let Some(k) = string_to_key(parts[1]) { self.up = k; detected_custom = true; }
                        "down" => if let Some(k) = string_to_key(parts[1]) { self.down = k; detected_custom = true; }
                        "left" => if let Some(k) = string_to_key(parts[1]) { self.left = k; detected_custom = true; }
                        "right" => if let Some(k) = string_to_key(parts[1]) { self.right = k; detected_custom = true; }
                        "btn1" => if let Some(k) = string_to_key(parts[1]) { self.btn1 = k; detected_custom = true; }
                        "btn2" => if let Some(k) = string_to_key(parts[1]) { self.btn2 = k; detected_custom = true; }
                        "btn12" | "btn3" => if let Some(k) = string_to_key(parts[1]) { self.btn12 = k; detected_custom = true; }
                        "gamepad_btn1" => if let Some(b) = GamepadButton::from_ini_str(parts[1]) { self.pad_btn1 = b; }
                        "gamepad_btn2" => if let Some(b) = GamepadButton::from_ini_str(parts[1]) { self.pad_btn2 = b; }
                        "gamepad_btn12" | "gamepad_btn3" => if let Some(b) = GamepadButton::from_ini_str(parts[1]) { self.pad_btn12 = b; }
                        "gamepad_speed_btn" => if let Some(b) = GamepadButton::from_ini_str(parts[1]) { self.pad_speed_btn = b; }
                        _ => {}
                    }
                }
            }
            if detected_custom && self.profile == InputProfile::Custom {
                info!("Comandi personalizzati caricati da opencdi_controls.ini: up={:?}, down={:?}, left={:?}, right={:?}, btn1={:?}, btn2={:?}",
                    self.up, self.down, self.left, self.right, self.btn1, self.btn2);
            }
        } else {
            self.save_to_ini();
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScaleMode {
    #[default]
    FitWindow,
    FitHeight,
    Integer,
}

impl ScaleMode {
    pub fn as_ini_str(self) -> &'static str {
        match self {
            ScaleMode::FitWindow => "fit_window",
            ScaleMode::FitHeight => "fit_height",
            ScaleMode::Integer => "integer",
        }
    }

    pub fn from_ini_str(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "fit_window" | "fit" | "aspect" | "window" => Some(ScaleMode::FitWindow),
            "fit_height" | "fill_height" | "height" | "4:3" => Some(ScaleMode::FitHeight),
            "integer" | "pixel" => Some(ScaleMode::Integer),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ScaleMode::FitWindow => "Fit Window (Full Frame 768x560)",
            ScaleMode::FitHeight => "Fill Height (Crop Vertical Borders, 4:3)",
            ScaleMode::Integer => "Integer Scaling (Pixel-Perfect)",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScanlinesMode {
    #[default]
    Off,
    Light,
    Medium,
    Strong,
}

impl ScanlinesMode {
    pub fn as_ini_str(self) -> &'static str {
        match self {
            ScanlinesMode::Off => "off",
            ScanlinesMode::Light => "light",
            ScanlinesMode::Medium => "medium",
            ScanlinesMode::Strong => "strong",
        }
    }

    pub fn from_ini_str(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "off" | "none" | "0" | "false" => Some(ScanlinesMode::Off),
            "light" | "25" | "25%" | "low" => Some(ScanlinesMode::Light),
            "medium" | "50" | "50%" | "on" | "true" | "1" => Some(ScanlinesMode::Medium),
            "strong" | "75" | "75%" | "high" | "heavy" => Some(ScanlinesMode::Strong),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ScanlinesMode::Off => "Off",
            ScanlinesMode::Light => "Light (25%)",
            ScanlinesMode::Medium => "Medium (50%)",
            ScanlinesMode::Strong => "Strong (75%)",
        }
    }

    pub const fn darken_alpha(self) -> f32 {
        match self {
            ScanlinesMode::Off => 0.0,
            ScanlinesMode::Light => 0.25,
            ScanlinesMode::Medium => 0.50,
            ScanlinesMode::Strong => 0.75,
        }
    }

    pub const fn keep_num_256(self) -> u32 {
        match self {
            ScanlinesMode::Off => 256,
            ScanlinesMode::Light => 192,
            ScanlinesMode::Medium => 128,
            ScanlinesMode::Strong => 64,
        }
    }
}

pub enum GuiAction {
    InsertDisc(PathBuf),
    OpenDisc(PathBuf),
    EjectDisc,
    Reset,
    Exit,
    SetProfile(InputProfile),
    SetInputDevice(InputDeviceMode),
    SetCrosshair(crate::mcd212::CrosshairMode),
    CycleCrosshair,
    SetMouseSensitivity(f32),
    SetPadSpeed(crate::input_script::PadSpeed),
    CyclePadSpeed,
    SetGamepadButton(GamepadAction, GamepadButton),
    ReloadControls,
    ToggleReleaseMouse,
    ToggleMute,
    VolumeUp,
    VolumeDown,
    SetAudioLatency(crate::audio::AudioLatency),
    ToggleFullscreen,
    ToggleExclusiveFullscreen,
    ToggleDeinterlace,
    SetScaleMode(ScaleMode),
    SetScanlines(ScanlinesMode),
    ToggleAutoBoot,
    TakeScreenshot,
    SetVideoMode(crate::mcd212::VideoMode),
    ToggleWaitStates,
    ToggleDvc,
    ShowHelp,
    ShowAbout,
    CheckForUpdates,
    ToggleAutoUpdate,
    QuickSaveState,
    QuickLoadState,
    SaveState(usize),
    LoadState(usize),
    ClearNvram,
    OpenFeedback,
    SelectBios(PathBuf),
    OpenBiosDialog,
    OpenBiosFolder,
    ShowBiosInfo,
    SelectDvc(PathBuf),
    OpenDvcFolder,
}

static PENDING_ACTIONS: Mutex<Vec<GuiAction>> = Mutex::new(Vec::new());

pub fn pop_action() -> Option<GuiAction> {
    let mut actions = PENDING_ACTIONS.lock().unwrap();
    if actions.is_empty() {
        None
    } else {
        Some(actions.remove(0))
    }
}

pub fn push_action(action: GuiAction) {
    PENDING_ACTIONS.lock().unwrap().push(action);
}

pub const MAX_RECENT_IMAGES: usize = 10;
const RECENT_FILE: &str = "opencdi_recent.txt";

static RECENT_IMAGES: Mutex<Option<Vec<PathBuf>>> = Mutex::new(None);

// Reads opencdi_recent.txt: one path per line, newest first, missing files skipped
fn load_recent_images() -> Vec<PathBuf> {
    let mut list: Vec<PathBuf> = Vec::new();
    if let Ok(content) = std::fs::read_to_string(RECENT_FILE) {
        for line in content.lines().map(str::trim).filter(|l| !l.is_empty()) {
            let p = PathBuf::from(line);
            if (p.exists() || crate::cdrom::parse_drive_letter(&p).is_some()) && !list.contains(&p) && list.len() < MAX_RECENT_IMAGES {
                list.push(p);
            }
        }
    }
    list
}

fn save_recent_images(list: &[PathBuf]) {
    let content: String = list.iter().take(MAX_RECENT_IMAGES).map(|p| format!("{}\n", p.to_string_lossy())).collect();
    let _ = std::fs::write(RECENT_FILE, content);
}

/// The recent disc images, newest first (at most `MAX_RECENT_IMAGES`).
pub fn recent_images() -> Vec<PathBuf> {
    RECENT_IMAGES.lock().unwrap().get_or_insert_with(load_recent_images).clone()
}

/// Moves `path` to the front of the recent list and saves it.
pub fn add_recent_image(path: &std::path::Path) {
    let mut guard = RECENT_IMAGES.lock().unwrap();
    let list = guard.get_or_insert_with(load_recent_images);
    // Stored absolute so the list works from any working directory; drive letters stay as given
    let p = if crate::cdrom::parse_drive_letter(path).is_some() { path.to_path_buf() } else { std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf()) };
    list.retain(|x| x != &p);
    list.insert(0, p);
    list.truncate(MAX_RECENT_IMAGES);
    save_recent_images(list);
}

pub fn clear_recent_images() {
    *RECENT_IMAGES.lock().unwrap() = Some(Vec::new());
    save_recent_images(&[]);
}

/// Window title for a loaded disc: the image name, or the drive for a physical disc.
pub fn disc_display_name(path: &std::path::Path) -> String {
    match crate::cdrom::parse_drive_letter(path) {
        Some(letter) => format!("Real Optical CD Drive ({}:)", letter),
        None => path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "CD-i Disc".to_string()),
    }
}

pub const CONFIG_FILE: &str = "opencdi.ini";

pub fn load_saved_bios() -> Option<PathBuf> {
    if let Ok(content) = std::fs::read_to_string(CONFIG_FILE) {
        for line in content.lines().map(str::trim) {
            if line.starts_with('#') || line.starts_with(';') { continue; }
            if let Some((k, v)) = line.split_once('=') {
                if k.trim().eq_ignore_ascii_case("bios_path") || k.trim().eq_ignore_ascii_case("bios") {
                    let p = PathBuf::from(v.trim());
                    if p.is_file() {
                        return Some(p);
                    }
                }
            }
        }
    }
    None
}

pub fn save_bios_preference(path: &std::path::Path) {
    let mut lines = Vec::new();
    let mut found = false;
    if let Ok(content) = std::fs::read_to_string(CONFIG_FILE) {
        for line in content.lines() {
            let trimmed = line.trim();
            if let Some((k, _)) = trimmed.split_once('=') {
                if k.trim().eq_ignore_ascii_case("bios_path") || k.trim().eq_ignore_ascii_case("bios") {
                    lines.push(format!("bios_path={}", path.display()));
                    found = true;
                    continue;
                }
            }
            lines.push(line.to_string());
        }
    }
    if !found {
        if lines.is_empty() {
            lines.push("# OpenCDi Emulator Configuration".to_string());
        }
        lines.push(format!("bios_path={}", path.display()));
    }
    let _ = std::fs::write(CONFIG_FILE, lines.join("\n") + "\n");
}

fn dvc_key(board: crate::bus::BoardKind) -> &'static str {
    match board {
        crate::bus::BoardKind::Mono1 => "dvc_path_mono1",
        crate::bus::BoardKind::Mono4 => "dvc_path_mono4",
    }
}

// Per-board key first, then the legacy shared `dvc_path`; the caller checks the ROM fits the board.
pub fn load_saved_dvc(board: crate::bus::BoardKind) -> Option<PathBuf> {
    let content = std::fs::read_to_string(CONFIG_FILE).ok()?;
    let find = |names: &[&str]| {
        content.lines().map(str::trim).filter(|l| !l.starts_with('#') && !l.starts_with(';')).find_map(|l| {
            let (k, v) = l.split_once('=')?;
            let p = PathBuf::from(v.trim());
            (names.iter().any(|n| k.trim().eq_ignore_ascii_case(n)) && p.is_file()).then_some(p)
        })
    };
    find(&[dvc_key(board)]).or_else(|| find(&["dvc_path", "dvc"]))
}

pub fn save_dvc_preference(board: crate::bus::BoardKind, path: &std::path::Path) {
    let key = dvc_key(board);
    let mut lines = Vec::new();
    let mut found = false;
    if let Ok(content) = std::fs::read_to_string(CONFIG_FILE) {
        for line in content.lines() {
            if let Some((k, _)) = line.trim().split_once('=') {
                if k.trim().eq_ignore_ascii_case(key) {
                    lines.push(format!("{}={}", key, path.display()));
                    found = true;
                    continue;
                }
            }
            lines.push(line.to_string());
        }
    }
    if !found {
        if lines.is_empty() {
            lines.push("# OpenCDi Emulator Configuration".to_string());
        }
        lines.push(format!("{}={}", key, path.display()));
    }
    let _ = std::fs::write(CONFIG_FILE, lines.join("\n") + "\n");
}

pub fn load_string_preference(key: &str) -> Option<String> {
    let content = std::fs::read_to_string(CONFIG_FILE).ok()?;
    for line in content.lines().map(str::trim) {
        if line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            if k.trim().eq_ignore_ascii_case(key) {
                return Some(v.trim().to_string());
            }
        }
    }
    None
}

pub fn save_string_preference(key: &str, val: &str) {
    let mut lines = Vec::new();
    let mut found = false;
    if let Ok(content) = std::fs::read_to_string(CONFIG_FILE) {
        for line in content.lines() {
            if let Some((k, _)) = line.trim().split_once('=') {
                if k.trim().eq_ignore_ascii_case(key) {
                    lines.push(format!("{}={}", key, val));
                    found = true;
                    continue;
                }
            }
            lines.push(line.to_string());
        }
    }
    if !found {
        if lines.is_empty() {
            lines.push("# OpenCDi Emulator Configuration".to_string());
        }
        lines.push(format!("{}={}", key, val));
    }
    let _ = std::fs::write(CONFIG_FILE, lines.join("\n") + "\n");
}

pub fn load_bool_preference(key: &str, default: bool) -> bool {
    match load_string_preference(key) {
        Some(v) => matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "on" | "yes"),
        None => default,
    }
}

pub fn save_bool_preference(key: &str, value: bool) {
    save_string_preference(key, if value { "on" } else { "off" });
}

pub fn load_scale_mode() -> ScaleMode {
    load_string_preference("scale_mode")
        .and_then(|v| ScaleMode::from_ini_str(&v))
        .unwrap_or_default()
}

pub fn save_scale_mode(mode: ScaleMode) {
    save_string_preference("scale_mode", mode.as_ini_str());
}

pub fn load_scanlines_mode() -> ScanlinesMode {
    load_string_preference("scanlines")
        .and_then(|v| ScanlinesMode::from_ini_str(&v))
        .unwrap_or_default()
}

pub fn save_scanlines_mode(mode: ScanlinesMode) {
    save_string_preference("scanlines", mode.as_ini_str());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_mode_ini_round_trip() {
        for mode in [ScaleMode::FitWindow, ScaleMode::FitHeight, ScaleMode::Integer] {
            assert_eq!(ScaleMode::from_ini_str(mode.as_ini_str()), Some(mode));
        }
        assert_eq!(ScaleMode::from_ini_str("fill_height"), Some(ScaleMode::FitHeight));
        assert_eq!(ScaleMode::from_ini_str("unknown"), None);
    }

    #[test]
    fn scanlines_mode_ini_round_trip_and_factors() {
        for mode in [ScanlinesMode::Off, ScanlinesMode::Light, ScanlinesMode::Medium, ScanlinesMode::Strong] {
            assert_eq!(ScanlinesMode::from_ini_str(mode.as_ini_str()), Some(mode));
        }
        assert_eq!(ScanlinesMode::from_ini_str("none"), Some(ScanlinesMode::Off));
        assert_eq!(ScanlinesMode::from_ini_str("25%"), Some(ScanlinesMode::Light));
        assert_eq!(ScanlinesMode::from_ini_str("on"), Some(ScanlinesMode::Medium));
        assert_eq!(ScanlinesMode::from_ini_str("75%"), Some(ScanlinesMode::Strong));
        assert_eq!(ScanlinesMode::from_ini_str("bogus"), None);

        assert_eq!(ScanlinesMode::Off.darken_alpha(), 0.0);
        assert_eq!(ScanlinesMode::Light.darken_alpha(), 0.25);
        assert_eq!(ScanlinesMode::Medium.darken_alpha(), 0.50);
        assert_eq!(ScanlinesMode::Strong.darken_alpha(), 0.75);
        assert_eq!(ScanlinesMode::Off.keep_num_256(), 256);
        assert_eq!(ScanlinesMode::Light.keep_num_256(), 192);
        assert_eq!(ScanlinesMode::Medium.keep_num_256(), 128);
        assert_eq!(ScanlinesMode::Strong.keep_num_256(), 64);
    }

    #[test]
    fn crosshair_mode_ini_round_trip() {
        use crate::mcd212::CrosshairMode;
        for mode in [CrosshairMode::Off, CrosshairMode::Auto, CrosshairMode::Always] {
            assert_eq!(CrosshairMode::from_str_opt(mode.as_ini_str()), Some(mode));
        }
    }

    #[test]
    fn gamepad_button_ini_round_trip_and_aliases() {
        for btn in GamepadButton::ALL {
            assert_eq!(GamepadButton::from_ini_str(btn.as_ini_str()), Some(btn));
            assert_eq!(btn.to_gilrs().is_none(), btn == GamepadButton::None);
        }
        assert_eq!(GamepadButton::from_ini_str("Cross"), Some(GamepadButton::South));
        assert_eq!(GamepadButton::from_ini_str("Circle"), Some(GamepadButton::East));
        assert_eq!(GamepadButton::from_ini_str("Square"), Some(GamepadButton::West));
        assert_eq!(GamepadButton::from_ini_str("Triangle"), Some(GamepadButton::North));
        assert_eq!(GamepadButton::from_ini_str("LB"), Some(GamepadButton::LeftTrigger));
        assert_eq!(GamepadButton::from_ini_str("RT"), Some(GamepadButton::RightTrigger2));
        assert_eq!(GamepadButton::from_ini_str("Disabled"), Some(GamepadButton::None));
        assert_eq!(GamepadButton::from_ini_str("invalid"), None);
    }
}
