# Roadmap

The aim: **the same binary runs on the board and in the emulator** - the
official kodeOS, the apps from apps.kode.diy, an Arduino upload through the
mailbox - with nothing linked in for the emulator. That is where it stands:
there is one build, the board's.

Since esp-emu 1.1.0 a board binary runs unchanged: kodeOS v0.1.1's factory
pack boots in kode-emu with its screen, its microSD, and its C5's WiFi and
BLE. Since esp-emu 1.3.0 the USB-C port is esp-emu's too, with kode-emu as
the computer on its cable, and the console is the firmware's USB-Serial/JTAG,
so kemu, the component kode-emu linked into a build for the emulator, is
gone.

## Where each part stands (on esp-emu 1.3.0)

| Part of the Kode Dot | Today | Waits for |
|---|---|---|
| ESP32-P4, flash, PSRAM | esp-emu | - |
| I2C chips, buttons, IRQs | esp-emu's virtual parts, answered by kode-emu | - |
| MIPI-DSI panel (410×502) | esp-emu (1.1.0); kode-emu is the panel on DSI virtual channel 0 over `--cosim-tcp`: the rows that changed, and DCS for lit, asleep and brightness. A read of the panel is answered with zeros. Since 1.2.0 the screen survives a flash write, so an app adopted from the mailbox keeps it ([esp-emulator#64](https://github.com/espressif/esp-emulator/issues/64)) | - |
| JPEG and PPA | esp-emu (1.1.0); no JPEG decode to YUV yet | - |
| I2S (speaker, microphone) | esp-emu; kode-emu is the ES8311's audio end. Since 1.1.0 the word clock's edges reach only a consumer that watches GPIO 37 ([esp-emulator#52](https://github.com/espressif/esp-emulator/issues/52)) | - |
| microSD (SDMMC slot 0) | esp-emu (1.1.0, `--sd`); no card in or out while it runs, so the page's switch restarts the Kode Dot | removing a card at run time |
| ESP32-C5 over SDIO (WiFi, BLE) | esp-emu (1.1.0): Kode's kode_slave_c5 in a second esp-emu, `--hosted`; esp-emu's open soft AP "kode-emu". Its BLE controller is Bumble's virtual link (`--ble-hci`), with a phone on it in the window (`ble.rs`) | - |
| The C5's infrared | the C5's RMT, in esp-emu; kode-emu reads IO24's edges over the C5's `--cosim-tcp` (NEC decoded) and plays a remote's frames into IO23 | - |
| The C5's 32 kHz crystal; light sleep | missing in esp-emu | [esp-emulator#54](https://github.com/espressif/esp-emulator/issues/54) |
| esp-emu's source and terms | - | [esp-emulator#10](https://github.com/espressif/esp-emulator/issues/10) |
| IMU, magnetometer | `kodedot-chips` (QMI8658A, QMC5883P) posed from the page (`MOTION`); no FIFO or IMU events | - |
| USB-OTG (the USB-C port) | esp-emu (1.3.0): the firmware's own TinyUSB on the P4's full-speed USB-OTG, in every binary; kode-emu is the computer on the cable over the co-simulation's USB host (`--usb-host cosim`, `usblink.rs`): mass storage, keyboards and mice, and a CDC-ACM serial port (kodeOS's dock console), which the console's input then goes through. No isochronous (UVC) | - |
| Console | the firmware's USB-Serial/JTAG through esp-emu's stdin and stdout, handed on 64 bytes at a time: esp-emu drops what overflows its receive FIFO. With the computer plugged in, through kodeOS's USB serial port instead, at USB's pace | [esp-emulator#86](https://github.com/espressif/esp-emulator/issues/86) |
| Clock | set from the network, as on a board; with no network it stays unset | - |
| 125 kHz RFID | kode-emu (`rfid.rs`): the carrier's PWM on GPIO47 says when the field is on, and an EM4100 card's envelope is played into GPIO54's ADC (`AnalogWave`); reading only, no writing or emulating | - |
| Expansion header J3 | esp-emu's own `.wasm` parts (`--cosim-board`), from Espressif's examples kit for the pinned esp-emu, on the positions the page picks (`parts.rs`). They are placed when esp-emu starts, so plugging one in or out restarts the Kode Dot. Serial parts reach UART0 and UART1 only | [esp-emulator#89](https://github.com/espressif/esp-emulator/issues/89) |
| NFC | kode-emu (`nfc.rs`): the ST25R3916B on SPI (its chip select a GPIO the driver drives, watched for each access's bounds) and an ISO 14443-3A Type 2 tag; reading a UID and NDEF only, no card emulation, no other tag types | - |

## Next releases

- **0.3.0 - the board's own binaries.** The screen, the microSD and the C5
  leave kemu on esp-emu 1.1.0.
- **0.3.1 - esp-emu 1.2.0**, the window in English and its speed readout.
- **0.4.0 - kode-emu, esp-emu 1.3.0**: no stall at the boot, faster, and
  the USB-C port in esp-emu for every binary.
- **0.5.0 - one build** (next): kemu is gone; the console is the
  USB-Serial/JTAG, installs go through the mailbox, the clock comes from the
  network.

Alongside these, whenever they are ready:

- **The web.** Today kode-emu runs on your own computer. A hosted
  emulator, for apps.kode.diy, will be designed again when it is needed.
- **Speed.** Each esp-emu runs on one core: about real time on an Apple
  M-series Mac, a third of it on a small x86 server - [esp-emulator#53](https://github.com/espressif/esp-emulator/issues/53).
  The C5 runs in its own process, on a core of its own.
  The stall while the P4 talked to the C5 is gone in esp-emu 1.3.0
  ([esp-emulator#70](https://github.com/espressif/esp-emulator/issues/70)).
- **`--cosim-wait N`** (to propose to Espressif): hold the chip in reset
  until N devices have registered, which saves the double boot at start.
