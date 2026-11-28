//! The Kode Dot's NFC reader, an ST25R3916B on SPI, and a tag held to it.
//!
//! kode-sdk drives the reader through ST's RFAL (`kdrv_st25r3916.c`): the
//! chip select is a GPIO it drives by hand (GPIO28), and one access - a
//! register read or write, a FIFO load or read, a direct command - is every
//! SPI transfer between that pin going low and going high. [`St25r3916`]
//! answers those accesses as far as RFAL goes to read a tag's UID and its
//! memory: its identity, the oscillator, the regulators and the field, the
//! interrupt registers (read to clear, the IRQ line high while one that is not
//! masked is pending), the FIFO, and the transmit commands. A transmission
//! reaches [`Tag`], an ISO 14443-3A Type 2 tag (an NTAG-like one with a 4- or
//! 7-byte UID), whose answer comes back through the FIFO as the chip would
//! put it there: with its CRC when the frame has one.

/// The reader's chip select, a GPIO the driver drives by hand.
pub const PIN_CS: u8 = 28;
pub const PIN_CLK: u8 = 30;
pub const PIN_MOSI: u8 = 31;
pub const PIN_MISO: u8 = 32;

// Registers (space A).
const REG_OP_CONTROL: usize = 0x02;
const OP_EN: u8 = 0x80;
const OP_TX_EN: u8 = 0x08;
const REG_IRQ_MASK: usize = 0x16; // ..0x19
const REG_IRQ: usize = 0x1A; // ..0x1D, read to clear
const REG_FIFO_STATUS1: usize = 0x1E;
const REG_FIFO_STATUS2: usize = 0x1F;
const REG_COLLISION: usize = 0x20;
const REG_AD_RESULT: usize = 0x25;
const REG_AUX_DISPLAY: usize = 0x31;
const AUX_OSC_OK: u8 = 0x10;
const AUX_RX_ON: u8 = 0x08;
const REG_IC_IDENTITY: usize = 0x3F;
/// ST25R3916B, as the board's reads (type 0x30, revision 1).
const IC_IDENTITY: u8 = 0x31;

// Interrupt bits, by register (0x1A, 0x1B, 0x1C, 0x1D).
const I_OSC: (usize, u8) = (0, 0x80);
const I_RXS: (usize, u8) = (0, 0x20);
const I_RXE: (usize, u8) = (0, 0x10);
const I_TXE: (usize, u8) = (0, 0x08);
const I_DCT: (usize, u8) = (1, 0x80);
const I_NRE: (usize, u8) = (1, 0x40);
const I_CAT: (usize, u8) = (1, 0x02);
const I_APON: (usize, u8) = (3, 0x20);

const FIFO_MAX: usize = 512;

/// What one access is, from its first byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Access {
    /// Nothing clocked yet.
    Start,
    Write {
        addr: usize,
        space_b: bool,
    },
    Read {
        addr: usize,
        space_b: bool,
    },
    /// 0xFB: the next byte is a space-B register's address.
    SpaceB,
    /// 0xFC: a test register; the next byte is its address, then data.
    Test,
    TestData,
    FifoLoad,
    FifoRead,
    /// A PT memory load or read: nothing here keeps it.
    PtMemory {
        read: bool,
    },
    /// A direct command was given: anything more is ignored.
    Done,
}

/// The ST25R3916B as RFAL sees it over SPI.
#[derive(Debug)]
pub struct St25r3916 {
    regs: [u8; 64],
    regs_b: [u8; 64],
    /// Pending interrupts, 0x1A..0x1D.
    irq: [u8; 4],
    fifo: Vec<u8>,
    access: Access,
    selected: bool,
    /// The tag in the field, if one is held to the antenna.
    tag: Option<Tag>,
}

impl Default for St25r3916 {
    fn default() -> St25r3916 {
        let mut chip = St25r3916 {
            regs: [0; 64],
            regs_b: [0; 64],
            irq: [0; 4],
            fifo: vec![],
            access: Access::Start,
            selected: false,
            tag: None,
        };
        chip.set_default();
        chip
    }
}

impl St25r3916 {
    /// A tag held to the antenna, or none.
    pub fn set_tag(&mut self, tag: Option<Tag>) {
        self.tag = tag;
    }

    /// The chip select moved: low begins an access, high ends it.
    pub fn select(&mut self, selected: bool) {
        self.selected = selected;
        self.access = Access::Start;
    }

    /// One SPI transfer inside an access: what the chip puts on MISO.
    pub fn transfer(&mut self, tx: &[u8]) -> Vec<u8> {
        tx.iter().map(|b| self.byte(*b)).collect()
    }

    /// Whether the IRQ line is high: an interrupt pending that is not masked.
    pub fn irq_line(&self) -> bool {
        (0..4).any(|i| self.irq[i] & !self.regs[REG_IRQ_MASK + i] != 0)
    }

    fn raise(&mut self, (reg, bit): (usize, u8)) {
        self.irq[reg] |= bit;
    }

    fn set_default(&mut self) {
        self.regs = [0; 64];
        self.regs_b = [0; 64];
        self.irq = [0; 4];
        self.fifo.clear();
    }

    fn byte(&mut self, b: u8) -> u8 {
        match self.access {
            Access::Start => {
                self.access = match b {
                    0x00..=0x3F => Access::Write { addr: usize::from(b & 0x3F), space_b: false },
                    0x40..=0x7F => Access::Read { addr: usize::from(b & 0x3F), space_b: false },
                    0x80 => Access::FifoLoad,
                    0x9F => Access::FifoRead,
                    0xA0 | 0xA8 | 0xAC => Access::PtMemory { read: false },
                    0xBF => Access::PtMemory { read: true },
                    0xFB => Access::SpaceB,
                    0xFC => Access::Test,
                    0xC0..=0xFA | 0xFD..=0xFF => {
                        self.command(b);
                        Access::Done
                    }
                    _ => Access::Done,
                };
                0
            }
            Access::SpaceB => {
                let addr = usize::from(b & 0x3F);
                self.access = if b & 0x40 != 0 {
                    Access::Read { addr, space_b: true }
                } else {
                    Access::Write { addr, space_b: true }
                };
                0
            }
            Access::Test => {
                self.access = Access::TestData;
                0
            }
            Access::Write { addr, space_b } => {
                self.write(addr, space_b, b);
                self.access = Access::Write { addr: (addr + 1) & 0x3F, space_b };
                0
            }
            Access::Read { addr, space_b } => {
                self.access = Access::Read { addr: (addr + 1) & 0x3F, space_b };
                self.read(addr, space_b)
            }
            Access::FifoLoad => {
                if self.fifo.len() < FIFO_MAX {
                    self.fifo.push(b);
                }
                0
            }
            Access::FifoRead => {
                if self.fifo.is_empty() {
                    0
                } else {
                    self.fifo.remove(0)
                }
            }
            Access::TestData | Access::PtMemory { .. } | Access::Done => 0,
        }
    }

    fn write(&mut self, addr: usize, space_b: bool, v: u8) {
        if space_b {
            self.regs_b[addr] = v;
            return;
        }
        let was = self.regs[addr];
        self.regs[addr] = v;
        if addr == REG_OP_CONTROL && v & OP_EN != 0 && was & OP_EN == 0 {
            // The oscillator starts, and says so.
            self.raise(I_OSC);
        }
    }

    fn read(&mut self, addr: usize, space_b: bool) -> u8 {
        if space_b {
            return self.regs_b[addr];
        }
        match addr {
            REG_IRQ..=0x1D => std::mem::take(&mut self.irq[addr - REG_IRQ]),
            REG_FIFO_STATUS1 => self.fifo.len().min(0xFF) as u8,
            // No last-byte bits, no overflow; bit 7 of the count is never needed.
            REG_FIFO_STATUS2 | REG_COLLISION => 0,
            REG_AUX_DISPLAY => {
                let on = self.regs[REG_OP_CONTROL] & OP_EN != 0;
                if on {
                    AUX_OSC_OK | AUX_RX_ON
                } else {
                    0
                }
            }
            REG_IC_IDENTITY => IC_IDENTITY,
            // The general purpose timer is never running.
            0x24 => self.regs[0x24] & !0x04,
            _ => self.regs[addr],
        }
    }

    fn command(&mut self, c: u8) {
        match c {
            0xC1 => self.set_default(),
            0xC2 | 0xDB => self.fifo.clear(),
            0xC8 => {
                // Field on: the RF collision avoidance finds none.
                self.regs[REG_OP_CONTROL] |= OP_TX_EN;
                self.raise(I_APON);
                self.raise(I_CAT);
            }
            0xC6 | 0xC7 => {
                // REQA or WUPA: short frames, no CRC either way.
                let wake = c == 0xC7;
                self.fifo.clear();
                self.raise(I_TXE);
                let answer = self.field_tag().and_then(|t| t.reqa(wake));
                self.answer(answer, false);
            }
            0xC4 | 0xC5 => {
                // The FIFO's frame, with its CRC (0xC4) or without (0xC5).
                let frame = std::mem::take(&mut self.fifo);
                let crc = c == 0xC4;
                self.raise(I_TXE);
                let answer = self.field_tag().and_then(|t| t.frame(&frame));
                self.answer(answer, crc);
            }
            0xDF => {
                // Measure the supply: some 3.3 V at 23.4 mV a step.
                self.regs[REG_AD_RESULT] = 0x8C;
                self.raise(I_DCT);
            }
            0xD3 | 0xD6 | 0xD9 | 0xEA => self.raise(I_DCT),
            _ => {}
        }
    }

    /// The tag, if one is held to the antenna and the field is on.
    fn field_tag(&mut self) -> Option<&mut Tag> {
        if self.regs[REG_OP_CONTROL] & OP_TX_EN == 0 {
            return None;
        }
        self.tag.as_mut()
    }

    /// What the tag said into the FIFO, or the no-response timer running out.
    fn answer(&mut self, answer: Option<Vec<u8>>, crc: bool) {
        match answer {
            Some(mut data) => {
                if crc {
                    let c = crc_a(&data);
                    data.extend_from_slice(&c.to_le_bytes());
                }
                self.fifo = data;
                self.raise(I_RXS);
                self.raise(I_RXE);
            }
            None => self.raise(I_NRE),
        }
    }
}

/// ISO/IEC 14443-3 CRC_A (CRC-16/ISO-IEC-14443-3-A), sent low byte first.
pub fn crc_a(data: &[u8]) -> u16 {
    let mut crc: u16 = 0x6363;
    for &b in data {
        let mut b = b ^ (crc as u8);
        b ^= b << 4;
        crc = (crc >> 8) ^ (u16::from(b) << 8) ^ (u16::from(b) << 3) ^ (u16::from(b) >> 4);
    }
    crc
}

/// Where a tag is in ISO 14443-3A's activation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TagState {
    Idle,
    /// Answered REQA/WUPA: in anticollision, at cascade level `0` or `1`.
    Ready(u8),
    Active,
    Halt,
}

/// An ISO 14443-3A Type 2 tag (NTAG-like): its UID and its pages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tag {
    uid: Vec<u8>,
    pages: Vec<[u8; 4]>,
    state: TagState,
}

impl Tag {
    /// A tag with this UID (4 or 7 bytes) and, if `text`, an NDEF text
    /// record in its memory: an NTAG213's 45 pages.
    pub fn new(uid: Vec<u8>, text: Option<&str>) -> Option<Tag> {
        if uid.len() != 4 && uid.len() != 7 {
            return None;
        }
        let mut pages = vec![[0u8; 4]; 45];
        // Pages 0-1: the UID and its check bytes, as an NTAG keeps them.
        if uid.len() == 7 {
            let bcc0 = 0x88 ^ uid[0] ^ uid[1] ^ uid[2];
            let bcc1 = uid[3] ^ uid[4] ^ uid[5] ^ uid[6];
            pages[0] = [uid[0], uid[1], uid[2], bcc0];
            pages[1] = [uid[3], uid[4], uid[5], uid[6]];
            pages[2] = [bcc1, 0x48, 0x00, 0x00];
        } else {
            pages[0] = [uid[0], uid[1], uid[2], uid[3]];
        }
        // Page 3: the capability container, NDEF 1.0, 144 bytes, read-write.
        pages[3] = [0xE1, 0x10, 0x12, 0x00];
        let mut tlv = vec![];
        if let Some(text) = text {
            let mut payload = vec![0x02, b'e', b'n'];
            payload.extend(text.as_bytes().iter().take(100));
            let mut record = vec![0xD1, 0x01, payload.len() as u8, b'T'];
            record.extend(payload);
            tlv.push(0x03);
            tlv.push(record.len() as u8);
            tlv.extend(record);
        } else {
            tlv.extend([0x03, 0x00]);
        }
        tlv.push(0xFE);
        for (i, chunk) in tlv.chunks(4).enumerate() {
            let mut page = [0u8; 4];
            page[..chunk.len()].copy_from_slice(chunk);
            pages[4 + i] = page;
        }
        Some(Tag { uid, pages, state: TagState::Idle })
    }

    fn cascade(&self, level: u8) -> [u8; 4] {
        match (self.uid.len(), level) {
            (7, 0) => [0x88, self.uid[0], self.uid[1], self.uid[2]],
            (7, _) => [self.uid[3], self.uid[4], self.uid[5], self.uid[6]],
            _ => [self.uid[0], self.uid[1], self.uid[2], self.uid[3]],
        }
    }

    /// REQA (only from IDLE) or WUPA (from HALT too): the ATQA.
    fn reqa(&mut self, wake: bool) -> Option<Vec<u8>> {
        match self.state {
            TagState::Halt if !wake => None,
            _ => {
                self.state = TagState::Ready(0);
                // A double-size UID says so in the ATQA, as an NTAG's 0x0044.
                Some(if self.uid.len() == 7 { vec![0x44, 0x00] } else { vec![0x04, 0x00] })
            }
        }
    }

    /// A standard frame, without the CRC the chip adds or checks.
    fn frame(&mut self, f: &[u8]) -> Option<Vec<u8>> {
        let level = match f.first() {
            Some(0x93) => 0,
            Some(0x95) => 1,
            Some(0x50) => {
                self.state = TagState::Halt;
                return None;
            }
            Some(0x30) if self.state == TagState::Active => {
                // READ: four pages from the one asked, wrapping.
                let start = usize::from(*f.get(1)?);
                let n = self.pages.len();
                return Some((0..4).flat_map(|i| self.pages[(start + i) % n]).collect());
            }
            _ => return None,
        };
        if self.state != TagState::Ready(level) {
            return None;
        }
        let cl = self.cascade(level);
        let bcc = cl.iter().fold(0, |a, b| a ^ b);
        match f.get(1) {
            // ANTICOLLISION: the whole cascade level and its BCC.
            Some(0x20) => Some(vec![cl[0], cl[1], cl[2], cl[3], bcc]),
            // SELECT: the SAK, its cascade bit set while the UID goes on.
            Some(0x70) if f.get(2..6) == Some(&cl[..]) => {
                let more = self.uid.len() == 7 && level == 0;
                self.state = if more { TagState::Ready(1) } else { TagState::Active };
                Some(vec![if more { 0x04 } else { 0x00 }])
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One access: the chip selected, these transfers, then let go.
    fn access(chip: &mut St25r3916, transfers: &[&[u8]]) -> Vec<Vec<u8>> {
        chip.select(true);
        let out = transfers.iter().map(|t| chip.transfer(t)).collect();
        chip.select(false);
        out
    }

    fn read(chip: &mut St25r3916, addr: u8, n: usize) -> Vec<u8> {
        access(chip, &[&[0x40 | addr], &vec![0; n]])[1].clone()
    }

    fn irqs(chip: &mut St25r3916) -> Vec<u8> {
        read(chip, 0x1A, 4)
    }

    fn command(chip: &mut St25r3916, c: u8) {
        access(chip, &[&[c]]);
    }

    fn transceive(chip: &mut St25r3916, frame: &[u8], with_crc: bool) -> Vec<u8> {
        access(chip, &[&[0x80], frame]);
        command(chip, if with_crc { 0xC4 } else { 0xC5 });
        let n = usize::from(read(chip, 0x1E, 1)[0]);
        access(chip, &[&[0x9F], &vec![0; n]])[1].clone()
    }

    fn up_with(tag: Option<Tag>) -> St25r3916 {
        let mut chip = St25r3916::default();
        chip.set_tag(tag);
        command(&mut chip, 0xC1);
        access(&mut chip, &[&[0x02], &[OP_EN]]);
        command(&mut chip, 0xC8);
        irqs(&mut chip);
        chip
    }

    #[test]
    fn rfal_finds_the_chip_its_identity_its_oscillator_and_its_supply() {
        let mut chip = St25r3916::default();
        command(&mut chip, 0xC1);
        assert_eq!(read(&mut chip, 0x3F, 1), vec![0x31]);
        assert_eq!(read(&mut chip, 0x31, 1)[0] & AUX_OSC_OK, 0, "no oscillator before en");
        access(&mut chip, &[&[0x02], &[OP_EN]]);
        assert_eq!(read(&mut chip, 0x31, 1)[0] & AUX_OSC_OK, AUX_OSC_OK);
        assert_eq!(irqs(&mut chip)[0] & 0x80, 0x80, "OSC");
        assert_eq!(irqs(&mut chip), vec![0; 4], "read to clear");
        command(&mut chip, 0xDF);
        assert_eq!(read(&mut chip, 0x25, 1), vec![0x8C]);
        assert_eq!(irqs(&mut chip)[1] & 0x80, 0x80, "DCT");
    }

    #[test]
    fn space_b_and_test_registers_are_not_space_a_s() {
        let mut chip = St25r3916::default();
        access(&mut chip, &[&[0xFB], &[0x2C, 0x55]]);
        access(&mut chip, &[&[0xFC], &[0x01, 0x40]]);
        assert_eq!(access(&mut chip, &[&[0xFB], &[0x40 | 0x2C, 0]])[1][1], 0x55);
        assert_eq!(read(&mut chip, 0x2C, 1), vec![0x00], "space A's 0x2C untouched");
        assert_eq!(read(&mut chip, 0x01, 1), vec![0x00], "the test register is not IO_CONF2");
    }

    #[test]
    fn the_irq_line_is_high_only_for_an_interrupt_that_is_not_masked() {
        let mut chip = St25r3916::default();
        access(&mut chip, &[&[0x16], &[0xFF, 0xFF, 0xFF, 0xFF]]);
        access(&mut chip, &[&[0x02], &[OP_EN]]);
        assert!(!chip.irq_line(), "OSC pending, but masked");
        access(&mut chip, &[&[0x16], &[0x7F]]);
        assert!(chip.irq_line());
        irqs(&mut chip);
        assert!(!chip.irq_line());
    }

    #[test]
    fn with_no_tag_a_reqa_gets_no_response() {
        let mut chip = up_with(None);
        command(&mut chip, 0xC6);
        let i = irqs(&mut chip);
        assert_eq!(i[0] & 0x08, 0x08, "TXE");
        assert_eq!(i[1] & 0x40, 0x40, "NRE");
        assert_eq!(i[0] & 0x10, 0, "no RXE");
    }

    #[test]
    fn a_seven_byte_uid_is_read_through_two_cascade_levels() {
        let uid = vec![0x04, 0xA1, 0xB2, 0xC3, 0xD4, 0xE5, 0xF6];
        let mut chip = up_with(Tag::new(uid.clone(), None));
        command(&mut chip, 0xC6);
        assert_eq!(irqs(&mut chip)[0] & 0x30, 0x30, "RXS and RXE");
        assert_eq!(access(&mut chip, &[&[0x9F], &[0, 0]])[1], vec![0x44, 0x00], "ATQA");
        // HLTA, then WUPA wakes it.
        assert!(transceive(&mut chip, &[0x50, 0x00], true).is_empty());
        command(&mut chip, 0xC6);
        assert_eq!(irqs(&mut chip)[1] & 0x40, 0x40, "a halted tag ignores REQA");
        command(&mut chip, 0xC7);
        assert_eq!(read(&mut chip, 0x1E, 1), vec![2]);
        access(&mut chip, &[&[0x9F], &[0, 0]]);
        let cl1 = transceive(&mut chip, &[0x93, 0x20], false);
        assert_eq!(cl1, vec![0x88, 0x04, 0xA1, 0xB2, 0x88 ^ 0x04 ^ 0xA1 ^ 0xB2]);
        let sak1 = transceive(&mut chip, &[0x93, 0x70, cl1[0], cl1[1], cl1[2], cl1[3], cl1[4]], true);
        assert_eq!(sak1.len(), 3, "the SAK and its CRC");
        assert_eq!(sak1[0], 0x04, "the UID goes on");
        let cl2 = transceive(&mut chip, &[0x95, 0x20], false);
        assert_eq!(&cl2[..4], &uid[3..]);
        let sak2 = transceive(&mut chip, &[0x95, 0x70, cl2[0], cl2[1], cl2[2], cl2[3], cl2[4]], true);
        assert_eq!(sak2[0], 0x00, "Type 2, complete");
        assert_eq!(u16::from_le_bytes([sak2[1], sak2[2]]), crc_a(&[0x00]));
    }

    #[test]
    fn an_active_tag_reads_its_capability_container_and_its_ndef_text() {
        let uid = vec![0x11, 0x22, 0x33, 0x44];
        let mut chip = up_with(Tag::new(uid, Some("hola")));
        command(&mut chip, 0xC6);
        irqs(&mut chip);
        access(&mut chip, &[&[0x9F], &[0, 0]]);
        let cl = transceive(&mut chip, &[0x93, 0x20], false);
        transceive(&mut chip, &[0x93, 0x70, cl[0], cl[1], cl[2], cl[3], cl[4]], true);
        let block3 = transceive(&mut chip, &[0x30, 3], true);
        assert_eq!(block3.len(), 18, "four pages and the CRC");
        assert_eq!(&block3[..4], &[0xE1, 0x10, 0x12, 0x00]);
        assert_eq!(&block3[4..6], &[0x03, 11], "an NDEF TLV of 11 bytes");
        assert_eq!(&block3[6..10], &[0xD1, 0x01, 7, b'T']);
    }

    #[test]
    fn crc_a_is_iso_14443_s() {
        // ISO/IEC 14443-3 annex B: 0x00 0x00 gives 0x1EA0.
        assert_eq!(crc_a(&[0x00, 0x00]), 0x1EA0);
        // HLTA goes on air as 50 00 57 CD: the CRC low byte first.
        assert_eq!(crc_a(&[0x50, 0x00]).to_le_bytes(), [0x57, 0xCD]);
    }

    #[test]
    fn a_uid_is_four_or_seven_bytes() {
        assert!(Tag::new(vec![1, 2, 3], None).is_none());
        assert!(Tag::new(vec![1, 2, 3, 4, 5], None).is_none());
    }
}
