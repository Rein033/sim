# The kode-emu guide

Everything the [README](../README.md) leaves out: how the emulator is put together, every command, and each part of the Kode Dot it models.

## How it works

```
 ┌──────────────── esp-emu (ESP32-P4) ──────────────┐            ┌────────── kode-emu (Rust) ─────────┐
 │ your app / kodeOS        (unchanged)             │            │ the board's chips (kodedot-chips)  │
 │ kode.h → Active Objects → kdrv (unchanged)       │ cosim-tcp  │  TCA6408A, CST820, KTD2026,        │
 │ I2C, GPIO, I2S, MIPI-DSI ────────────────────────┼────────────┤  AW86233, BQ25896, CW2217, ES8311, │
 │ SDMMC slot 0 ── --sd card.img                    │            │  the AMOLED (CO5300)               │
 │ SDMMC slot 1 ── --hosted ──┐                     │            │                                    │
 │ USB-OTG ── --usb-host cosim┼─────────────────────┼ cosim-tcp ─┤ the computer on the USB-C cable    │
 │ USB-Serial/JTAG: console ──┼─────────────────────┼ stdin/out ─┤ bridge: screen/LED/state, /ws ↔   │
 └────────────────────────────┼─────────────────────┘            │  the page, the serial port         │
 ┌─ esp-emu (ESP32-C5) ───────┴─────────────────────┐            └────────────────────────────────────┘
 │ kode_slave_c5 (Kode's C5 firmware): WiFi, BLE    │
 │ --net user: esp-emu's soft AP "kode-emu" → Mac   │
 └──────────────────────────────────────────────────┘
```

The board's chips are esp-emu's virtual parts: kode-emu answers the P4's
I2C and drives its GPIOs over esp-emu's `--cosim-tcp`, in-process, as the
real chips do for the kode-sdk drivers - the KTD2026 LED, the TCA6408A with
five buttons and the touch IRQ, the CST820 touch, the AW86233 haptic, the
BQ25896 charger and the CW2217 gauge sharing one battery, and the ES8311
codec, and the QMI8658A IMU and the QMC5883P magnetometer, which measure
what the page's "Motion" card poses. The codec's sound is esp-emu's I2S
too: kode-emu is the codec's end of the data pads, so what the firmware plays
reaches the Mac's speaker and the Mac's microphone reaches the firmware's
recordings, under the stock I2S driver. Chips that are not simulated (the NFC
reader) do not answer, so the drivers see them absent, as on a board without them.

The rest is esp-emu's too, since 1.1.0. The AMOLED is the panel on the P4's
MIPI-DSI link: the firmware's own `esp_lcd` DSI bus, DBI commands and DPI
panel run, and kode-emu takes the rows of each frame that changed, and the
DCS commands that light it, dim it and put it to sleep, over `--cosim-tcp`.
The microSD is esp-emu's SDMMC host with a card image in slot 0 (`--sd`).
The ESP32-C5 is a second esp-emu running Kode's own C5 firmware,
[kode_slave_c5](https://github.com/kodediy/kode_slave_c5), bridged to the
P4's SDIO slot 1 (`--hosted`): the real ESP-Hosted link, with the WiFi, the
BLE and the vault on the C5, as on the board.

The USB-C port is esp-emu's since 1.3.0: the firmware's own TinyUSB runs on
the P4's USB-OTG, and kode-emu is the computer on the cable, over the
co-simulation's USB host (`--usb-host cosim`). The console is the firmware's
USB-Serial/JTAG through esp-emu's stdin and stdout, as the USB-C port's
serial port is on the board.

So there is one build, the board's: nothing is linked in for the emulator,
and what `kode-emu build` makes is what you flash on a Kode Dot. kodeOS's
own release and the apps from apps.kode.diy run as they are.

`kode-emu` never touches the project: it copies it to
`~/Library/Caches/kode-emu/<name>-<hash>/src` and builds there. It builds against the kode-sdk the
project pins. The copy leaves out the project's top-level `build/`,
`build_*/`, `managed_components/`, `.git`, `sdkconfig` and `sdkconfig.old`
(the same names deeper down, `main/build_info.c` say, are source and go
along), and keeps what the last build made there: its `sdkconfig`, its
`managed_components/` and its `dependencies.lock` (the project's own, when it
has one, goes in whenever it changes). Files kode-emu rewrites are written
only when their text changes, and the `sdkconfig` goes only when what it is
made from does - the project's `sdkconfig.defaults*`, the board's
settings, the `--sdk` - so building an unchanged project again neither
configures nor solves its dependencies again.

## Install

1. ESP-IDF **v6.1** in `~/.espressif` (the one kodeOS ships with; kode-emu
   sources `~/.espressif/tools/activate_idf_v6.1.sh`, or, without it,
   `$IDF_PATH/export.sh`; with neither, a build says what it looked for).
2. Rust (stable), and kode-emu built, with a link so any terminal finds it:
   ```
   cargo build --release
   ln -sf "$PWD/target/release/kode-emu" ~/.local/bin/kode-emu
   ```
   The binary uses the page (`web/`) of the checkout it was built from, so
   keep the checkout where it is (`$KODE_EMU_WEB` points elsewhere).
3. `esp-emu` **1.3.0** - installed by kode-emu on its first run, with
   Espressif's installer, into `~/Library/Caches/kode-emu/esp-emu-1.3.0`
   (`$KODE_EMU_TOOLS` moves that folder; an `esp-emu` on PATH is left alone;
   `KODE_EMU_ESP_EMU` names another binary to run instead). Beside it, on the
   first run too, the C5's firmware: kode_slave_c5, fetched from GitHub and
   built with your ESP-IDF into `kode_c5-<version>` in the same folder
   (`$KODE_EMU_C5` names another image instead).

kode-emu is made for the Mac (Apple silicon). Its host suites also run on
Linux, where the cache is `$XDG_CACHE_HOME/kode-emu` (or
`~/.cache/kode-emu`) and a card image is formatted with mtools' `mformat`
(on the Mac, `diskutil` when mtools is not installed). `$KODE_EMU_CACHE` moves the cache: the builds, the
card and the notes of the emulators running.

### Linux

Tried on Debian 12 (12.12), x86_64, with kode-sim 0.3.1 (now kode-emu) on esp-emu 1.2.0. What a fresh machine needs besides Rust:

```bash
sudo apt install build-essential rsync mtools
```

- `build-essential`: the C linker `cargo build` uses.
- `rsync`: `kode-emu build` copies the project into its cache with it.
- `mtools`: `mformat` makes the microSD image.

ESP-IDF v6.1 can stay where it is: without `~/.espressif/tools/activate_idf_v6.1.sh`,
kode-emu sources `$IDF_PATH/export.sh`, so `export IDF_PATH=/path/to/esp-idf` is enough.
On its first run kode-emu installs the `x86_64-unknown-linux-gnu` release of esp-emu
and builds the C5's firmware (kode_slave_c5) with that ESP-IDF; this needs no other Debian
package, only ESP-IDF's tools for both chips: `./install.sh esp32p4,esp32c5`.

Without a desktop (a server, a container), `kode-emu run --no-open` serves the page on
`--port` and opens no window; reach it through an SSH tunnel
(`ssh -L 8765:127.0.0.1:8765 host`) or a proxy in front of it.

## Use

```
kode-emu run <project>                 # build, boot, open the Kode Dot's window
kode-emu run --no-open <project>       # no window: the page stays at the address it prints
kode-emu run --sdk <kode-sdk> <example> # an example, against a local kode-sdk
kode-emu run --firmware factory-flash.bin # a flash from elsewhere; --elf is optional
kode-emu build <project>               # only build (--json: what it built, on stdout)
kode-emu install <app>                 # build an app, into app_pending and a reset: as an Arduino upload
kode-emu install --port 8766 <app>     # into the emulator whose page is on 8766, when two run
kode-emu run --exit-on-crash <project> # exit non-zero if the firmware crashes (scripts, CI)
kode-emu run --forward 25565 <project> # 127.0.0.1:25565 on the Mac reaches the Kode Dot's 25565
kode-emu run --no-wifi <project>       # a Kode Dot whose C5 never comes up
kode-emu run --no-internet <project>   # a network with no way out but DNS
kode-emu run --sd my-card.img <project> # another microSD (made if it does not exist)
kode-emu run --no-sd <project>         # the slot empty at start
```

Without `--exit-on-crash` a crash is printed and the page offers a restart.

**The window.** `kode-emu run` opens the Kode Dot in a window of its own:
Chrome or Edge (or another Chromium) in app mode, with a profile kept in
the cache, so its sound plays and the microphone opens without a click or a
prompt. Closing the window stops the emulator. `$KODE_EMU_BROWSER` names
another browser; with none found, the page opens as a tab of the default
browser, where the first click on the device starts the sound.

The window shows only the Kode Dot. Click the glass to touch it (drag
works), click the buttons or use the keys - <kbd>T</kbd> top,
<kbd>B</kbd> bottom, the arrows for the D-pad. **Settings** slides out the
rest: power and reset, the battery and the USB cable, the microSD, motion,
the computer on the USB cable, installing an app and the console.
"Speed" at its top is the emulated clock against your computer's: 1.00× is
a board's own pace, less is an emulator that cannot keep up.
"Computer's microphone" sends your computer's microphone to the Kode Dot's; it is on
unless you turn it off, and the page remembers that. Off, the Kode Dot hears
only its own speaker through the case and its ADC's floor, as on a quiet
desk. The console takes the device's commands (`help`, `info`, `bat_info`,
…) and the terminal running `kode-emu` is the console too.

`http://127.0.0.1:PORT/?embed=1` is the same page made to live inside
another page's `<iframe>`: the device takes the room the frame gives it and
the side panel shrinks to a row (More / Reset / Power on; the battery, the
card, the console and the rest are behind More). While someone presses,
touches or types in it, it posts `{kodeEmu: "activity"}` to its parent, at
most every 10 s, so that a page that started the emulator can stop it when
nobody has used it for a while.

## WiFi and the network

The Kode Dot's radio is its ESP32-C5, and kode-emu runs one: a second
esp-emu with Kode's C5 firmware, kode_slave_c5 at the release kode-emu pins
(built from source the first time, into kode-emu's cache: esp-emu needs its
ELF). The P4 reaches it over the SDIO link as on the board, through
esp-hosted, so everything above is the board's own: AO_Radio brings the link
up, kdrv_wifi scans and joins, the vault keeps the networks on the C5, BLE
advertises through NimBLE on the P4 and the C5's controller.

The C5 sees one network, esp-emu's soft AP: **`kode-emu`**, open (no
password), on channel 1. The C5's vault starts blank, as a new board's
does, so the first time the radio comes up with no network kode-emu joins
it for you, typing `wifi_join ssid="kode-emu"` at the console, and the C5
saves it in its vault like any other. An app built without the console
cannot be joined that way: join it from a kodeOS with `--save-state`, whose
C5 keeps the network for the runs after. Behind it is esp-emu's user-mode network: DHCP gives
192.168.4.2, the gateway 192.168.4.1 is the Mac, and the Kode Dot's sockets
reach the Mac and the internet. Inbound, only the ports `--forward` opens:
`--forward 25565` makes `127.0.0.1:25565` on the Mac reach the Kode Dot's
25565, `--forward 8080:80` the Kode Dot's 80; repeatable.

`--no-wifi` is the board whose C5 never comes up: no C5 runs, the P4's SDIO
link finds no card, and the radio fails as it does on the board.
`--no-internet` keeps the network but lets nothing out except DNS.
`--save-state` keeps the C5's flash too (its vault: the networks it joined),
in `~/Library/Caches/kode-emu/c5/flash.bin`; without it every run starts
with a C5 that has joined nothing. The C5's own console goes to
`~/Library/Caches/kode-emu/c5.log`. `$KODE_EMU_C5` names a folder with
another C5 image (`merged-binary.bin` and `kode_c5.elf`).

What the C5 does not have in esp-emu: its 32 kHz crystal (it says so at
boot and runs on its internal clock) and the Kode cloud's identity (a C5
that was never provisioned: "no identity in the C5").

## The phone (Bluetooth)

The Kode Dot's Bluetooth controller is its C5's, and esp-emu hands the C5's
HCI to an outside controller (`--ble-hci`). kode-emu's is Google Bumble's
virtual controller, in a Python process of its own, with a second controller
and a host on the same virtual link that are a phone. The window's **Phone
(Bluetooth)** is that phone: **Scan** lists what advertises, **Connect**
reads its GATT database (and its name, from GAP: Bumble's link carries no
scan responses), and each characteristic has **Read**, **Write** and
**Notify**.

The Kode Dot's own services are a paired phone's, as on the board. To pair,
open kodeOS's time to pair (Settings, or `ble_pair` at the console), connect
the phone and **Pair**: the Kode Dot shows six digits on its screen, and the
phone asks for them. Typed in, it pairs (LE Secure Connections, MITM, a
bond), and kodeOS's BLE console, for one, answers it. The phone keeps its
bond for as long as kode-emu runs.

Bumble is installed the first time a Kode Dot with its C5 runs, from PyPI,
into a venv in kode-emu's tools folder (`bumble/`), with the Python ESP-IDF
brings; its log is `bumble/phone.log`. Without it the C5 keeps esp-emu's own
controller: it advertises, and nothing connects.

## The infrared

The Kode Dot's infrared is its C5's: the C5's own firmware drives the
emitters on its IO24 with RMT (a 38 kHz carrier) and reads a TSOP75338 on
its IO23. kode-emu is what is in front of it, over the C5's own
`--cosim-tcp`:

- **What an app sends** (`ir_send addr=4 cmd=8` at kodeOS's console, or
  an app's `kode_ir_send`) comes back as IO24's edges. kode-emu turns the
  carrier back into marks and spaces, reads a NEC frame out of them as
  kode-sdk's `knec.c` writes one, and says it on the console
  (`[kode-emu] IR out: NEC addr=0x0004 cmd=0x0008`) and in the window's
  **Infrared** card. A frame that is not NEC is said as its marks.
- **A remote pointed at the Kode Dot**: the card's **Send** plays a NEC
  frame into IO23, as the TSOP gives it (low through each mark). An app
  that listens (`kode_ir_receive()`, the IR remote app) hears it: kode-sdk's
  `ir_remote` example learns the key with TOP and sends it back with BOT.
  The console's `ir_rx` only reports what the receiver hears while it is
  armed, and it does not arm it itself: an app's listen does.

The clock is set as on a board: from the network, once kodeOS is on one.
With no network (`--no-internet`, a review's), the clock stays unset and
kodeOS asks for the time, as a new board would.

## A 125 kHz card

The Kode Dot's 125 kHz front end drives its carrier out of GPIO47 (an LEDC
PWM) and reads the demodulated envelope on GPIO54, ADC2, at 80 kSPS.
kode-emu hears the carrier as the PWM's state and, while it is on and a card
is held to the antenna, plays that card's envelope into the ADC: an EM4100
tag loading the field in Manchester at RF/64, a 64-bit frame (nine ones, ten
rows of four ID bits with their parity, four column parities, a zero) every
32.8 ms, kept some 200 ms ahead of the chip's clock. kode-sdk's own decoder
reads it, as it does a card on the board.

The window's **125 kHz card** holds one: type its 10-hex-digit ID and
**Hold**, **Take away** to remove it. kode-sdk's `rfid_read` example reads it
with TOP. Writing a T5577 and playing an ID as a tag are not modelled.

## An NFC tag

The Kode Dot's NFC reader is an ST25R3916B on SPI, which kode-sdk drives
through ST's RFAL. kode-emu is that chip, as far as RFAL goes to read a tag:
its identity, oscillator, regulators and field, the interrupt registers and
the IRQ line, the FIFO, and the transmit commands. The chip select is a GPIO
the driver drives by hand, so kode-emu watches it for where each access
begins and ends. A transmission reaches an ISO 14443-3A Type 2 tag (an
NTAG-like one): REQA and WUPA, anticollision and select at one or two
cascade levels, HLTA, and READ of its pages, with an NDEF text record in
them.

The window's **NFC tag** holds one: a UID of 4 or 7 bytes in hex, a text if
you want one, and **Hold**; **Take away** removes it. kode-sdk's `nfc_read`
reads the UID with TOP and the text with BOT. Other tag types (Mifare
Classic, Type 4), writing, and the reader emulating a card are not
modelled.

## The expansion header (J3)

J3 is fourteen positions, EXP1 to EXP14, each a P4 GPIO (EXP1 is GPIO8 …
EXP7 GPIO14, then EXP8 GPIO21, EXP9 GPIO19, EXP10 GPIO20, EXP11 GPIO17,
EXP12 GPIO18, EXP13 GPIO15, EXP14 GPIO16, as kode-sdk's `kbsp_pins.h` has
them). An app puts its I2C, SPI, UART, PWM or plain I/O on whichever it
likes; EXP8 to EXP12 and EXP14 also reach the ADC.

What goes on them are Espressif's own virtual parts: the `.wasm` modules
esp-emu runs inside itself (its `--cosim-board`), the same ones its browser
build runs. kode-emu fetches them once, from the examples kit of the esp-emu
release it runs, checked against the release's `SHA256SUMS`, into its tools
folder. The window's **Expansion header (J3)** card plugs one in: pick the
part, a position for each of its pins, and **Plug in**. Those it has:

| Part | Pins | From the window |
|---|---|---|
| Push button | A | Press (held) |
| Potentiometer | W (analog) | its position |
| NTC thermistor | OUT (analog) | the temperature |
| SHT31 temperature and humidity (I2C, 0x44) | SCL, SDA | both |
| SSD1306 OLED 128×64 (I2C, 0x3C) | SCL, SDA | what it shows, drawn on the card |
| TMP123 thermometer (SPI) | CS, SCK, SO | the temperature |
| MH-Z19B CO₂ (UART) | TX, RX | more or less CO₂ |
| KY-040 rotary encoder | CLK, DT, SW | a step either way, the press |
| SG90 servo | SIG | what it is driven to |
| DHT22 temperature and humidity | DATA | both |
| WS2812 LED strip | DIN | its LEDs' colours |

Two I2C parts may share a bus: the same SCL and SDA positions. An analog pin
goes only where the ADC reaches. Each part's state shows under it as it
changes, and its controls reach it as `part NAME input ...` on esp-emu's
control port. esp-emu places its parts when it starts and takes none in or
out while it runs, so a Kode Dot that is on restarts as a part is plugged
in or out, as one would plug a sensor in with the board off. A serial part
reaches UART0 and UART1, the two esp-emu models; kodeOS's console is on the
USB, so both are free.

kode-sdk's `expansion_io` takes EXP6 for a contact and EXP8 for a knob: a
push button and a potentiometer there are what it reads.

## The microSD

The slot holds a card: a card image on the Mac, by default
`~/Library/Caches/kode-emu/sd/card.img` (1 GB, made on the first run as a
Mac formats a card - MBR, one FAT32 volume called KODEDOT; sparse, so it
takes a few MB). `--sd my-card.img` uses another, making it if it is not
there; `--no-sd` starts with the slot empty.
A card image is in one emulator at a time: a second `kode-emu run` on the
same image stops and says so (give it `--sd OTHER.img`).

The card is esp-emu's: its SDMMC host has the image in slot 0, the Kode
Dot's slot, and the firmware's own driver mounts it, 4-bit at 40 MHz, as
on the board - khal_sdmmc, FATFS, kdrv_sd, AO_Storage. esp-emu takes no
card in or out while it runs, so the page's **SD card in** restarts the
Kode Dot with the slot as it now is, as one would with the card pulled under
it.

To look at the card from the Mac, with the emulator stopped:
`diskutil image attach --readOnly ~/Library/Caches/kode-emu/sd/card.img`
(and `diskutil eject` it afterwards). Not while it runs: two writers on one
FAT break it. Files kodeOS writes before its clock is set are dated 1980.

## Board images

Every binary is a board binary: `kode-emu build`'s, a KodeOS release, an
app from apps.kode.diy. `kode-emu run --firmware
MERGED.bin` boots one (`--elf` is optional). A KodeOS factory pack is six
files at their offsets; merge them into one image first, as `flash.sh` would
write them:

```bash
python -m esptool --chip esp32p4 merge-bin --pad-to-size 32MB -o kodeos.bin \
  0x2000 bootloader.bin 0x8000 partition-table.bin 0x1B000 ota_data_initial.bin \
  0x20000 kodeos.bin 0xC40000 apps.bin 0x1800000 storage.bin
kode-emu run --firmware kodeos.bin
```

Its console is its USB-Serial/JTAG through esp-emu's stdin and stdout. esp-emu
drops what does not fit in the USB-Serial/JTAG's 64-byte receive FIFO
([esp-emulator#86](https://github.com/espressif/esp-emulator/issues/86)), so
kode-emu hands the console's input on 64 bytes at a time, 2 ms of the Kode
Dot's own time apart: some 14 KB a second, so a `kcli.py file-put` of a
megabyte takes over a minute. Installs go through the mailbox, which does
not use the console.

With the computer plugged in on the page ("Computer (USB)"), kodeOS's dock
console is a serial port on it, as on a computer at the charging base, and
the console's input goes through that port instead: the terminal's, the
page's and the serial port's for kcli.py. USB has flow control, so nothing
is lost and it is some three times as fast (a 40 KB `file_put` in under a
second). The output still comes from the USB-Serial/JTAG. An app that uses
the USB for something else (a keyboard, a disk) has no serial port there,
and the console goes back to the USB-Serial/JTAG.

## Installing apps

With kodeOS running in one terminal, from another:

```
kode-emu run ~/Documents/git/KodeOS                              # terminal 1
kode-emu install --sdk ~/Documents/git/kode-sdk ~/Documents/git/kode-sdk/examples/display_lvgl   # terminal 2
```

`install` builds the app, finds the running emulator (`kode-emu run` leaves
a note in the cache while it runs) and puts the app in kodeOS's mailbox, as
an Arduino upload does on the board: the emulator reads the partition table
at 0x8000 of the flash esp-emu is running, writes the app into app_pending
through esp-emu's control port (`write-region`) and resets the chip; kodeOS
adopts the app as it boots ("adopted from the mailbox") and runs it. With no
emulator running it says so before building. `install` also takes an app
image already built (a `.bin`) instead of a project. An image may take all
of app_pending but its last 4 KB, kodeOS's intent flag (kode-sdk's
`KBSP_MAILBOX_IMAGE_MAX`, 0x5FF000).

`kode-emu run <app>` boots an app on its own, from the factory slot; an app
bigger than that slot is refused at build time - run kodeOS and `install` it
instead, as on the board.

### With kcli.py

The emulator's console is also a serial port, standing where the board's
USB-Serial/JTAG would; `kode-emu run` prints it:

```
kode-emu: its console is the serial port /dev/ttys003  (kcli.py -p /dev/ttys003 ...)
```

So KodeOS's `tools/kcli.py` works on it as on the board, payloads
included - `app-install`, `file-put`, `cmd`, `screenshot`. `kode-emu build`
says which image to install:

```
kode-emu build --sdk <kode-sdk> <app>          # prints .../out/<app>.bin
kcli.py -p /dev/ttys003 app-install .../out/<app>.bin
```

With no SD card in the emulator, kcli installs into the apps region and
kodeOS reboots into the app. kcli needs pyserial (any ESP-IDF Python has
it).

Going home from an app is a reset, as on the board: the page's **Reset**,
or BOT + PAD_LEFT held about a second (B and ← together on the keyboard),
the board's reset circuit. A reset boots kodeOS, the app still installed.

Power works as on the board: unplug USB on the page, then `sleep`, and the
Kode Dot switches itself off (the BQ25896's BATFET opens); the bottom button
(its QON) or the page's button switches it on again - a cold boot.

## Reviewing apps: kode-emu review

For apps.kode.diy: an app put through a scenario in a Kode Dot of its own,
headless, with a verdict. It boots kodeOS from a fresh flash, installs the
app as a person would, plays the scenario and resets to check kodeOS comes
back, as a person leaves an app.

```
kode-emu review <app>.bin [scenario.json] --out review/ --kodeos <kodeOS>
```

`--kodeos` (or `$KODE_EMU_KODEOS`) is kodeOS built - a folder with
`merged-binary.bin` and `kodeos.elf` - or a KodeOS checkout to build. The
app is what `kode-emu build` prints (`.../out/<app>.bin`), an app from the
store, or its project. The scenario, every key
optional:

```json
{
  "timeout_s": 300, "settle_s": 5, "network": "none", "wifi": true, "sd": true,
  "home_reset": true, "forbid": ["E \\(\\d+\\) mytag"],
  "steps": [
    {"expect_console": "LVGL running", "timeout_s": 30},
    {"button": "top", "hold_ms": 150},
    {"tap": [205, 250]},
    {"console": "some command"},
    {"wait": 2},
    {"screenshot": "after_top"}
  ]
}
```

Buttons are `top`, `bottom`, `left`, `right`, `up`, `down` (the pad); taps
are on the 410×502 screen. Out come `verdict.json` - `ok`, and each check
with its detail: `kodeos_boots`, `installs`, `app_starts`, each
`expect_console`, `home_by_reset`, `no_crash` (a panic, a watchdog, an abort,
a failed assert), each `forbid` - `console.log` and the screenshots
(`kodeos.png`, `app.png`, the scenario's, `home.png`, `failed.png`). The exit
code is 0 when it passed, 1 when a check failed, 2 when it could not run (not
an app image, a scenario it does not understand, an out folder
it cannot write). A SIGTERM, SIGINT or SIGHUP stops the emulator, takes the
review's temporary files (its flash and card) away and exits 128 + the
signal, with no verdict.

Every time is a number from 0 to 86400 seconds (a day); `hold_ms` is from 0
to 60000. A screenshot's name is a plain file name (up to 100 characters,
no `/`, `\` or `..`): it becomes `<name>.png` in the out folder. Button holds
and taps are timed on the firmware's clock - the emulated time the chips
hear from esp-emu - so a slow Mac does not make them shorter for the app.

`forbid` and `expect_console` patterns are searched for in each console
line, as Python's `re.search` does, with
[fancy-regex](https://docs.rs/fancy-regex): lookarounds (`(?<=temp=)\d+`),
backreferences (`(\w+) \1`, `(?P<w>\w+)-(?P=w)`), and a `{` that starts no
`{m}`, `{m,}`, `{,n}` or `{m,n}` is a `{` (`{"ok":true}` finds that JSON).
Where it is not Python's: inside a class, `[[`, `&&` and `~~` are Rust's
nested classes and set operations (write `\[`, `\&`, `\~`); `\Z` is also
before a final newline; `{2,1}` is accepted and finds nothing.

## Motion: the IMU and the magnetometer

The page's "Motion (IMU and compass)" card poses the board with three
sliders (pitch, roll, heading clockwise from north), a magnet at a distance
from its back, and a shake of 1.2 s. The page works out what the chips would
measure in the board's own axes (1 g on z flat and face up; the Earth's field
at Madrid, 25 uT north and 38 uT down) and sends it as one `MOTION` frame
(0x8D: accelerometer in mg, gyroscope in mdps, magnetometer in mG, three each,
and the temperature in tenths of a degree). The QMI8658A and the QMC5883P
(`kodedot-chips`) turn that into register reads in the full scale, output rate
and mode the driver set, with the 16-bit saturation and the magnetometer's
overflow flag; the FIFO and the IMU's tap, motion and wake events are not
modelled. A board that reboots is told the pose again.

kode-app-compass (after the sweep of its calibration), kode-app-level and
kode-app-metal_detector run on it. `tests/test_page.mjs` checks the page's
maths against the compass's own formula.

## The USB cable

The USB-C port is the P4's full-speed USB-OTG, modelled by esp-emu since
1.3.0. The firmware's own TinyUSB runs on it, unchanged, in every binary: a
`kode-emu build`, kodeOS's release, an app from the store (SD
Reader, BadUSB, Air Mouse, Webcam). kode-emu is the computer on the other
end of the cable (`crates/kode-emu/src/usbhost.rs`): it claims the port on
esp-emu's co-simulation (`--usb-host cosim`, so esp-emu's own host stays
off it) and runs its transfers there (`usblink.rs`).

On the page, **Computer (USB)** plugs the cable (which also powers the
board) and pulls it out, with or without ejecting first. The computer
enumerates what answers: its descriptors, `SET_ADDRESS`,
`SET_CONFIGURATION`. Then:

- a **mass-storage** device (bulk-only transport, SCSI) is mounted as a
  computer does: capacity, write protect, the FAT volume (MBR or not) over
  `READ(10)`/`WRITE(10)`. The page lists its files, copies a file in
  (up to 700 KB, or 1 MB of random bytes to measure the speed), reads one
  back with its CRC, and ejects (`START STOP UNIT`). It shows the MB/s and
  what the computer is doing, command by command;
- a **keyboard** or a **mouse** has its reports decoded from its HID
  report descriptor: the text a computer would type, on a Spanish or a US
  layout, and the pointer's moves, buttons and wheel;
- a **CDC-ACM** serial port (kodeOS's own dock console) is opened as a
  terminal opens one - its line coding, then DTR and RTS up - and the
  console's input goes through it from then on (see the console, above).

A restart of the Kode Dot finds the cable where it was and is enumerated
again. Limits: transfers cross whole, with no bus timing (speeds are the
emulator's, not the bus's); no isochronous endpoints yet (so the Webcam's
video is not shown); and pulling the cable out is the computer's side only,
since esp-emu does not model VBUS on the port: the firmware sees the host
stop talking, not the cable go.

## What is simulated, and what is not

| Part | State |
|---|---|
| ESP32-P4, PSRAM 32 MB, flash 32 MB | esp-emu |
| Panel 410×502 (MIPI-DSI), brightness, on/off | ✓ esp-emu's DSI host, the firmware's own `esp_lcd` |
| Touch (CST820 via the expander's P6) | ✓ |
| Six buttons (GPIO35 + TCA6408A) | ✓ |
| RGB LED (KTD2026) | ✓ |
| Haptic (AW86233, RTP) | ✓ shake on the page |
| Speaker / microphone (ES8311) | ✓ through the Mac, on esp-emu's I2S; your computer's microphone with "Computer's microphone" |
| Charger + gauge, ship mode | ✓ slider and USB switch |
| Storage (FAT on flash) | ✓ within one run |
| microSD | ✓ esp-emu's SDMMC, a card image on the Mac kept across runs; "SD card in" on the page restarts with the slot changed |
| ESP32-C5: WiFi, scans and joins, the vault | ✓ Kode's C5 firmware in a second esp-emu, over ESP-Hosted; one open network, `kode-emu`, joined for you the first time; `--forward` for inbound ports |
| ESP32-C5: BLE | ✓ a phone in the window (below) |
| The C5's infrared | ✓ what an app sends is decoded, and a remote's keys reach the receiver (below) |
| The C5's 32 kHz crystal | ✗ |
| JPEG and PPA | ~ esp-emu's (not decoding to YUV); not yet tried by kode-emu's tests |
| Light sleep | ✗ not in esp-emu 1.3.0 |
| IMU (QMI8658A), magnetometer (QMC5883P) | ✓ the page poses the board (pitch, roll, heading), shakes it and brings a magnet near; the chips answer in the scales the driver asked for (below) |
| 125 kHz RFID | ✓ an EM4100 card held to the antenna (below) |
| NFC | ✓ a Type 2 tag held to the reader (below) |
| Console (USB-Serial/JTAG) | ✓ the terminal, the page and a serial port for kcli.py |
| Wall clock (the P4's RTC) | ✓ set from the network, as on a board |
| USB-OTG (dock port) | ✓ a device on a cable to a simulated computer: an app's TinyUSB runs as is, the page's "Computer (USB)" mounts its disk or reads its keyboard (below) |
| Expansion header J3 | ✓ Espressif's virtual parts on the positions the page picks (below); a serial part reaches UART0 and UART1 only |

With `kode-emu run`, flash does not persist between runs or power cycles:
each start is from the freshly built image, so an installed app lasts until
the next power-off. `--save-state` keeps it: `run <project> --save-state`
boots a `flash.bin` kept beside the build in the cache, made from the build
when there is none or the build changed, and esp-emu writes it back;
`run --firmware X --save-state` writes back into X.

## Adding a chip

A chip is a file in `crates/kodedot-chips/src/`: a `Chip` with its
address and `reset`/`read`/`write`, pure logic with no I/O, tested on the
Mac (`crates/kodedot-chips/tests/models.rs`). Make it answer what the
kode-sdk driver reads and add it to the `Board`; if the page has to see or
drive it, give it an `Event` and a frame type in `crates/kode-emu/src/proto.rs`.

## Tests

```
python3 -m venv .venv && .venv/bin/pip install -r tests/requirements.txt   # once
tools/host_tests.sh                    # Rust, and the binary against a fake esp-emu (fast)
.venv/bin/pytest -m emu tests          # boots examples and kodeOS in esp-emu through kode-emu (minutes)
```

The emu suite clones kode-sdk and KodeOS (kodediy/KodeOS, its default
branch) into `.cache/` over HTTPS and brings both to their newest at every
run; `KODE_SDK` and `KODEOS` point at checkouts to test as they are.
