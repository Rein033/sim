"""A stand-in for esp-emu running a Kode Dot's board binary: the same flags, a console.

Its console is the USB-Serial/JTAG's, esp-emu's stdin and stdout: bytes on
stdin are taken as they come. "crash" dies like a panic, "spam N" prints N
long lines, "reboot" boots again as a panic's reboot does, "poweroff" asks
the charger to cut the battery (BQ25896 BATFET_DIS, which powers the board
off only with no USB in), "flood N" sends N whole screens over DSI, "count N"
takes the next N raw bytes and reports their CRC, "ping" answers as
KodeOS does, "key MODS KEY" (decimal) sends a keyboard report,
"mouse B X Y W" a mouse's, anything else is echoed ("echo: LINE").
The USB port has a keyboard on it, over the co-simulation's USB host (esp-emu 1.3.0):
once a consumer claims the port it is attached, and it answers the host's transfers as a
boot keyboard's TinyUSB would.
Like kodeOS, every boot prints its "Project name:" (kodeos); a boot that
adopts an app from the mailbox runs it ("Project name: app", or
$FAKE_APP_NAME), whose console echoes; BOT held 0.6 s in the app goes home
to kodeos, as the SDK's CONFIG_KODEOS_HOME_HOLD does, and a reset too.
--cosim-tcp takes the board's chips as esp-emu does: it answers a
Register with a RegisterAck (esp32p4, accepted), prints each pin driven as
"gpio PIN LEVEL", and when the expander's INT (GPIO 6) goes low it reads
the expander's input register over I2C, as kodeOS does, to see BOT. The
console command "i2c ADDR REG N" (hex) reads a chip and prints
"i2c ADDR REG: HEX" or "i2c ADDR REG: nack"; "i2cw ADDR REG BYTE..." (hex)
writes one and prints "i2cw ADDR REG: ok" or "... nack". The chips' I2S
claim prints "fake: i2s dout D din I"; "play N" sends them the transmit
format (48 kHz, 2 slots, 16 bits) and N frames of 1000 left, -1 right;
"rxformat RATE CH BITS" sends the receive format and from then a heartbeat
every 10 ms; "i2sstat" prints "i2s_in frames F peak P", what the chips fed
the receiver and its left slot's loudest sample. Every boot with the chips
attached tells them of the reset (ChipReset), and paints the panel over DSI:
its format, sleep out and display on, and a white 2x2 square at (0,0).
--control-tcp answers "ping" and "reset" with "ok"; a reset prints
"fake: reset" and boots kodeOS again, as the board does. Its
"read-region OFFSET LENGTH FILE" reads the flash's partition table (the
--firmware file's, or kode-sdk's with app_pending at 0x1A00000; none with
$FAKE_NO_MAILBOX) and "write-region OFFSET FILE" writes the flash, printed
as "fake: write-region OFFSET LEN"; anything else is "err: ...", as are
write-region with $FAKE_WRITE_REGION_ERR and reset with $FAKE_RESET_ERR;
write-region takes $FAKE_WRITE_REGION_SLOW seconds. Like
kodeOS, a boot that finds an app image in app_pending adopts it ("... adopted
from the mailbox") and boots it.
With --chip esp32c5 it is the C5 instead: it listens on the socket its
--hosted bridge:slave:PATH names (as esp-emu's slave does, for the P4 to
connect to), prints "fake c5: up" and waits to be stopped; its launches
are lines in $FAKE_LAUNCH_LOG.c5.
Each launch appends a line to $FAKE_LAUNCH_LOG. It exits once the chips'
client has gone, unless $FAKE_OUTLIVE_UART (then it runs on, as esp-emu
does, until it is stopped).
"""

import asyncio
import os
import struct
import sys
import zlib
from pathlib import Path

import kd


async def c5(args) -> int:
    """The C5's esp-emu: its SDIO socket open, nothing on it."""
    path = args[args.index("--hosted") + 1].removeprefix("bridge:slave:")
    server = await asyncio.start_unix_server(lambda r, w: None, path)
    print("fake c5: up", flush=True)
    async with server:
        await asyncio.sleep(3600)
    return 0


async def main() -> int:
    args = sys.argv[1:]
    c5_too = args[args.index("--chip") + 1] == "esp32c5"
    if os.environ.get("FAKE_LAUNCH_LOG"):
        with open(os.environ["FAKE_LAUNCH_LOG"] + (".c5" if c5_too else ""), "a") as f:
            f.write(" ".join(args) + "\n")
    if c5_too:
        return await c5(args)
    await asyncio.sleep(float(os.environ.get("FAKE_SLOW_START", "0")))   # a slow boot

    mode = ["kodeos"]
    app_name = os.environ.get("FAKE_APP_NAME", "app")

    # The flash, as far as the mailbox goes: the partition table at 0x8000
    # (the --firmware file's, when it has one; else kode-sdk's, its
    # app_pending at 0x1A00000, or none with FAKE_NO_MAILBOX) and what
    # write-region has put in it since.
    firmware = args[args.index("--firmware") + 1] if "--firmware" in args else ""
    table = b""
    if os.path.exists(firmware) and os.path.getsize(firmware) >= 0x8000 + 0xC00:
        with open(firmware, "rb") as f:
            f.seek(0x8000)
            table = f.read(0xC00)
    if not table.startswith(b"\xaa\x50"):
        parts = [(b"nvs", 1, 0x02, 0xB000, 0x10000), (b"factory", 0, 0x00, 0x20000, 0x400000)]
        if not os.environ.get("FAKE_NO_MAILBOX"):
            parts.append((b"app_pending", 1, 0x41, 0x1A00000, 0x600000))
        table = b"".join(struct.pack("<2sBBII16sI", b"\xaa\x50", t, st, off, size, name, 0)
                         for name, t, st, off, size in parts).ljust(0xC00, b"\xff")
    written: dict[int, bytes] = {}

    def flash(at: int, n: int) -> bytes:
        out = bytearray(b"\xff" * n)
        for off, data in [(0x8000, table), *written.items()]:
            lo, hi = max(at, off), min(at + n, off + len(data))
            if lo < hi:
                out[lo - at:hi - at] = data[lo - off:hi - off]
        return bytes(out)

    def mailbox() -> int | None:
        for at in range(0, len(table) - 31, 32):
            magic, _t, _st, off, _size, name = struct.unpack_from("<2sBBII16s", table, at)
            if magic != b"\xaa\x50":
                break
            if name.rstrip(b"\x00") == b"app_pending":
                return off
        return None

    async def boot():
        # kodeOS, as it boots, adopts an app it finds in the mailbox.
        box = mailbox()
        if mode[0] == "kodeos" and box is not None and written.get(box, b"")[:1] == b"\xe9":
            del written[box]
            print(f"I (629) app_init: Project name:     {mode[0]}", flush=True)
            print(f"!N 4431 kaos.appmgr dev app '{app_name}' v1 adopted from the mailbox", flush=True)
            mode[0] = app_name
        print(f"I (629) app_init: Project name:     {mode[0]}", flush=True)
        if chips["writer"] is None:
            return
        to_chips(ld(9, b""))                                   # ChipReset
        paint()
        await chips["writer"].drain()

    if "--control-tcp" in args:
        chost, cport = args[args.index("--control-tcp") + 1].rsplit(":", 1)

        async def on_control(creader, cwriter):
            while line := await creader.readline():
                cmd, *rest = line.decode().split()
                answer = "ok"
                if cmd == "read-region":                 # OFFSET LENGTH FILE
                    with open(rest[2], "wb") as f:
                        f.write(flash(int(rest[0], 0), int(rest[1], 0)))
                elif cmd == "write-region" and os.environ.get("FAKE_WRITE_REGION_ERR"):
                    answer = "err: write-region: the flash would not take it"
                elif cmd == "reset" and os.environ.get("FAKE_RESET_ERR"):
                    answer = "err: reset: not now"
                elif cmd == "write-region":              # OFFSET FILE
                    await asyncio.sleep(float(os.environ.get("FAKE_WRITE_REGION_SLOW", "0")))
                    with open(rest[1], "rb") as f:
                        data = f.read()
                    written[int(rest[0], 0)] = data
                    print(f"fake: write-region 0x{int(rest[0], 0):x} {len(data)}", flush=True)
                elif cmd not in ("ping", "reset"):
                    answer = f"err: unknown command {cmd}"
                cwriter.write(f"{answer}\n".encode())
                await cwriter.drain()
                if cmd == "reset" and answer == "ok":
                    print("fake: reset", flush=True)
                    mode[0] = "kodeos"                     # a reset boots kodeOS, as on the board
                    await boot()

        await asyncio.start_server(on_control, chost, int(cport))

    console: asyncio.Queue = asyncio.Queue()

    bot_down = [None]
    loop = asyncio.get_running_loop()

    async def go(to):
        mode[0] = to
        await boot()

    # ---- --cosim-tcp: the board's chips, beside the chip -------------------
    chips = {"writer": None, "next": 1, "waiting": {}}
    # The USB-C port's device, over the host's co-simulation (esp-emu 1.3.0):
    # the IN transfers waiting on each endpoint, and reports not yet asked for.
    usb = {"port": None, "reads": {}, "reports": {}}
    t0 = loop.time()
    i2s = {"rx": None, "frames": 0, "peak": 0}

    def sim_ns():
        return int((loop.time() - t0) * 1e9)

    def vint(n):
        out = b""
        while n > 0x7F:
            out += bytes([(n & 0x7F) | 0x80])
            n >>= 7
        return out + bytes([n])

    def vf(num, v):
        return vint(num << 3) + vint(int(v))

    def ld(num, inner):
        return vint((num << 3) | 2) + vint(len(inner)) + inner

    def fields(buf):
        return dict(repeated_all(buf))

    def repeated(buf, num):
        return [v for n, v in repeated_all(buf) if n == num]

    def repeated_all(buf):
        out, i = [], 0
        while i < len(buf):
            tag = 0
            shift = 0
            while True:
                b = buf[i]; i += 1
                tag |= (b & 0x7F) << shift; shift += 7
                if not b & 0x80:
                    break
            num, wire = tag >> 3, tag & 7
            if wire == 0:
                v = 0; shift = 0
                while True:
                    b = buf[i]; i += 1
                    v |= (b & 0x7F) << shift; shift += 7
                    if not b & 0x80:
                        break
            else:
                n = 0; shift = 0
                while True:
                    b = buf[i]; i += 1
                    n |= (b & 0x7F) << shift; shift += 7
                    if not b & 0x80:
                        break
                v, i = buf[i:i + n], i + n
            out.append((num, v))
        return out

    def paint():
        """The panel over DSI: its format (410x502 RGB565), sleep out, display
        on, and two rows whose first two pixels are white."""
        to_chips(ld(36, ld(2, vf(1, 1) + vf(2, 410) + vf(3, 502) + vf(4, 1))))
        for dcs in (0x11, 0x29):
            to_chips(ld(36, ld(1, vf(1, 0x05) + ld(2, bytes([dcs, 0])))))
        rows = bytearray(410 * 2 * 2)
        for y in range(2):
            rows[y * 820:y * 820 + 4] = b"\xff\xff\xff\xff"
        to_chips(ld(36, ld(3, vf(1, 1) + vf(2, 0) + vf(3, 2) + ld(4, bytes(rows)))))

    def flood_screen():
        """One whole screen over DSI."""
        to_chips(ld(36, ld(3, vf(1, 2) + vf(2, 0) + vf(3, 502) + ld(4, bytes(410 * 502 * 2)))))

    def to_chips(msg):
        topic = b"@tcp:1"
        frame = struct.pack("<H", len(topic)) + topic + msg
        chips["writer"].write(struct.pack("<I", len(frame)) + frame)

    async def i2c(addr, write, n):
        """One transaction on the board's bus, answered by the chips."""
        if chips["writer"] is None:
            return None
        cid = chips["next"]
        chips["next"] += 1
        done = loop.create_future()
        chips["waiting"][cid] = done
        t = vf(2, addr) + ld(3, bytes(write)) + vf(4, n)
        to_chips(vf(1, int(loop.time() * 1e9)) + ld(7, vf(1, cid) + ld(2, t)))
        await chips["writer"].drain()
        ack, data = await asyncio.wait_for(done, 5)
        return data if ack else None

    async def expander_int():
        data = await i2c(0x20, [0x00], 1)
        if data is None:
            return
        pressed = not data[0] & 0x01            # BOT, P0, active low
        if pressed and bot_down[0] is None:
            bot_down[0] = loop.time()
        elif not pressed and bot_down[0] is not None:
            held, bot_down[0] = loop.time() - bot_down[0], None
            if held >= 0.6 and mode[0] != "kodeos":
                await go("kodeos")

    async def on_chips(creader, cwriter):
        chips["writer"] = cwriter
        while True:
            head = await creader.readexactly(4) if True else b""
            msg = await creader.readexactly(struct.unpack("<I", head)[0])
            m = fields(msg)
            if 4 in m:                                    # Register
                print("fake: chips registered", flush=True)
                for c in repeated(m[4], 3):               # Register.claims
                    c = fields(c)
                    if 17 in c:                           # Claim.i2s
                        p = fields(c[17])
                        print(f"fake: i2s dout {p.get(3)} din {p.get(4)}", flush=True)
                    if 24 in c:                           # Claim.usb_host
                        usb["port"] = fields(c[24]).get(1, 0)
                        print(f"fake: usb host on port {usb['port']}", flush=True)
                ack = vf(1, 1) + ld(2, b"esp32p4") + vf(3, 55) + vf(5, 1)
                to_chips(ld(5, ack))
                if usb["port"] is not None:
                    # The keyboard's TinyUSB has its pull-up on from the boot.
                    # Not stamped, as the register's answer is not: the fake
                    # keeps no emulated clock a review would hold by.
                    to_chips(ld(43, vf(1, 1) + vf(2, 1)))   # UsbLink, full speed
                await cwriter.drain()
            elif 44 in m:                                 # UsbTransfer
                usb_transfer(fields(m[44]))
                await cwriter.drain()
            elif 6 in m:                                  # GpioDrive
                g = fields(m[6])
                pin, level = g.get(1, 0), g.get(2, 0)
                print(f"gpio {pin} {level}", flush=True)
                if pin == 6 and level == 0:
                    loop.create_task(expander_int())
            elif 31 in m:                                 # I2sIn
                pcm = bytes(fields(m[31]).get(1, b""))
                rate, ch, bits = i2s["rx"] or (48000, 2, 16)
                frame = ch * bits // 8
                for k in range(0, len(pcm) - frame + 1, frame):
                    v = int.from_bytes(pcm[k + frame // ch - 2:k + frame // ch], "little", signed=True)
                    i2s["peak"] = max(i2s["peak"], abs(v))
                    i2s["frames"] += 1
            elif 8 in m:                                  # BusReply
                r = fields(m[8])
                fut = chips["waiting"].pop(r.get(1, 0), None)
                if fut is not None and not fut.done():
                    fut.set_result((bool(r.get(2, 0)), bytes(r.get(3, b""))))

    gone = loop.create_future()

    async def serve_chips(creader, cwriter):
        try:
            await on_chips(creader, cwriter)
        except (asyncio.IncompleteReadError, ConnectionError):
            chips["writer"] = None
        if not gone.done():
            gone.set_result(None)

    if "--cosim-tcp" in args:
        khost, kport = args[args.index("--cosim-tcp") + 1].rsplit(":", 1)
        await asyncio.start_server(serve_chips, khost, int(kport))

    print("fake: up", flush=True)
    if os.environ.get("FAKE_CRASH_AFTER"):
        async def crash_later():
            await asyncio.sleep(float(os.environ["FAKE_CRASH_AFTER"]))
            print("Guru Meditation Error: Core 0 panic'ed", flush=True)
            os._exit(1)
        asyncio.create_task(crash_later())
    await boot()

    kbd_config = bytes([9, 2, 34, 0, 1, 1, 0, 0x80, 50, 9, 4, 0, 0, 1, 3, 1, 1, 0, 9, 0x21, 0x11, 1, 0, 1, 0x22, 63, 0,
                        7, 5, 0x81, 3, 8, 0, 10])
    kbd_device = bytes([18, 1, 0, 2, 0, 0, 0, 64, 0x6A, 0x30, 0x35, 0x12, 0, 1, 1, 2, 0, 1])

    usb_mode = os.environ.get("FAKE_USB_MODE")
    report_descriptors = {0: bytes([5, 1, 9, 6, 0xA1, 1, 0xC0])}
    report_sources = {"key": (0x81, None)}
    if usb_mode is not None:
        descriptors = Path(__file__).parent / "fixtures" / "hid"
        keyboard_report = bytes.fromhex((descriptors / "keyboard.hex").read_text())
        mouse_report = bytes.fromhex((descriptors / "mouse.hex").read_text())
        if usb_mode == "keyboard":
            hid_interfaces = [(0, 0x81, keyboard_report, {"key": None}, 1, 1)]
        elif usb_mode == "mouse":
            hid_interfaces = [(3, 0x85, mouse_report, {"mouse": None}, 0, 0)]
        elif usb_mode == "separate":
            hid_interfaces = [(7, 0x86, mouse_report, {"mouse": None}, 0, 0),
                              (4, 0x83, keyboard_report, {"key": None}, 0, 0)]
        elif usb_mode == "shared":
            report_ids = {"key": 37, "mouse": 193}
            report = bytes([0x85, report_ids["key"]]) + keyboard_report + bytes([0x85, report_ids["mouse"]]) + mouse_report
            hid_interfaces = [(6, 0x84, report, report_ids, 0, 0)]
        else:
            raise ValueError(f"unknown fake USB mode: {usb_mode}")
        config = bytearray([9, 2, 0, 0, len(hid_interfaces), 1, 0, 0x80, 50])
        report_descriptors = {}
        report_sources = {}
        for number, endpoint, report, ids, subclass, protocol in hid_interfaces:
            config.extend([9, 4, number, 0, 1, 3, subclass, protocol, 0])
            config.extend(bytes([9, 0x21, 0x11, 1, 0, 1, 0x22]) + len(report).to_bytes(2, "little"))
            config.extend([7, 5, endpoint, 3, 64, 0, 10])
            report_descriptors[number] = report
            for name, report_id in ids.items():
                report_sources[name] = endpoint, report_id
        config[2:4] = len(config).to_bytes(2, "little")
        kbd_config = bytes(config)

    def usb_result(ident, status, data=b"", sent=0):
        """UsbResult: 1 ok, 2 stall."""
        r = vf(1, ident) + vf(2, status) + (ld(3, data) if data else b"") + (vf(4, sent) if sent else b"")
        to_chips(ld(45, r))

    def usb_control(s):
        """What TinyUSB answers a host's control request with, for a keyboard:
        (status, data)."""
        kind, req, _, vtype, _, _, wl = s[0], s[1], s[2], s[3], s[4], s[5], int.from_bytes(s[6:8], "little")
        if (kind, req) == (0x80, 6):
            d = {1: kbd_device, 2: kbd_config,
                 3: bytes([2 + 2 * len("Fake"), 3]) + "Fake".encode("utf-16-le")}.get(vtype)
            return (2, b"") if d is None else (1, d[:wl])
        if kind == 0x81 and req == 6 and vtype == 0x22 and s[4] in report_descriptors:
            return 1, report_descriptors[s[4]][:wl]
        if kind in (0x00, 0x21):
            return 1, b""                                                          # a write's status
        return 2, b""

    def usb_transfer(t):
        ident, ep = t.get(1, 0), t.get(2, 0)
        if ep == 0:
            status, data = usb_control(bytes(t.get(3, b"")))
            usb_result(ident, status, data, len(t.get(4, b"")))
        elif ep & 0x80:
            queued = usb["reports"].get(ep)
            if queued:
                usb_result(ident, 1, queued.pop(0))
            else:
                usb["reads"].setdefault(ep, []).append(ident)
        else:
            usb_result(ident, 1, sent=len(t.get(4, b"")))

    def usb_in(ep, data):
        """A report the device queues on IN endpoint `ep`: to the host's
        read waiting there, or kept for its next one."""
        if chips["writer"] is None:
            return
        reads = usb["reads"].get(ep)
        if reads:
            usb_result(reads.pop(0), 1, data)
        else:
            usb["reports"].setdefault(ep, []).append(data)

    async def usb_serial_jtag():
        """esp-emu's stdin: the console's bytes, as they come."""
        while data := await asyncio.to_thread(sys.stdin.buffer.read1, 65536):
            console.put_nowait(data)

    async def until_the_chips_go():
        await gone
        console.put_nowait(None)

    asyncio.create_task(usb_serial_jtag())
    asyncio.create_task(until_the_chips_go())
    pending = b""
    counting = 0
    while (chunk := await console.get()) is not None:
        pending += chunk
        if counting:
            if len(pending) >= counting:
                data, pending = pending[:counting], pending[counting:]
                print(f"counted {len(data)} crc {zlib.crc32(data)}", flush=True)
                counting = 0
            continue
        while b"\n" in pending or b"\r" in pending:
            cut = min(i for i in (pending.find(b"\n"), pending.find(b"\r")) if i >= 0)
            line, pending = pending[:cut].decode(errors="replace").strip(), pending[cut + 1:]
            if not line:
                continue
            if line == "crash":
                print("Guru Meditation Error: Core 0 panic'ed", flush=True)
                os._exit(1)     # now: asyncio.run would wait for the thread reading stdin
            if line == "poweroff":                         # the BQ25896's BATFET_DIS
                loop.create_task(i2c(0x6B, [0x09, 0x20], 0))
            elif line.startswith("play ") and chips["writer"]:   # N frames to the speaker
                n = int(line.split()[1])
                to_chips(vf(1, sim_ns()) + ld(29, vf(2, 48000) + vf(3, 2) + vf(4, 16)))
                to_chips(vf(1, sim_ns()) + ld(30, ld(1, struct.pack("<hh", 1000, -1) * n)))
                await chips["writer"].drain()
            elif line.startswith("rxformat ") and chips["writer"]:   # RATE CH BITS: the receiver starts
                rate, ch, bits = (int(x) for x in line.split()[1:4])
                first = i2s["rx"] is None
                i2s["rx"] = (rate, ch, bits)
                to_chips(vf(1, sim_ns()) + ld(29, vf(1, 1) + vf(2, rate) + vf(3, ch) + vf(4, bits)))
                await chips["writer"].drain()

                async def heartbeat():
                    while chips["writer"] is not None:
                        to_chips(vf(1, sim_ns()) + ld(2, b""))
                        await chips["writer"].drain()
                        await asyncio.sleep(0.01)
                if first:
                    loop.create_task(heartbeat())
            elif line == "i2sstat":
                print(f"i2s_in frames {i2s['frames']} peak {i2s['peak']}", flush=True)
            elif line.startswith("spam "):                   # N console lines, as fast as they go
                for i in range(int(line.split()[1])):
                    print(f"spam {i} {'x' * 100}")
                print("spammed", flush=True)
            elif line.startswith("key "):                    # MODS KEY: a boot keyboard's report
                mods, key = (int(x) for x in line.split()[1:3])
                endpoint, report_id = report_sources["key"]
                prefix = b"" if report_id is None else bytes([report_id])
                usb_in(endpoint, prefix + bytes([mods, 0, key, 0, 0, 0, 0, 0]))
                if chips["writer"] is not None:
                    await chips["writer"].drain()
            elif line.startswith("mouse "):
                buttons, x, y, wheel = (int(x) for x in line.split()[1:5])
                endpoint, report_id = report_sources["mouse"]
                prefix = b"" if report_id is None else bytes([report_id])
                usb_in(endpoint, prefix + struct.pack("Bbbb", buttons, x, y, wheel))
                if chips["writer"] is not None:
                    await chips["writer"].drain()
            elif line == "reboot":                           # a panic's: nobody asked for it
                print("fake: reboot", flush=True)
                await boot()
            elif line.startswith("flood ") and chips["writer"]:
                for _ in range(int(line.split()[1])):
                    flood_screen()
                    await chips["writer"].drain()
                print("flooded", flush=True)
            elif line == "ping":
                print("kode> ping", flush=True)
                print(">|pong", flush=True)
                print(">ok", flush=True)
            elif line.startswith("i2cw "):                   # ADDR REG BYTE..., hex
                addr, reg, *data = (int(x, 16) for x in line.split()[1:])

                async def write_chip(addr=addr, reg=reg, data=data):
                    ok = await i2c(addr, [reg, *data], 0)
                    print(f"i2cw {addr:02x} {reg:02x}: {'ok' if ok is not None else 'nack'}", flush=True)
                loop.create_task(write_chip())
            elif line.startswith("i2c "):                    # ADDR REG N, hex
                addr, reg, n = (int(x, 16) for x in line.split()[1:4])

                async def read_chip(addr=addr, reg=reg, n=n):
                    data = await i2c(addr, [reg], n)
                    print(f"i2c {addr:02x} {reg:02x}: {data.hex() if data is not None else 'nack'}", flush=True)
                loop.create_task(read_chip())
            elif line.startswith("count "):
                counting = int(line.split()[1])
                print("counting", flush=True)
                break
            else:
                print(f"echo: {line}", flush=True)
    if os.environ.get("FAKE_OUTLIVE_UART"):
        await asyncio.sleep(3600)       # as esp-emu does: its client gone, it runs on
    sys.stdout.flush()
    os._exit(0)


if __name__ == "__main__":
    sys.exit(asyncio.run(main()))
