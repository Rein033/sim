//! A phone for the Kode Dot's Bluetooth.
//!
//! The Kode Dot's Bluetooth controller is its C5's; esp-emu hands the C5's
//! HCI to an outside controller with `--ble-hci tcp:...`. kode-emu's is
//! Google Bumble's virtual controller, in a Python process of its own
//! (`ble_phone.py`, built into this binary), with a second controller and a
//! host on the same virtual link that are the phone: it scans, connects,
//! discovers the GATT database, reads, writes and subscribes, as the page
//! asks, in JSON lines.
//!
//! Bumble is installed once, the first time a Kode Dot with its C5 runs,
//! into a venv in kode-emu's tools folder, from PyPI, with the Python
//! ESP-IDF brings. Without it the C5 keeps esp-emu's own controller: it
//! advertises, and nothing connects.

use std::io::{self, BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde_json::Value;

/// The Bumble kode-emu's phone is written for.
const BUMBLE: &str = "bumble==0.0.236";
const SCRIPT: &str = include_str!("ble_phone.py");
/// How long the phone has to say it is ready: Bumble's imports, once cached.
const READY_WAIT: Duration = Duration::from_secs(30);

/// Where kode-emu keeps Bumble.
fn dir() -> PathBuf {
    crate::emu::tools_dir().join("bumble")
}

fn python() -> PathBuf {
    dir().join("venv").join("bin").join("python")
}

/// Whether Bumble is there.
fn installed() -> bool {
    Command::new(python())
        .args(["-c", "import bumble"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// The Python a venv is made from: ESP-IDF's, which every kode-emu has.
fn base_python() -> Option<PathBuf> {
    let idf = crate::emu::home().join(".espressif/tools/python/v6.1/venv/bin/python");
    let found = |p: &PathBuf| p.is_file().then(|| p.clone());
    found(&idf).or_else(|| Some(PathBuf::from("python3")))
}

/// Bumble, installed if it is not: Ok when the phone can run.
pub fn ensure() -> Result<(), String> {
    if installed() {
        return Ok(());
    }
    let base = base_python().ok_or("no Python to make Bumble's venv with")?;
    eprintln!("kode-emu: installing Bumble ({BUMBLE}) for the Bluetooth phone, once ...");
    let venv = dir().join("venv");
    let _ = std::fs::remove_dir_all(&venv);
    std::fs::create_dir_all(dir()).map_err(|e| e.to_string())?;
    let log = std::fs::File::create(dir().join("install.log")).map_err(|e| e.to_string())?;
    let run = |cmd: &mut Command| -> Result<(), String> {
        let out = log.try_clone().map_err(|e| e.to_string())?;
        let err = log.try_clone().map_err(|e| e.to_string())?;
        match cmd.stdout(out).stderr(err).status() {
            Ok(s) if s.success() => Ok(()),
            _ => Err(format!("Bumble did not install: see {}", dir().join("install.log").display())),
        }
    };
    run(Command::new(&base).args(["-m", "venv"]).arg(&venv))?;
    run(Command::new(python()).args(["-m", "pip", "install", "-q", "--disable-pip-version-check", BUMBLE]))?;
    if installed() {
        Ok(())
    } else {
        Err(format!("Bumble did not install: see {}", dir().join("install.log").display()))
    }
}

/// Where the phone's events go.
pub type Sink = Arc<dyn Fn(Value) + Send + Sync>;

/// The phone, running: its virtual controller listens for the C5 on `port`.
pub struct Phone {
    child: Mutex<Child>,
    stdin: Mutex<ChildStdin>,
}

impl Phone {
    /// Start the phone with its controller on 127.0.0.1:`port`, and wait for
    /// it to say it is ready, so the C5 finds it listening.
    pub fn start(port: u16, sink: Sink) -> io::Result<Phone> {
        let script = dir().join("ble_phone.py");
        std::fs::write(&script, SCRIPT)?;
        let mut child = Command::new(python())
            .arg(&script)
            .arg(port.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(std::fs::File::create(dir().join("phone.log"))?)
            .spawn()?;
        let stdin = child.stdin.take().expect("piped");
        let stdout = child.stdout.take().expect("piped");
        let (ready_tx, ready_rx) = mpsc::channel();
        std::thread::Builder::new().name("ble-phone".into()).spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                let Ok(ev) = serde_json::from_str::<Value>(&line) else { continue };
                if ev["ev"] == "ready" {
                    let _ = ready_tx.send(());
                } else {
                    sink(ev);
                }
            }
        })?;
        if ready_rx.recv_timeout(READY_WAIT).is_err() {
            let _ = child.kill();
            return Err(io::Error::other(format!(
                "the Bluetooth phone did not start: see {}",
                dir().join("phone.log").display()
            )));
        }
        Ok(Phone { child: Mutex::new(child), stdin: Mutex::new(stdin) })
    }

    /// One of the page's commands (`{"cmd": "scan", ...}`), to the phone.
    pub fn command(&self, c: &Value) {
        let mut stdin = self.stdin.lock().unwrap_or_else(PoisonError::into_inner);
        let _ = writeln!(stdin, "{c}");
        let _ = stdin.flush();
    }
}

impl Drop for Phone {
    fn drop(&mut self) {
        let mut child = self.child.lock().unwrap_or_else(PoisonError::into_inner);
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// A console line for the events a person wants to see; None for the rest.
pub fn said(ev: &Value) -> Option<String> {
    let s = |k: &str| ev[k].as_str().unwrap_or("").to_string();
    Some(match ev["ev"].as_str()? {
        "adv" => format!("BLE: the phone sees {} {:?}", s("address"), s("name")),
        "connected" => format!("BLE: the phone connected to {}", s("address")),
        "disconnected" => "BLE: the phone disconnected".to_string(),
        "gatt" => format!("BLE: {} services", ev["services"].as_array().map_or(0, Vec::len)),
        "passkey_request" => "BLE: the phone asks for the code on the Kode Dot's screen".to_string(),
        "paired" => "BLE: the phone paired".to_string(),
        "error" => format!("BLE: {}", s("what")),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_console_hears_what_a_person_wants_to_see() {
        assert_eq!(
            said(&json!({"ev": "adv", "address": "00:11:22:33:44:55/P", "name": "Kode BLE demo"})).unwrap(),
            "BLE: the phone sees 00:11:22:33:44:55/P \"Kode BLE demo\""
        );
        assert_eq!(said(&json!({"ev": "gatt", "services": [1, 2, 3]})).unwrap(), "BLE: 3 services");
        assert!(said(&json!({"ev": "notify", "handle": 3, "data": "01"})).is_none(), "a stream: the page's");
    }

    #[test]
    fn the_phone_s_script_is_in_the_binary() {
        assert!(SCRIPT.contains("tcp-server:127.0.0.1:"));
        assert!(BUMBLE.starts_with("bumble=="));
    }
}
