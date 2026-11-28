//! What is plugged into the Kode Dot's expansion header J3: Espressif's own
//! virtual parts, the `.wasm` modules esp-emu runs inside itself.
//!
//! J3 is fourteen positions, each a P4 GPIO through 68 R (kode-sdk's
//! `kbsp_pins.h`), every one matrix-routed: an app puts its I2C, SPI, UART,
//! PWM or plain I/O on whichever positions it likes, so a part goes on the
//! positions a person picks, and the app is told the same ones. Six of them
//! (EXP8 to EXP12 and EXP14) reach ADC1: an analog part goes only there.
//!
//! esp-emu places its parts when it starts, from a board file
//! (`--cosim-board`), and takes none in or out while it runs: a Kode Dot that
//! is on restarts with J3 as it now is, as one would plug a sensor in with the
//! board off. The parts are the ones Espressif publishes with esp-emu, in its
//! examples kit, fetched once for the esp-emu kode-emu runs.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::emu::ESP_EMU_VERSION;

/// J3's positions 1 to 14, as P4 GPIOs (kode-sdk `KBSP_PIN_EXP_1..14`).
pub const J3: [u8; 14] = [8, 9, 10, 11, 12, 13, 14, 21, 19, 20, 17, 18, 15, 16];

/// The GPIO behind position @pos (1 to 14).
pub fn gpio(pos: u8) -> Option<u8> {
    J3.get(usize::from(pos).checked_sub(1)?).copied()
}

/// Whether position @pos reaches the ADC (kode-sdk `KBSP_EXP[].adc_chan`).
pub fn analog(pos: u8) -> bool {
    matches!(pos, 8..=12 | 14)
}

/// What a part's pin is to the chip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wire {
    /// A digital line: GPIO, PWM, a bus's.
    Digital,
    /// An I2C bus's line: two I2C parts may share SCL and SDA.
    I2c,
    /// A voltage on an ADC pad.
    Analog,
}

/// A control the page shows for a part.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Control {
    /// Held down: the first interaction, let go: the second.
    Hold(&'static str, &'static str, &'static str),
    /// One interaction a click.
    Tap(&'static str, &'static str),
    /// `set:QUANTITY=VALUE` from a slider: quantity, label, min, max, step, start.
    Set(&'static str, &'static str, f32, f32, f32, f32),
    /// The part draws a picture: `part NAME render`.
    Screen,
}

/// One kind of part Espressif publishes.
#[derive(Debug, PartialEq)]
pub struct Kind {
    /// What the page calls it.
    pub id: &'static str,
    /// Its module in the kit.
    pub module: &'static str,
    pub label: &'static str,
    /// Its pins, by the names its module gives them.
    pub pins: &'static [(&'static str, Wire)],
    pub controls: &'static [Control],
}

use Control::{Hold, Screen, Set, Tap};
use Wire::{Analog, Digital, I2c};

/// The parts that make sense on J3: no camera (DVP needs more pins than J3
/// has), no audio (the Kode Dot's own codec holds the I2S), no watchdog (J3
/// has no EN).
pub const KINDS: &[Kind] = &[
    Kind {
        id: "pushbutton",
        module: "pushbutton.wasm",
        label: "Push button",
        pins: &[("A", Digital)],
        controls: &[Hold("Press", "press", "release")],
    },
    Kind {
        id: "potentiometer",
        module: "potentiometer.wasm",
        label: "Potentiometer",
        pins: &[("W", Analog)],
        controls: &[Set("position", "Position %", 0.0, 100.0, 1.0, 50.0)],
    },
    Kind {
        id: "ntc_thermistor",
        module: "ntc_thermistor.wasm",
        label: "NTC thermistor",
        pins: &[("OUT", Analog)],
        controls: &[Set("temperature", "Temperature °C", -20.0, 80.0, 0.5, 25.0)],
    },
    Kind {
        id: "sht31",
        module: "sht31.wasm",
        label: "SHT31 temperature and humidity (I2C)",
        pins: &[("SCL", I2c), ("SDA", I2c)],
        controls: &[
            Set("temperature", "Temperature °C", -10.0, 60.0, 0.5, 25.0),
            Set("humidity", "Humidity %", 0.0, 100.0, 1.0, 50.0),
        ],
    },
    Kind {
        id: "ssd1306",
        module: "ssd1306.wasm",
        label: "SSD1306 OLED 128×64 (I2C)",
        pins: &[("SCL", I2c), ("SDA", I2c)],
        controls: &[Screen],
    },
    Kind {
        id: "tmp123",
        module: "tmp123.wasm",
        label: "TMP123 thermometer (SPI)",
        pins: &[("CS", Digital), ("SCK", Digital), ("SO", Digital)],
        controls: &[Set("temperature", "Temperature °C", -20.0, 80.0, 0.5, 25.0)],
    },
    Kind {
        id: "mhz19b",
        module: "mhz19b.wasm",
        label: "MH-Z19B CO₂ (UART)",
        pins: &[("TX", Digital), ("RX", Digital)],
        controls: &[Tap("More CO₂", "more"), Tap("Less CO₂", "less")],
    },
    Kind {
        id: "ky040",
        module: "ky040.wasm",
        label: "KY-040 rotary encoder",
        pins: &[("CLK", Digital), ("DT", Digital), ("SW", Digital)],
        controls: &[Tap("⟲", "ccw"), Tap("⟳", "cw"), Hold("Press", "press", "release")],
    },
    Kind { id: "sg90", module: "sg90.wasm", label: "SG90 servo", pins: &[("SIG", Digital)], controls: &[] },
    Kind {
        id: "dht22",
        module: "dht22.wasm",
        label: "DHT22 temperature and humidity",
        pins: &[("DATA", Digital)],
        controls: &[
            Set("temperature", "Temperature °C", -20.0, 60.0, 0.5, 25.0),
            Set("humidity", "Humidity %", 0.0, 100.0, 1.0, 50.0),
        ],
    },
    Kind { id: "ws2812", module: "ws2812.wasm", label: "WS2812 LED strip", pins: &[("DIN", Digital)], controls: &[] },
];

pub fn kind(id: &str) -> Option<&'static Kind> {
    KINDS.iter().find(|k| k.id == id)
}

/// The catalogue, for the page.
pub fn catalogue() -> Value {
    let kinds: Vec<Value> = KINDS
        .iter()
        .map(|k| {
            let controls: Vec<Value> = k
                .controls
                .iter()
                .map(|c| match *c {
                    Hold(label, down, up) => json!({"hold": label, "down": down, "up": up}),
                    Tap(label, input) => json!({"tap": label, "input": input}),
                    Set(q, label, min, max, step, start) => {
                        json!({"set": q, "label": label, "min": min, "max": max, "step": step, "start": start})
                    }
                    Screen => json!({"screen": true}),
                })
                .collect();
            let pins: Vec<Value> = k.pins.iter().map(|(n, w)| json!({"name": n, "analog": *w == Analog})).collect();
            json!({"id": k.id, "label": k.label, "pins": pins, "controls": controls})
        })
        .collect();
    let positions: Vec<Value> = (1..=14u8).map(|p| json!({"pos": p, "gpio": gpio(p), "analog": analog(p)})).collect();
    json!({"kinds": kinds, "positions": positions})
}

/// One part plugged into J3: its name (what `part NAME ...` calls it), its
/// kind, and the position each of its pins is on.
#[derive(Clone, Debug, PartialEq)]
pub struct Plugged {
    pub name: String,
    pub kind: &'static Kind,
    pub pins: BTreeMap<String, u8>,
}

impl Plugged {
    pub fn json(&self) -> Value {
        json!({"name": self.name, "kind": self.kind.id, "pins": self.pins})
    }
}

/// What a page asks to plug in, checked as J3 takes it: a known kind, every
/// one of its pins on a position, an analog pin where the ADC reaches, and no
/// position taken twice but by I2C parts sharing their bus.
pub fn plan(asked: &Value) -> Result<Vec<Plugged>, String> {
    let list = asked.as_array().ok_or("J3: a list of parts")?;
    let mut out: Vec<Plugged> = vec![];
    // Each position, and the part and wire on it.
    let mut taken: BTreeMap<u8, (String, Wire, &str)> = BTreeMap::new();
    for p in list {
        let name = p["name"].as_str().unwrap_or("");
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err(format!("J3: {name:?} is not a part's name: letters, digits and _"));
        }
        if out.iter().any(|o| o.name == name) {
            return Err(format!("J3: two parts called {name}"));
        }
        let id = p["kind"].as_str().unwrap_or("");
        let kind = kind(id).ok_or_else(|| format!("J3: no part {id:?}"))?;
        let mut pins = BTreeMap::new();
        for (pin, wire) in kind.pins {
            let pos = p["pins"][*pin]
                .as_u64()
                .and_then(|n| u8::try_from(n).ok())
                .filter(|n| gpio(*n).is_some())
                .ok_or_else(|| format!("J3: {name}'s {pin} goes on a position, 1 to 14"))?;
            if *wire == Analog && !analog(pos) {
                return Err(format!("J3: {name}'s {pin} is analog: EXP8 to EXP12 or EXP14, not EXP{pos}"));
            }
            if let Some((other, other_wire, other_pin)) = taken.get(&pos) {
                // Two I2C parts on one bus: the same line on the same position.
                let shared = *wire == I2c && *other_wire == I2c && *other_pin == *pin;
                if !shared {
                    return Err(format!("J3: EXP{pos} has {other}'s {other_pin} already"));
                }
            }
            taken.insert(pos, (name.to_string(), *wire, pin));
            pins.insert((*pin).to_string(), pos);
        }
        out.push(Plugged { name: name.to_string(), kind, pins });
    }
    Ok(out)
}

/// esp-emu's board file for @parts, its GPIOs for their positions.
pub fn board_json(parts: &[Plugged]) -> Value {
    let mut placed = serde_json::Map::new();
    for p in parts {
        let pins: serde_json::Map<String, Value> =
            p.pins.iter().map(|(pin, pos)| (pin.clone(), json!(gpio(*pos)))).collect();
        placed.insert(p.name.clone(), json!({"module": p.kind.module, "pins": pins}));
    }
    json!({ "parts": placed })
}

/// Where kode-emu keeps the kit's parts, for the esp-emu it runs.
pub fn kit_dir() -> PathBuf {
    crate::emu::tools_dir().join(format!("esp-emu-parts-{ESP_EMU_VERSION}"))
}

/// The parts, fetched if they are not there: Espressif's examples kit for
/// this esp-emu, checked against the release's SHA256SUMS, its `.wasm`
/// modules kept in one folder.
pub fn ensure_kit() -> Result<PathBuf, String> {
    let dir = kit_dir();
    if KINDS.iter().all(|k| dir.join(k.module).is_file()) {
        return Ok(dir);
    }
    let v = ESP_EMU_VERSION;
    let base = format!("https://github.com/espressif/esp-emulator/releases/download/v{v}");
    let kit = format!("esp-emu-{v}-examples.tar.gz");
    let tmp = dir.with_extension("tmp");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    eprintln!("kode-emu: fetching Espressif's virtual parts ({kit}), once ...");
    // sha256sum on Linux, shasum on the Mac.
    let script = format!(
        "set -e; cd '{t}'; curl -fsSL -o '{kit}' '{base}/{kit}'; curl -fsSL -o SHA256SUMS '{base}/SHA256SUMS'; \
         grep ' {kit}$' SHA256SUMS > want; \
         if command -v sha256sum >/dev/null; then sha256sum -c want; else shasum -a 256 -c want; fi; \
         mkdir x; tar -xzf '{kit}' -C x; mkdir parts; find x -name '*.wasm' -exec cp {{}} parts/ \\;",
        t = tmp.display()
    );
    let ok = std::process::Command::new("sh").args(["-c", &script]).status().is_ok_and(|s| s.success());
    if !ok {
        return Err(format!("could not fetch esp-emu {v}'s virtual parts into {}", tmp.display()));
    }
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::rename(tmp.join("parts"), &dir).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_dir_all(&tmp);
    Ok(dir)
}

/// The board file for @parts, written beside the modules (where esp-emu
/// looks for them), one per kode-emu: None when nothing is plugged in.
pub fn write_board(parts: &[Plugged]) -> Result<Option<PathBuf>, String> {
    if parts.is_empty() {
        return Ok(None);
    }
    let dir = ensure_kit()?;
    let path = board_path(&dir);
    std::fs::write(&path, board_json(parts).to_string()).map_err(|e| e.to_string())?;
    Ok(Some(path))
}

fn board_path(dir: &Path) -> PathBuf {
    dir.join(format!("j3-{}.json", std::process::id()))
}

/// `part NAME state`'s answer (`ok pressed=false angle=90`) as fields.
pub fn state_of(answer: &str) -> Option<BTreeMap<String, String>> {
    let rest = answer.trim().strip_prefix("ok")?;
    Some(
        rest.split_whitespace()
            .filter_map(|kv| kv.split_once('=').map(|(k, v)| (k.to_string(), v.to_string())))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn j3_s_positions_are_kode_sdk_s_gpios() {
        assert_eq!(gpio(1), Some(8));
        assert_eq!(gpio(7), Some(14));
        assert_eq!(gpio(8), Some(21), "EXP8 is GPIO21: the order is the connector's, not the chip's");
        assert_eq!(gpio(13), Some(15));
        assert_eq!(gpio(14), Some(16));
        assert_eq!((gpio(0), gpio(15)), (None, None));
        let adc: Vec<u8> = (1..=14).filter(|p| analog(*p)).collect();
        assert_eq!(adc, [8, 9, 10, 11, 12, 14]);
        // Every analog position is a P4 ADC pad (GPIO 16-23).
        assert!(adc.iter().all(|p| (16..=23).contains(&gpio(*p).unwrap())));
    }

    #[test]
    fn expansion_io_s_parts_become_esp_emu_s_board() {
        let parts = plan(&json!([
            {"name": "button", "kind": "pushbutton", "pins": {"A": 6}},
            {"name": "knob", "kind": "potentiometer", "pins": {"W": 8}},
        ]))
        .unwrap();
        assert_eq!(
            board_json(&parts),
            json!({"parts": {
                "button": {"module": "pushbutton.wasm", "pins": {"A": 13}},
                "knob": {"module": "potentiometer.wasm", "pins": {"W": 21}},
            }})
        );
    }

    #[test]
    fn j3_refuses_what_the_header_cannot_take() {
        let one = |p: Value| plan(&json!([p])).unwrap_err();
        assert!(one(json!({"name": "knob", "kind": "potentiometer", "pins": {"W": 4}})).contains("analog"));
        assert!(one(json!({"name": "x", "kind": "lm75", "pins": {}})).contains("no part"));
        assert!(one(json!({"name": "b", "kind": "pushbutton", "pins": {"A": 15}})).contains("1 to 14"));
        assert!(one(json!({"name": "b", "kind": "pushbutton", "pins": {}})).contains("1 to 14"));
        assert!(one(json!({"name": "a b", "kind": "pushbutton", "pins": {"A": 1}})).contains("name"));
        let two = plan(&json!([
            {"name": "a", "kind": "pushbutton", "pins": {"A": 4}},
            {"name": "b", "kind": "pushbutton", "pins": {"A": 4}},
        ]));
        assert!(two.unwrap_err().contains("EXP4 has a's A"));
    }

    #[test]
    fn two_i2c_parts_share_their_bus_but_not_crossed() {
        let shared = plan(&json!([
            {"name": "sensor", "kind": "sht31", "pins": {"SCL": 5, "SDA": 4}},
            {"name": "oled", "kind": "ssd1306", "pins": {"SCL": 5, "SDA": 4}},
        ]));
        assert_eq!(shared.unwrap().len(), 2);
        let crossed = plan(&json!([
            {"name": "sensor", "kind": "sht31", "pins": {"SCL": 5, "SDA": 4}},
            {"name": "oled", "kind": "ssd1306", "pins": {"SCL": 4, "SDA": 5}},
        ]));
        assert!(crossed.is_err());
    }

    #[test]
    fn a_part_s_state_is_its_fields() {
        let s = state_of("ok position=50 millivolts=1650").unwrap();
        assert_eq!(s["millivolts"], "1650");
        assert!(state_of("err: knob shows nothing").is_none());
    }

    #[test]
    fn the_catalogue_says_every_kind_and_position() {
        let c = catalogue();
        assert_eq!(c["kinds"].as_array().unwrap().len(), KINDS.len());
        assert_eq!(c["positions"][7], json!({"pos": 8, "gpio": 21, "analog": true}));
        assert_eq!(kind("pushbutton").unwrap().pins, &[("A", Wire::Digital)]);
    }
}
