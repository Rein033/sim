//! The frames between kode-emu and the page, over its WebSocket.
//!
//! A frame is `KD`, a type byte, a little-endian u32 length and the payload.
//! The decoder resyncs on `KD` and treats a length over [`MAX_LEN`] as
//! corruption, so a split read never costs more than a frame. The USB_*
//! types are not on any wire: they are what the USB host and its link to
//! esp-emu say to each other ([`crate::usblink`]).

pub const MAGIC: &[u8; 2] = b"KD";
pub const HEADER: usize = 7;
pub const MAX_LEN: usize = 600_000;

// 0x01, 0x12, 0x84 and 0x88 were kemu's (HELLO, FB_PACKED, CONSOLE_IN,
// TIME), which is gone: the numbers stay taken.
pub const FB_RECT: u8 = 0x10;
pub const PANEL: u8 = 0x11;
pub const LED: u8 = 0x20;
pub const HAPTIC: u8 = 0x21;
/// rate u32, ch u8, then s16le: the speaker, kode-emu to the page.
pub const PCM_OUT: u8 = 0x30;
/// rate u32, ch u8: the Mac's microphone is on; the page sends PCM_IN.
pub const MIC_START: u8 = 0x31;
/// It is off.
pub const MIC_STOP: u8 = 0x32;
pub const POWER_OFF: u8 = 0x40;
pub const TOUCH: u8 = 0x80;
pub const BUTTONS: u8 = 0x81;
/// s16le at the last MIC_START's rate: the Mac's microphone, page to
/// kode-emu, for the codec's receiver.
pub const PCM_IN: u8 = 0x82;
pub const BATTERY: u8 = 0x83;

/// Ten i32 LE, for the board's chips: the acceleration in milli-g
/// (x, y, z), the rotation in milli-degrees per second, the magnetic field in
/// milligauss, and the die's temperature in tenths of a degree - in the board's
/// own axes (x right, y toward the top, z out of the glass).
pub const MOTION: u8 = 0x8D;

/// ep u8 (the address, direction bit included), then one whole IN transfer
/// the app armed: what the Kode Dot sends the computer.
pub const USB_IN: u8 = 0x60;
/// kind u8, a u8, b u16: what the device did to the bus (pull-up, stall, ...).
pub const USB_DEV: u8 = 0x61;
/// ep u8, bytes u32: OUT bytes the app took, so the host may send more.
pub const USB_ACK: u8 = 0x62;
/// kind u8: 0 cable out, 1 cable in, 2 suspend, 3 resume.
pub const USB_BUS: u8 = 0x8A;
/// The 8 bytes of a SETUP packet.
pub const USB_SETUP: u8 = 0x8B;
/// ep u8 (0-7), then one OUT chunk of up to 4096 bytes.
pub const USB_OUT: u8 = 0x8C;

/// One frame, header and all.
pub fn encode(type_: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(HEADER + payload.len());
    out.extend_from_slice(MAGIC);
    out.push(type_);
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
    out
}

/// Frames out of a byte stream that arrives in pieces.
#[derive(Default)]
pub struct Decoder {
    buf: Vec<u8>,
}

impl Decoder {
    pub fn new() -> Self {
        Self::default()
    }

    /// The frames `data` completes, oldest first.
    pub fn feed(&mut self, data: &[u8]) -> Vec<(u8, Vec<u8>)> {
        self.buf.extend_from_slice(data);
        let mut out = Vec::new();
        let mut at = 0; // what of buf is consumed; drained once at the end
        loop {
            let rest = &self.buf[at..];
            let Some(i) = rest.windows(2).position(|w| w == MAGIC) else {
                // Keep a trailing `K`, which may be half of the next magic.
                at = if rest.last() == Some(&b'K') { self.buf.len() - 1 } else { self.buf.len() };
                break;
            };
            at += i;
            let rest = &self.buf[at..];
            if rest.len() < HEADER {
                break;
            }
            let type_ = rest[2];
            let len = u32::from_le_bytes([rest[3], rest[4], rest[5], rest[6]]) as usize;
            if len > MAX_LEN {
                // Not a frame we can trust: step past this magic and look again.
                at += 2;
                continue;
            }
            if rest.len() < HEADER + len {
                break;
            }
            let payload = rest[HEADER..HEADER + len].to_vec();
            at += HEADER + len;
            out.push((type_, payload));
        }
        self.buf.drain(..at);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u16s(v: &[u16]) -> Vec<u8> {
        v.iter().flat_map(|x| x.to_le_bytes()).collect()
    }

    #[test]
    fn roundtrip() {
        let frame = encode(LED, &[255, 0, 0]);
        assert_eq!(Decoder::new().feed(&frame), vec![(LED, vec![255, 0, 0])]);
    }

    #[test]
    fn split_reads() {
        let frame = encode(TOUCH, &[1, 10, 0, 20, 0]);
        let mut d = Decoder::new();
        let mut got = vec![];
        for b in frame {
            got.extend(d.feed(&[b]));
        }
        assert_eq!(got, vec![(TOUCH, vec![1, 10, 0, 20, 0])]);
    }

    #[test]
    fn garbage_resync() {
        let touch = u16s(&[1, 410, 502]);
        let frame = encode(TOUCH, &touch);
        let mut data = b"\x00\xffKX".to_vec();
        data.extend(&frame);
        data.extend(b"junk");
        data.extend(&frame);
        assert_eq!(Decoder::new().feed(&data), vec![(TOUCH, touch.clone()), (TOUCH, touch)]);
    }

    #[test]
    fn a_magic_split_across_reads_is_kept() {
        let frame = encode(LED, &[1, 2, 3]);
        let mut d = Decoder::new();
        let mut first = b"noise".to_vec();
        first.push(b'K');
        assert!(d.feed(&first).is_empty());
        assert_eq!(d.feed(&frame[1..]), vec![(LED, vec![1, 2, 3])]);
    }

    #[test]
    fn oversize_dropped() {
        let mut bad = b"KD".to_vec();
        bad.push(FB_RECT);
        bad.extend(((MAX_LEN + 1) as u32).to_le_bytes());
        bad.extend([0u8; 16]);
        bad.extend(encode(LED, &[1, 2, 3]));
        assert_eq!(Decoder::new().feed(&bad), vec![(LED, vec![1, 2, 3])]);
    }

    #[test]
    fn header_layout() {
        assert_eq!(encode(0x20, b"ab"), b"KD\x20\x02\x00\x00\x00ab".to_vec());
    }
}
