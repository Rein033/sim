//! The Kode Dot's infrared, on its ESP32-C5: kode-emu is what is in front
//! of it.
//!
//! The C5's own firmware (kode_slave_c5's `kode_ir.c`) drives the emitters
//! on its IO24 with RMT, active high, the marks on a 38 kHz carrier, and
//! reads a TSOP75338 on its IO23, active low, with RMT. Over the C5's
//! `--cosim-tcp`, kode-emu reads IO24's edges in runs ([`Receiver`] turns the
//! carrier back into marks and spaces, and [`nec`] reads a NEC frame out of
//! them, as kode-sdk's `knec.c` writes one), and plays a remote's frame into
//! IO23 as the TSOP would give it ([`nec_waveform`]).

use std::io;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use cosim::client::Sender;
use cosim::{gpio_drive, pulse_drive, register, Claim, Client, Payload};

/// The C5's IO the emitters are on.
pub const PIN_TX: u8 = 24;
/// The C5's IO the receiver is on.
pub const PIN_RX: u8 = 23;

/// A level held longer than this is not the carrier's: a mark has ended.
const CARRIER_GAP_NS: u64 = 100_000;
/// A space longer than this ends a frame (NEC's longest is 4.5 ms; a repeat
/// comes some 40 ms after).
const FRAME_END_NS: u64 = 15_000_000;
/// The most symbols a frame holds here; past it, it is cut.
const MAX_SYMBOLS: usize = 256;

/// One mark and the space after it, in microseconds, as kode-sdk's symbols.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Symbol {
    pub mark_us: u32,
    pub space_us: u32,
}

/// IO24's edges back into marks and spaces: the carrier's toggles are one
/// mark, a level held past [`CARRIER_GAP_NS`] is a space, and a space past
/// [`FRAME_END_NS`] ends the frame.
#[derive(Debug, Default)]
pub struct Receiver {
    level: bool,
    mark_from: Option<u64>,
    last_fall: u64,
    symbols: Vec<Symbol>,
}

fn us(ns: u64) -> u32 {
    u32::try_from(ns / 1000).unwrap_or(u32::MAX)
}

impl Receiver {
    /// A run of edges: `first_level` at `at_ns`, toggled after each width.
    /// The frames it finished, oldest first.
    pub fn edges(&mut self, at_ns: u64, first_level: bool, widths_ns: &[u32]) -> Vec<Vec<Symbol>> {
        let mut done = vec![];
        let (mut t, mut level) = (at_ns, first_level);
        done.extend(self.transition(t, level));
        for w in widths_ns {
            t += u64::from(*w);
            level = !level;
            done.extend(self.transition(t, level));
        }
        done
    }

    /// The emulated time went on to `now_ns`: a frame whose last mark ended
    /// long enough ago is over.
    pub fn tick(&mut self, now_ns: u64) -> Option<Vec<Symbol>> {
        match self.mark_from {
            Some(_) if !self.level && now_ns.saturating_sub(self.last_fall) > FRAME_END_NS => self.finish(0),
            _ => None,
        }
    }

    fn transition(&mut self, t: u64, level: bool) -> Option<Vec<Symbol>> {
        if level == self.level {
            return None;
        }
        self.level = level;
        if !level {
            self.last_fall = t;
            return None;
        }
        let Some(from) = self.mark_from else {
            self.mark_from = Some(t);
            return None;
        };
        let gap = t.saturating_sub(self.last_fall);
        if gap > FRAME_END_NS {
            let frame = self.finish(0);
            self.mark_from = Some(t);
            return frame;
        }
        if gap > CARRIER_GAP_NS {
            self.push(Symbol { mark_us: us(self.last_fall - from), space_us: us(gap) });
            self.mark_from = Some(t);
        }
        None
    }

    fn push(&mut self, s: Symbol) {
        if self.symbols.len() < MAX_SYMBOLS {
            self.symbols.push(s);
        }
    }

    fn finish(&mut self, space_us: u32) -> Option<Vec<Symbol>> {
        let from = self.mark_from.take()?;
        self.push(Symbol { mark_us: us(self.last_fall.saturating_sub(from)), space_us });
        Some(std::mem::take(&mut self.symbols))
    }
}

// ---- NEC, as kode-sdk's knec.c has it -----------------------------------------

const LEADER_MARK_US: u32 = 9000;
const LEADER_SPACE_US: u32 = 4500;
const BIT_MARK_US: u32 = 560;
const ZERO_SPACE_US: u32 = 560;
const ONE_SPACE_US: u32 = 1690;
/// A mark may run this long past its window (KNEC_MARK_EXCESS_US).
const MARK_EXCESS_US: u32 = 200;
const NEC_SYMBOLS: usize = 34;

/// Within a quarter of `nominal`.
fn space_ok(got: u32, nominal: u32) -> bool {
    got >= nominal - nominal / 4 && got <= nominal + nominal / 4
}

fn mark_ok(got: u32, nominal: u32) -> bool {
    got >= nominal - nominal / 4 && got <= nominal + nominal / 4 + MARK_EXCESS_US
}

/// A NEC frame's address and command, 16 bits each, LSB first, as
/// knec_decode() reads them; None when it is not one.
pub fn nec(symbols: &[Symbol]) -> Option<(u16, u16)> {
    if symbols.len() < NEC_SYMBOLS
        || !mark_ok(symbols[0].mark_us, LEADER_MARK_US)
        || !space_ok(symbols[0].space_us, LEADER_SPACE_US)
    {
        return None;
    }
    let mut word = 0u32;
    for (bit, s) in symbols[1..=32].iter().enumerate() {
        if !mark_ok(s.mark_us, BIT_MARK_US) {
            return None;
        }
        if space_ok(s.space_us, ONE_SPACE_US) {
            word |= 1 << bit;
        } else if !space_ok(s.space_us, ZERO_SPACE_US) {
            return None;
        }
    }
    if !mark_ok(symbols[33].mark_us, BIT_MARK_US) {
        return None;
    }
    Some((word as u16, (word >> 16) as u16))
}

/// A remote's NEC frame as the TSOP gives it on IO23: low through each mark
/// (the carrier demodulated), high through each space and after, in ns.
pub fn nec_waveform(addr: u16, cmd: u16) -> (bool, Vec<u32>) {
    let word = u32::from(cmd) << 16 | u32::from(addr);
    let mut us = vec![LEADER_MARK_US, LEADER_SPACE_US];
    for bit in 0..32 {
        us.push(BIT_MARK_US);
        us.push(if word >> bit & 1 == 1 { ONE_SPACE_US } else { ZERO_SPACE_US });
    }
    us.push(BIT_MARK_US);
    (false, us.into_iter().map(|u| u * 1000).collect())
}

/// What the app sent, for the console and the page.
pub fn describe(symbols: &[Symbol]) -> String {
    match nec(symbols) {
        Some((addr, cmd)) => format!("NEC addr=0x{addr:04x} cmd=0x{cmd:04x}"),
        None => format!("{} marks, not NEC", symbols.len()),
    }
}

// ---- the C5's co-simulation -----------------------------------------------------

/// A frame the app sent.
pub type Sink = Arc<dyn Fn(Vec<Symbol>) + Send + Sync>;

/// What kode-emu keeps to play a remote's frames into the receiver.
#[derive(Clone)]
pub struct Ir {
    sender: Arc<Mutex<Sender>>,
}

impl Ir {
    /// Connect to the C5's `--cosim-tcp` as its infrared front: IO24's edges
    /// in runs, and IO23 driven, high (no light) until a remote is played.
    /// The frames the app sends go to `sink` from a thread of their own.
    pub fn attach(cosim: &str, sink: Sink) -> io::Result<Ir> {
        let mut client = Client::connect(cosim, Duration::from_secs(10))?;
        client.send(&register(
            "kodedot-ir",
            &[Claim::Gpio { drive: 1 << PIN_RX, watch: 0, edge: 1 << PIN_TX, pwm: 0 }],
        ))?;
        loop {
            match client.next_message()? {
                None => return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "the C5 left before answering")),
                Some(m) => {
                    if let Payload::Registered { accepted, chip, reason } = m.payload {
                        if !accepted {
                            return Err(io::Error::other(format!("the C5's esp-emu refused the infrared: {reason}")));
                        }
                        if chip != "esp32c5" {
                            return Err(io::Error::other(format!("the infrared is on an esp32c5, not {chip}")));
                        }
                        break;
                    }
                }
            }
        }
        client.send(&gpio_drive(0, PIN_RX, true))?;
        let sender = Arc::new(Mutex::new(client.sender()));
        std::thread::Builder::new().name("ir".into()).spawn(move || {
            let mut rx = Receiver::default();
            while let Ok(Some(m)) = client.next_message() {
                if let Payload::GpioEdges { pin: PIN_TX, first_level, widths_ns } = &m.payload {
                    for frame in rx.edges(m.sim_time_ns, *first_level, widths_ns) {
                        sink(frame);
                    }
                }
                if let Some(frame) = rx.tick(m.sim_time_ns) {
                    sink(frame);
                }
            }
        })?;
        Ok(Ir { sender })
    }

    /// A remote's NEC frame, now, into the receiver.
    pub fn send_nec(&self, addr: u16, cmd: u16) -> io::Result<()> {
        let (first, widths) = nec_waveform(addr, cmd);
        self.sender.lock().unwrap_or_else(PoisonError::into_inner).send(&pulse_drive(0, PIN_RX, first, &widths))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// IO24 for a frame of (mark, space) µs, the marks on a 38 kHz carrier
    /// at 50 %: one run of edges, from the first mark's rise.
    fn carrier(frame: &[(u32, u32)]) -> Vec<u32> {
        let half = 13_158u32; // ns: half a 38 kHz period
        let mut widths = vec![];
        for (i, (mark, space)) in frame.iter().enumerate() {
            let toggles = (mark * 1000 / half).max(1) as usize;
            let toggles = if toggles.is_multiple_of(2) { toggles - 1 } else { toggles };
            widths.extend(std::iter::repeat_n(half, toggles));
            if i + 1 < frame.len() {
                widths.push(space * 1000);
            }
        }
        widths
    }

    fn nec_frame(addr: u16, cmd: u16) -> Vec<(u32, u32)> {
        let (_, w) = nec_waveform(addr, cmd);
        w.chunks(2).map(|c| (c[0] / 1000, c.get(1).map_or(0, |s| s / 1000))).collect()
    }

    #[test]
    fn a_carrier_s_toggles_are_one_mark_and_a_held_level_a_space() {
        let mut rx = Receiver::default();
        let widths = carrier(&[(9000, 4500), (560, 1690), (560, 0)]);
        assert!(rx.edges(1_000_000, true, &widths).is_empty(), "a frame is not over until its silence");
        let frame = rx.tick(1_000_000 + 40_000_000).expect("the frame, after its silence");
        assert_eq!(frame.len(), 3);
        assert!(frame[0].mark_us.abs_diff(9000) < 30 && frame[0].space_us.abs_diff(4500) < 30, "{frame:?}");
        assert!(frame[1].mark_us.abs_diff(560) < 30 && frame[1].space_us.abs_diff(1690) < 30, "{frame:?}");
        assert_eq!(frame[2].space_us, 0);
        assert_eq!(rx.tick(2_000_000_000), None, "once");
    }

    #[test]
    fn what_knec_encode_sends_reads_back_as_its_address_and_command() {
        let mut rx = Receiver::default();
        rx.edges(0, true, &carrier(&nec_frame(0x0004, 0x0008)));
        let frame = rx.tick(200_000_000).unwrap();
        assert_eq!(nec(&frame), Some((0x0004, 0x0008)));
        assert_eq!(describe(&frame), "NEC addr=0x0004 cmd=0x0008");
    }

    #[test]
    fn a_frame_in_several_runs_and_the_next_one_are_told_apart() {
        let mut rx = Receiver::default();
        let widths = carrier(&nec_frame(0xBF40, 0xE51A));
        let (a, b) = widths.split_at(widths.len() / 2);
        rx.edges(0, true, a);
        let t = a.iter().map(|w| u64::from(*w)).sum::<u64>();
        // The level after the first run is open: the second starts with the edge that ends it.
        let first = !a.len().is_multiple_of(2);
        assert!(rx.edges(t, !first, b).is_empty());
        let end = t + b.iter().map(|w| u64::from(*w)).sum::<u64>();
        // A second frame 40 ms on ends the first without a tick.
        let done = rx.edges(end + 40_000_000, true, &carrier(&nec_frame(1, 2)));
        assert_eq!(done.len(), 1);
        assert_eq!(nec(&done[0]), Some((0xBF40, 0xE51A)));
        assert_eq!(nec(&rx.tick(end + 200_000_000).unwrap()), Some((1, 2)));
    }

    #[test]
    fn what_is_not_nec_is_said_as_marks() {
        let frame = vec![Symbol { mark_us: 2400, space_us: 600 }, Symbol { mark_us: 1200, space_us: 0 }];
        assert_eq!(nec(&frame), None);
        assert_eq!(describe(&frame), "2 marks, not NEC");
    }

    #[test]
    fn a_remote_s_frame_is_the_tsop_s_output_low_through_each_mark() {
        let (first, widths) = nec_waveform(0x0004, 0x0008);
        assert!(!first, "a mark first, and the TSOP is active low");
        assert_eq!(widths.len(), 67);
        assert_eq!(&widths[..4], &[9_000_000, 4_500_000, 560_000, 560_000]);
        // addr bit 2 is a one: symbol 3's space.
        assert_eq!(widths[7], 1_690_000);
        // An odd number of widths: the pin ends high, the TSOP at rest.
        assert!(!widths.len().is_multiple_of(2));
        let frame: Vec<Symbol> = widths
            .chunks(2)
            .map(|c| Symbol { mark_us: c[0] / 1000, space_us: c.get(1).map_or(0, |s| s / 1000) })
            .collect();
        assert_eq!(nec(&frame), Some((0x0004, 0x0008)));
    }
}
