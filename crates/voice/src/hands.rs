//! Sees the screen, moves the mouse and types, on Hyprland. The agent calls it as
//! `kepler-voice hands <action>`. Coordinates are those of the last image, one point per pixel.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::fd::AsRawFd;
use std::process::Command;
use std::thread;
use std::time::Duration;

use serde_json::{json, Value};

const LEFT: u16 = 0x110;
const RIGHT: u16 = 0x111;
const EV_SYN: u16 = 0;
const EV_KEY: u16 = 1;
const EV_REL: u16 = 2;
const REL_WHEEL: u16 = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Hand {
    Screen,
    Click {
        x: i32,
        y: i32,
        button: u16,
        times: u8,
    },
    Move {
        x: i32,
        y: i32,
    },
    Scroll(i32),
    Type(String),
    Key(Vec<String>),
}

pub fn parse(words: &[String]) -> Result<Hand, String> {
    let number = |at: usize| {
        words
            .get(at)
            .and_then(|w| w.parse::<i32>().ok())
            .ok_or("two whole numbers are needed")
    };
    let point = || Ok::<_, String>((number(1)?, number(2)?));
    let click = |button, times| {
        point().map(|(x, y)| Hand::Click {
            x,
            y,
            button,
            times,
        })
    };
    match words.first().map(String::as_str) {
        Some("screen") => Ok(Hand::Screen),
        Some("click") => click(LEFT, 1),
        Some("double") => click(LEFT, 2),
        Some("right") => click(RIGHT, 1),
        Some("move") => point().map(|(x, y)| Hand::Move { x, y }),
        Some("scroll") => words.get(1).and_then(|w| w.parse().ok()).filter(|n: &i32| n.abs() <= 50).map(Hand::Scroll).ok_or("scroll wants a number up to 50".into()),
        Some("type") if words.len() > 1 => Ok(Hand::Type(words[1..].join(" "))),
        Some("key") if words.len() == 2 => {
            let keys: Vec<String> = words[1].split('+').map(str::to_string).collect();
            let plain = |k: &String| !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            if keys.iter().all(plain) { Ok(Hand::Key(keys)) } else { Err("a key is written like ctrl+s or Return".into()) }
        }
        _ => Err("screen | click X Y | double X Y | right X Y | move X Y | scroll N | type TEXT | key NAME".into()),
    }
}

/// `ctrl+shift+t` for wtype.
fn key_arguments(keys: &[String]) -> Vec<String> {
    let Some((last, held)) = keys.split_last() else {
        return vec![];
    };
    let held: Vec<String> = held
        .iter()
        .map(|k| k.to_lowercase())
        .map(|k| if k == "super" { "logo".into() } else { k })
        .collect();
    let mut out: Vec<String> = held
        .iter()
        .flat_map(|k| ["-M".to_string(), k.clone()])
        .collect();
    out.extend(["-k".to_string(), last.clone()]);
    out.extend(
        held.iter()
            .rev()
            .flat_map(|k| ["-m".to_string(), k.clone()]),
    );
    out
}

fn run(program: &str, arguments: &[String]) -> Result<Vec<u8>, String> {
    let done = Command::new(program)
        .args(arguments)
        .output()
        .map_err(|e| format!("{program}: {e}"))?;
    if done.status.success() {
        Ok(done.stdout)
    } else {
        Err(format!(
            "{program}: {}",
            String::from_utf8_lossy(&done.stderr).trim()
        ))
    }
}

struct Monitor {
    name: String,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

/// The monitor with the focus, in layout points: pixels divided by its scale.
fn monitor(list: &Value) -> Option<Monitor> {
    let found = list.as_array()?.iter().find(|m| m["focused"] == true)?;
    let scale = found["scale"].as_f64().filter(|s| *s > 0.0)?;
    let turned = found["transform"].as_i64().unwrap_or(0) % 2 == 1;
    let size = |key: &str| found[key].as_f64().map(|n| (n / scale).round() as i32);
    let (width, height) = (size("width")?, size("height")?);
    let (width, height) = if turned {
        (height, width)
    } else {
        (width, height)
    };
    let at = |key: &str| found[key].as_i64().map(|n| n as i32);
    Some(Monitor {
        name: found["name"].as_str()?.into(),
        x: at("x")?,
        y: at("y")?,
        width,
        height,
    })
}

fn focused() -> Result<Monitor, String> {
    let list = run("hyprctl", &["-j".into(), "monitors".into()])?;
    serde_json::from_slice(&list)
        .ok()
        .and_then(|l| monitor(&l))
        .ok_or_else(|| "no monitor has the focus".into())
}

fn go_to(x: i32, y: i32) -> Result<(), String> {
    let on = focused()?;
    if !(0..on.width).contains(&x) || !(0..on.height).contains(&y) {
        return Err(format!("the screen is {}x{}", on.width, on.height));
    }
    let lua = format!(
        "hl.dsp.cursor.move({{ x = {}, y = {} }})",
        on.x + x,
        on.y + y
    );
    run("hyprctl", &["dispatch".into(), lua]).map(|_| ())
}

pub fn act(hand: Hand) -> Result<Value, String> {
    match hand {
        Hand::Screen => {
            let on = focused()?;
            let folder = std::env::var("XDG_RUNTIME_DIR").map_err(|_| "no runtime folder")?;
            let image = format!("{folder}/kepler-voice-screen.png");
            run(
                "grim",
                &["-s".into(), "1".into(), "-o".into(), on.name, image.clone()],
            )?;
            Ok(json!({ "image": image, "width": on.width, "height": on.height }))
        }
        Hand::Move { x, y } => go_to(x, y).map(|()| json!({ "moved": [x, y] })),
        Hand::Click {
            x,
            y,
            button,
            times,
        } => {
            let mut mouse = Mouse::new()?;
            go_to(x, y)?;
            for _ in 0..times {
                mouse.click(button)?;
            }
            Ok(json!({ "clicked": [x, y] }))
        }
        Hand::Scroll(lines) => Mouse::new()?
            .scroll(lines)
            .map(|()| json!({ "scrolled": lines })),
        Hand::Type(text) => run("wtype", &["--".into(), text]).map(|_| json!({ "typed": true })),
        Hand::Key(keys) => {
            run("wtype", &key_arguments(&keys)).map(|_| json!({ "pressed": keys.join("+") }))
        }
    }
}

/// What is on the screen: the program that gets the keys, and the titles of the windows that are shown.
pub struct Front {
    pub class: String,
    pub titles: Vec<String>,
}

fn shown(monitors: &Value, windows: &Value, active: &Value) -> Option<Front> {
    let on = monitors.as_array()?.iter().find(|m| m["focused"] == true)?;
    let spaces = [&on["activeWorkspace"]["id"], &on["specialWorkspace"]["id"]];
    let titles = windows
        .as_array()?
        .iter()
        .filter(|w| spaces.contains(&&w["workspace"]["id"]))
        .filter_map(|w| w["title"].as_str().map(str::to_string))
        .collect();
    Some(Front {
        class: active["class"].as_str()?.into(),
        titles,
    })
}

pub fn front() -> Option<Front> {
    let ask = |what: &str| {
        let answer = run("hyprctl", &["-j".into(), what.into()]).ok()?;
        serde_json::from_slice::<Value>(&answer).ok()
    };
    shown(&ask("monitors")?, &ask("clients")?, &ask("activewindow")?)
}

/// A mouse of the kernel (`/dev/uinput`), alive for one action.
struct Mouse(File);

#[repr(C)]
struct Setup {
    id: [u16; 4],
    name: [u8; 80],
    effects: u32,
}

// From linux/uinput.h.
const SET_EVENT: libc::c_ulong = 0x4004_5564;
const SET_KEY: libc::c_ulong = 0x4004_5565;
const SET_RELATIVE: libc::c_ulong = 0x4004_5566;
const SETUP: libc::c_ulong = 0x405c_5503;
const CREATE: libc::c_ulong = 0x5501;

impl Mouse {
    fn new() -> Result<Self, String> {
        let file = OpenOptions::new()
            .write(true)
            .open("/dev/uinput")
            .map_err(|e| format!("/dev/uinput: {e}"))?;
        let device = file.as_raw_fd();
        let mut setup = Setup {
            id: [3, 0x4b50, 1, 1],
            name: [0; 80],
            effects: 0,
        };
        setup.name[..18].copy_from_slice(b"kepler-voice mouse");
        let bits: [(libc::c_ulong, u16); 7] = [
            (SET_EVENT, EV_KEY),
            (SET_EVENT, EV_REL),
            (SET_KEY, LEFT),
            (SET_KEY, RIGHT),
            (SET_RELATIVE, 0),
            (SET_RELATIVE, 1),
            (SET_RELATIVE, REL_WHEEL),
        ];
        // SAFETY: the descriptor is open for the whole block, the integer requests take an int, and `Setup`
        // has the layout and the size (92 bytes) that the request number carries.
        let made = unsafe {
            bits.iter()
                .all(|(request, bit)| libc::ioctl(device, *request, libc::c_int::from(*bit)) >= 0)
                && libc::ioctl(device, SETUP, &setup) >= 0
                && libc::ioctl(device, CREATE) >= 0
        };
        if !made {
            return Err(format!("/dev/uinput: {}", std::io::Error::last_os_error()));
        }
        // The desktop needs a moment to notice a new mouse.
        thread::sleep(Duration::from_millis(250));
        Ok(Self(file))
    }

    fn event(&mut self, kind: u16, code: u16, value: i32) -> Result<(), String> {
        let mut bytes = vec![0u8; std::mem::size_of::<libc::timeval>()];
        bytes.extend(kind.to_ne_bytes());
        bytes.extend(code.to_ne_bytes());
        bytes.extend(value.to_ne_bytes());
        self.0.write_all(&bytes).map_err(|e| e.to_string())
    }

    fn send(&mut self, kind: u16, code: u16, value: i32) -> Result<(), String> {
        self.event(kind, code, value)?;
        self.event(EV_SYN, 0, 0)?;
        thread::sleep(Duration::from_millis(40));
        Ok(())
    }

    fn click(&mut self, button: u16) -> Result<(), String> {
        self.send(EV_KEY, button, 1)?;
        self.send(EV_KEY, button, 0)
    }

    fn scroll(&mut self, lines: i32) -> Result<(), String> {
        (0..lines.abs()).try_for_each(|_| self.send(EV_REL, REL_WHEEL, lines.signum()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(line: &str) -> Result<Hand, String> {
        parse(&line.split(' ').map(str::to_string).collect::<Vec<_>>())
    }

    #[test]
    fn actions_are_read_and_nonsense_is_refused() {
        assert_eq!(
            read("click 10 20"),
            Ok(Hand::Click {
                x: 10,
                y: 20,
                button: LEFT,
                times: 1
            })
        );
        assert_eq!(read("type a b; c"), Ok(Hand::Type("a b; c".into())));
        for bad in ["", "click 10", "scroll 900", "key ctrl+", "key a;b", "fly"] {
            assert!(read(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn keys_are_released_in_reverse() {
        let keys = ["ctrl", "Super", "t"].map(String::from);
        assert_eq!(
            key_arguments(&keys).join(" "),
            "-M ctrl -M logo -k t -m logo -m ctrl"
        );
    }

    #[test]
    fn a_scaled_or_turned_screen_is_measured_in_points() {
        let list = json!([{"focused": false}, {"focused": true, "name": "A", "x": 1920, "y": 0, "width": 2880, "height": 1800, "scale": 1.5, "transform": 1}]);
        let on = monitor(&list).unwrap();
        assert_eq!((on.x, on.width, on.height), (1920, 1200, 1920));
        assert_eq!(std::mem::size_of::<Setup>(), 92);
    }
}
