//! A 125 kHz card in front of the Kode Dot: an EM4100 tag on its LF front
//! end, as kode-sdk's `kdrv_rfid_lf` reads one.
//!
//! The front end drives a 125 kHz carrier out of GPIO47 (an LEDC PWM) and
//! reads the demodulated envelope on GPIO54 (ADC2, at 80 kSPS). A tag in the
//! field loads the carrier in Manchester at RF/64: a half-bit every 256 us,
//! a 64-bit frame (nine ones, ten rows of four ID bits and their parity, four
//! column parities, a zero) every 32.8 ms, over and over while the field is
//! on. [`Rfid`] hears the carrier as the PWM's state and keeps that envelope
//! queued on the ADC pad a little ahead of the chip's clock, as AnalogWave
//! pieces played back to back; with no tag, or no field, the pad is flat.

use cosim::{analog_drive, analog_wave};

/// The front end's carrier, out of an LEDC channel.
pub const PIN_CARRIER: u8 = 47;
/// The demodulated envelope, into ADC2.
pub const PIN_ENVELOPE: u8 = 54;

/// The carrier is the front end's when its period is near 125 kHz's 8 us.
const CARRIER_PERIOD_NS: std::ops::RangeInclusive<u64> = 7_000..=9_000;
/// RF/64: a half-bit is 32 carrier periods.
const HALF_BIT_NS: u64 = 256_000;
/// The envelope's two levels with a tag loading it, and its level without.
const TAG_LOW_MV: u32 = 1300;
const TAG_HIGH_MV: u32 = 1700;
// Wide enough for kode-sdk's decoder, which calls under 120 counts (~100 mV)
// peak to peak flat: no tag.
const _: () = assert!(TAG_HIGH_MV - TAG_LOW_MV >= 200);
const NO_TAG_MV: u32 = 1500;
/// How far ahead of the chip's clock the envelope is kept queued: some six
/// frames, well inside the 4096 voltages a pad takes.
const AHEAD_NS: u64 = 200_000_000;

/// The 64 bits of an EM4100 frame for a 5-byte ID, in the order they go.
pub fn em4100_bits(id: [u8; 5]) -> Vec<bool> {
    let mut bits = vec![true; 9];
    let nibbles: Vec<u8> = id.iter().flat_map(|b| [b >> 4, b & 0x0F]).collect();
    let mut columns = [false; 4];
    for n in &nibbles {
        let row: Vec<bool> = (0..4).rev().map(|i| n >> i & 1 == 1).collect();
        for (c, b) in row.iter().enumerate() {
            columns[c] ^= *b;
        }
        let parity = row.iter().filter(|b| **b).count() % 2 == 1;
        bits.extend(row);
        bits.push(parity);
    }
    bits.extend(columns);
    bits.push(false);
    bits
}

/// A frame's envelope, a half-bit a voltage: a one high then low, a zero
/// low then high.
pub fn em4100_halves(id: [u8; 5]) -> Vec<u32> {
    em4100_bits(id)
        .into_iter()
        .flat_map(|b| if b { [TAG_HIGH_MV, TAG_LOW_MV] } else { [TAG_LOW_MV, TAG_HIGH_MV] })
        .collect()
}

/// The card and the field, and what is already queued on the pad.
#[derive(Debug, Default)]
pub struct Rfid {
    card: Option<[u8; 5]>,
    field: bool,
    /// The envelope is queued up to here; 0: nothing is.
    queued_to_ns: u64,
    /// The pad is flat at its level for the state it is in.
    flat: bool,
}

impl Rfid {
    /// A card in front of the antenna, or none.
    pub fn set_card(&mut self, card: Option<[u8; 5]>) {
        if self.card != card {
            self.card = card;
            self.queued_to_ns = 0;
            // With no field, a card changes nothing on the pad.
            if self.field {
                self.flat = false;
            }
        }
    }

    /// What the carrier's pin carries now.
    pub fn pwm(&mut self, period_ns: u64, high_ns: u64) {
        let on = CARRIER_PERIOD_NS.contains(&period_ns) && high_ns > 0 && high_ns < period_ns;
        if on != self.field {
            self.field = on;
            self.queued_to_ns = 0;
            self.flat = false;
        }
    }

    /// The chip's clock is at `now_ns`: what to send the emulator so the pad
    /// reads what the card and the field make of it.
    pub fn tick(&mut self, now_ns: u64) -> Vec<Vec<u8>> {
        let Some(id) = self.card.filter(|_| self.field) else {
            if self.flat {
                return vec![];
            }
            self.flat = true;
            let mv = if self.field { NO_TAG_MV } else { 0 };
            return vec![analog_drive(now_ns, PIN_ENVELOPE, mv)];
        };
        let mut out = vec![];
        let halves = em4100_halves(id);
        let frame_ns = halves.len() as u64 * HALF_BIT_NS;
        if self.queued_to_ns < now_ns {
            self.queued_to_ns = now_ns;
        }
        while self.queued_to_ns < now_ns + AHEAD_NS {
            out.push(analog_wave(self.queued_to_ns, PIN_ENVELOPE, HALF_BIT_NS, &halves));
            self.queued_to_ns += frame_ns;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_em4100_frame_is_its_header_its_rows_with_parity_its_columns_and_a_stop() {
        let bits = em4100_bits([0x01, 0x02, 0x03, 0x04, 0x05]);
        assert_eq!(bits.len(), 64);
        assert!(bits[..9].iter().all(|b| *b), "nine ones");
        // The first row: nibble 0 (0000), even parity 0.
        assert_eq!(&bits[9..14], &[false, false, false, false, false]);
        // The second: nibble 1 (0001), parity 1.
        assert_eq!(&bits[14..19], &[false, false, false, true, true]);
        // Every row has even parity with its parity bit.
        for row in bits[9..59].chunks(5) {
            assert_eq!(row.iter().filter(|b| **b).count() % 2, 0, "{row:?}");
        }
        // Every column, the column parity bit with it, is even.
        for c in 0..4 {
            let ones = bits[9..59].chunks(5).filter(|r| r[c]).count() + bits[59 + c] as usize;
            assert_eq!(ones % 2, 0, "column {c}");
        }
        assert!(!bits[63], "the stop bit");
    }

    #[test]
    fn a_frame_is_two_levels_a_bit_in_manchester() {
        let h = em4100_halves([0xAB, 0xCD, 0xEF, 0x01, 0x23]);
        assert_eq!(h.len(), 128);
        assert_eq!(&h[..2], &[TAG_HIGH_MV, TAG_LOW_MV], "a one");
        assert_eq!(&h[126..], &[TAG_LOW_MV, TAG_HIGH_MV], "the stop bit, a zero");
    }

    #[test]
    fn the_envelope_is_queued_ahead_only_with_a_card_in_the_field() {
        let mut r = Rfid::default();
        assert_eq!(r.tick(0).len(), 1, "no field: the pad goes flat at 0 V, once");
        assert!(r.tick(1_000_000).is_empty());
        r.set_card(Some([1, 2, 3, 4, 5]));
        assert!(r.tick(2_000_000).is_empty(), "a card, but no field");
        r.pwm(8_000, 4_000);
        let first = r.tick(3_000_000);
        assert_eq!(first.len(), 7, "some 200 ms of 32.8 ms frames");
        assert!(r.tick(3_000_000).is_empty(), "already queued");
        assert_eq!(r.tick(3_000_000 + 33_000_000).len(), 1, "a frame on, a frame more");
        r.pwm(0, 0);
        assert_eq!(r.tick(40_000_000).len(), 1, "the field off: flat again, once");
        r.pwm(8_000, 4_000);
        r.set_card(None);
        assert_eq!(r.tick(50_000_000).len(), 1, "the field, no card: flat at its own level");
    }

    #[test]
    fn a_pwm_that_is_not_the_carrier_is_no_field() {
        let mut r = Rfid::default();
        r.set_card(Some([1, 2, 3, 4, 5]));
        r.pwm(1_000_000, 500_000);
        assert_eq!(r.tick(0).len(), 1, "flat");
        r.pwm(8_000, 0);
        assert!(r.tick(1).is_empty(), "held low is no carrier either");
    }
}
