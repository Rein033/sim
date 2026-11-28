//! An app into the kodeOS a running simulator serves, through its mailbox.
//!
//! `kode-emu install` posts the image to the running simulator's
//! `api/install`, which writes it into app_pending of the flash esp-emu runs
//! and resets the chip ([`crate::bridge::Bridge::mailbox`]): kodeOS adopts it
//! as it boots, as it does an Arduino or esptool upload on the board. The
//! console is not the way in: esp-emu's USB-Serial/JTAG drops what a stream
//! sends faster than the chip takes it (esp-emulator#86).
//!
//! Each `kode-emu run` also leaves a note in the cache (running/<pid>.json)
//! saying where its serial port and its page are, and takes it away when it
//! stops, so `kode-emu install` finds the simulator.

use std::time::Duration;

/// The last sector of app_pending is kodeOS's intent flag, not the image's:
/// kode-sdk's KAPPS_PENDING_INTENT_OFF, and KBSP_MAILBOX_IMAGE_MAX
/// (0x5FF000 of today's 6 MB mailbox).
pub const MAILBOX_INTENT_SECTOR: u32 = 0x1000;

#[derive(Debug, PartialEq, Eq)]
pub struct InstallError(pub String);

impl std::fmt::Display for InstallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

// ---- the note ----------------------------------------------------------------

fn note_path() -> std::path::PathBuf {
    crate::emu::cache_dir().join("running").join(format!("{}.json", std::process::id()))
}

/// Say where this simulator's serial port and page are.
pub fn announce(serial: &str, url: &str) -> std::io::Result<()> {
    let path = note_path();
    std::fs::create_dir_all(path.parent().unwrap())?;
    let note = serde_json::json!({"pid": std::process::id(), "serial": serial, "url": url});
    std::fs::write(path, note.to_string())
}

/// Take the note away: this simulator is stopping.
pub fn withdraw() {
    let _ = std::fs::remove_file(note_path());
}

/// Where a running simulator is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub pid: u32,
    pub serial: String,
    pub url: String,
}

/// The note of the simulator started last that is still alive in `dir` -
/// or, with `port`, of the one whose page is on that port. Notes left by a
/// simulator that died without saying so are cleared.
pub fn running_in(dir: &std::path::Path, port: Option<u16>) -> Option<Note> {
    let mut found: Vec<(std::time::SystemTime, Note)> = vec![];
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let Some(j) =
            std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        else {
            continue;
        };
        let note = parse_note(&j).filter(alive);
        let Some(note) = note else {
            let _ = std::fs::remove_file(&path);
            continue;
        };
        if port.is_none_or(|p| note.url.trim_end_matches('/').ends_with(&format!(":{p}"))) {
            let when = entry.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
            found.push((when, note));
        }
    }
    found.into_iter().max_by_key(|(when, _)| *when).map(|(_, n)| n)
}

/// The note of the simulator started last that is still alive (or the one
/// whose page is on `port`), from kode-emu's cache.
pub fn running(port: Option<u16>) -> Option<Note> {
    running_in(&crate::emu::cache_dir().join("running"), port)
}

fn parse_note(j: &serde_json::Value) -> Option<Note> {
    let pid = match &j["pid"] {
        serde_json::Value::Number(n) => n.as_u64()?,
        serde_json::Value::String(s) => s.trim().parse().ok()?,
        _ => return None,
    };
    let text = |k: &str| j.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
    Some(Note { pid: u32::try_from(pid).ok()?, serial: text("serial"), url: text("url") })
}

/// Is the process that left it there, and its serial port?
fn alive(n: &Note) -> bool {
    n.pid > 0 && unsafe { libc::kill(n.pid as i32, 0) } == 0 && std::path::Path::new(&n.serial).exists()
}

/// Where in the flash the mailbox (app_pending) is, for an app of `len`
/// bytes, from the partition table.
pub fn mailbox_slot(table: &[u8], len: usize) -> Result<u32, String> {
    let parts = crate::build::partitions(table);
    let Some(p) = parts.iter().find(|p| p.name == "app_pending") else {
        return Err("the partition table has no app_pending partition, the mailbox kodeOS adopts apps from".into());
    };
    let room = p.size.saturating_sub(MAILBOX_INTENT_SECTOR) as usize;
    if len > room {
        return Err(format!(
            "the app is {len} bytes and app_pending holds {room} bytes (0x{room:x}): its last 4 KB are kodeOS's intent flag"
        ));
    }
    Ok(p.offset)
}

/// An HTTP/1.1 response: its status and its body.
pub fn http_reply(raw: &[u8]) -> Option<(u16, String)> {
    let end = raw.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = std::str::from_utf8(&raw[..end]).ok()?;
    let status = head.lines().next()?.strip_prefix("HTTP/1.")?.split_whitespace().nth(1)?.parse().ok()?;
    Some((status, String::from_utf8_lossy(&raw[end + 4..]).into_owned()))
}

/// `HOST:PORT` of a page's `http://HOST:PORT/` URL.
pub fn page_addr(url: &str) -> Option<String> {
    let rest = url.strip_prefix("http://")?;
    let addr = rest.split('/').next()?;
    (!addr.is_empty()).then(|| addr.to_string())
}

/// POST `body` to `path` on the page at `addr`: the reply's status and body.
fn post(addr: &str, path: &str, body: &[u8], timeout: Duration) -> std::io::Result<(u16, String)> {
    use std::io::{Read, Write};
    let mut s = std::net::TcpStream::connect(addr)?;
    s.set_read_timeout(Some(timeout))?;
    let head = format!(
        "POST {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    s.write_all(head.as_bytes())?;
    s.write_all(body)?;
    let mut raw = vec![];
    s.read_to_end(&mut raw)?;
    http_reply(&raw).ok_or_else(|| std::io::Error::other("not an HTTP reply"))
}

/// How long the simulator may take to put an app in its mailbox.
const MAILBOX_TIMEOUT: Duration = Duration::from_secs(120);

/// The app into the running simulator's mailbox, through its page's
/// `api/mailbox`: the simulator writes it into app_pending of the flash
/// esp-emu is running and resets the chip.
fn to_mailbox(image: &[u8], name: &str, sim: &Note) -> i32 {
    eprintln!("kode-emu: putting {name} in the mailbox (app_pending) of the simulator at {}", sim.url);
    let Some(addr) = page_addr(&sim.url) else {
        eprintln!("kode-emu: {} is not a page kode-emu can reach", sim.url);
        return 1;
    };
    match post(&addr, "/api/mailbox", image, MAILBOX_TIMEOUT) {
        Ok((200, body)) => {
            let j: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
            let at = j["offset"].as_u64().unwrap_or(0);
            eprintln!(
                "kode-emu: {} bytes at 0x{at:x}; the Kode Dot is resetting, and kodeOS adopts the app as it boots",
                image.len()
            );
            0
        }
        Ok((404, _)) => {
            eprintln!(
                "kode-emu: the simulator at {} takes no mailbox installs (is it an older kode-emu run?)",
                sim.url
            );
            1
        }
        Ok((_, body)) => {
            let j: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
            eprintln!("kode-emu: {}", j["error"].as_str().unwrap_or(body.as_str()));
            1
        }
        Err(e) => {
            eprintln!("kode-emu: could not reach the simulator at {}: {e}", sim.url);
            1
        }
    }
}

/// `kode-emu install`.
///
/// It finds the simulator before anything else, so nothing is built with
/// nowhere to install it. PROJECT is a project to build or, a file, an app
/// image already built.
pub fn command(project: &std::path::Path, sdk: Option<&std::path::Path>, port: Option<u16>) -> i32 {
    let Some(sim) = running(port) else {
        let which = port.map(|p| format!("on port {p}")).unwrap_or_else(|| "running".into());
        eprintln!(
            "kode-emu: no simulator is {which} - start kodeOS first (kode-emu run and the KodeOS folder), \
             then install into it from another terminal"
        );
        return 1;
    };
    let app = if project.is_file() {
        project.to_path_buf()
    } else {
        match crate::build::built(project, sdk) {
            Ok(fw) => fw.app_bin.expect("a build leaves its app"),
            Err(code) => return code,
        }
    };
    let image = match std::fs::read(&app) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("kode-emu: {}: {e}", app.display());
            return 1;
        }
    };
    if !is_app_image(&image) {
        eprintln!("kode-emu: {} is not an ESP-IDF app image (.bin)", app.display());
        return 1;
    }
    let name = app.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    to_mailbox(&image, &name, &sim)
}

/// Is it an ESP-IDF app image: its header, starting with the image magic?
pub fn is_app_image(image: &[u8]) -> bool {
    image.len() >= 32 && image[0] == 0xE9
}

/// zlib's CRC-32, which kodeOS checks the image against.
pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = flate2::Crc::new();
    crc.update(data);
    crc.sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32_is_zlib_s() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b""), 0);
        assert_eq!(crc32(b"The quick brown fox jumps over the lazy dog"), 0x414F_A339);
        assert_eq!(crc32(b"IEND"), 0xAE42_6082, "PNG's IEND chunk");
        // bit for bit the loop kode-emu had before
        let reference = |data: &[u8]| {
            let mut crc = !0u32;
            for &b in data {
                crc ^= b as u32;
                for _ in 0..8 {
                    crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
                }
            }
            !crc
        };
        for n in [1, 7, 64, 4095, 100_003] {
            let data: Vec<u8> = (0..n).map(|i| (i * 7 + 3) as u8).collect();
            assert_eq!(crc32(&data), reference(&data), "{n} bytes");
        }
    }

    #[test]
    fn an_app_image_starts_with_esp_idf_s_magic() {
        assert!(is_app_image(&[&[0xE9u8][..], &[0; 31]].concat()));
        assert!(!is_app_image(&[0xE9; 31]), "shorter than an image header");
        assert!(!is_app_image(&[0; 64]));
        assert!(!is_app_image(b""));
    }

    // ---- the notes ------------------------------------------------------------

    fn note(dir: &std::path::Path, pid: u32, serial: &str, url: &str, age_s: u64) -> std::path::PathBuf {
        std::fs::create_dir_all(dir).unwrap();
        let f = dir.join(format!("{pid}.json"));
        std::fs::write(&f, serde_json::json!({"pid": pid, "serial": serial, "url": url}).to_string()).unwrap();
        let t = std::time::SystemTime::now() - Duration::from_secs(age_s);
        std::fs::File::options().write(true).open(&f).unwrap().set_modified(t).unwrap();
        f
    }

    fn parent_pid() -> u32 {
        unsafe { libc::getppid() as u32 }
    }

    #[test]
    fn a_note_from_a_dead_simulator_is_not_a_simulator_and_goes() {
        let t = crate::build::tests::Tmp::new("notes");
        let dead = note(&t.0, 999_999, "/dev/null", "x", 0);
        assert_eq!(running_in(&t.0, None), None);
        assert!(!dead.exists());
        let no_port = note(&t.0, std::process::id(), "/nonexistent/tty", "x", 0);
        assert_eq!(running_in(&t.0, None), None);
        assert!(!no_port.exists());
    }

    #[test]
    fn the_newest_of_two_simulators_is_found_and_the_other_by_its_port() {
        let t = crate::build::tests::Tmp::new("notes");
        note(&t.0, parent_pid(), "/dev/null", "http://127.0.0.1:8765/", 60);
        let newer = note(&t.0, std::process::id(), "/dev/null", "http://127.0.0.1:8766/", 0);
        assert_eq!(running_in(&t.0, None).unwrap().url, "http://127.0.0.1:8766/");
        assert_eq!(running_in(&t.0, Some(8765)).unwrap().url, "http://127.0.0.1:8765/");
        assert_eq!(running_in(&t.0, Some(9999)), None);
        std::fs::remove_file(newer).unwrap();
        assert_eq!(running_in(&t.0, None).unwrap().url, "http://127.0.0.1:8765/");
        assert_eq!(running_in(&t.0.join("none"), None), None);
    }

    // ---- the mailbox -------------------------------------------------------------

    #[test]
    fn the_mailbox_is_the_app_pending_partition() {
        let table = crate::build::tests::kode_sdk_table();
        assert_eq!(mailbox_slot(&table, 1000), Ok(0x1A00000));
        // kode-sdk's KBSP_MAILBOX_IMAGE_MAX: the last 4 KB are kodeOS's intent flag.
        assert_eq!(mailbox_slot(&table, 0x5FF000), Ok(0x1A00000));
        let e = mailbox_slot(&table, 0x5FF001).unwrap_err();
        assert!(e.contains("6287361 bytes") && e.contains("app_pending") && e.contains("6287360"), "{e}");
        assert!(e.contains("intent"), "{e}");
        assert!(mailbox_slot(&table, 0x600000).is_err(), "not over the intent sector");
        let none = crate::build::tests::partition_table(&[("factory", 0, 0, 0x20000, 0x400000)]);
        assert!(mailbox_slot(&none, 10).unwrap_err().contains("no app_pending partition"));
    }

    #[test]
    fn an_http_reply_is_its_status_and_its_body() {
        let r = b"HTTP/1.1 422 Unprocessable Entity\r\ncontent-type: application/json\r\ncontent-length: 11\r\n\r\n{\"ok\":false}";
        assert_eq!(http_reply(r), Some((422, "{\"ok\":false}".to_string())));
        assert_eq!(http_reply(b"garbage"), None);
        assert_eq!(page_addr("http://127.0.0.1:8765/"), Some("127.0.0.1:8765".into()));
        assert_eq!(page_addr("ftp://x"), None);
    }
}
