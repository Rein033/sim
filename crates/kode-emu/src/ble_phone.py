#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
#
# A phone for the Kode Dot's Bluetooth: Google Bumble's virtual controller,
# which the C5's esp-emu reaches over --ble-hci tcp, and a second controller
# and host on the same virtual link that act as the phone. kode-emu runs this
# with the Python of its own Bumble venv and talks to it in JSON lines:
#
#   stdin:  {"cmd": "scan", "on": true}           {"cmd": "connect", "address": "..."}
#           {"cmd": "disconnect"}                  {"cmd": "read", "handle": n}
#           {"cmd": "write", "handle": n, "data": "hex"}   {"cmd": "subscribe", "handle": n}
#           {"cmd": "pair"}                        {"cmd": "passkey", "value": 123456}
#   stdout: {"ev": "ready"}  {"ev": "adv", ...}  {"ev": "connected", ...}
#           {"ev": "disconnected", ...}  {"ev": "gatt", "services": [...]}
#           {"ev": "value", ...}  {"ev": "notify", ...}  {"ev": "passkey_request"}
#           {"ev": "paired"}  {"ev": "error", "what": "..."}
#
# The phone pairs as a phone does with a board that shows a code: it types
# the six digits (KeyboardOnly), with LE Secure Connections, MITM and a
# bond, which it keeps for as long as it runs and uses to encrypt the link
# when it connects again.
#
# The controller's two acknowledgements (LL privacy and RSSI) follow
# esp-emulator's tools/bumble_test.py (Apache-2.0, Espressif Systems).

import asyncio
import json
import sys

from bumble import hci
from bumble.controller import Controller
from bumble.core import UUID
from bumble.device import Device, Peer
from bumble.host import Host
from bumble.keys import MemoryKeyStore
from bumble.link import LocalLink
from bumble.pairing import PairingConfig, PairingDelegate
from bumble.transport import open_transport

EMU_ADDRESS = "00:11:22:33:44:55"
PHONE_ADDRESS = "AA:BB:CC:DD:EE:FF"
DEVICE_NAME = UUID.from_16_bits(0x2A00)


def say(ev, **fields):
    print(json.dumps({"ev": ev, **fields}), flush=True)


def ack_ok(self, command):
    """A command Bumble's controller does not know, answered with success:
    NimBLE's host stalls on a command that gets no Command Complete."""
    params = hci.HCI_GenericReturnParameters(data=bytes([0]))
    if isinstance(command, hci.HCI_SyncCommand):
        return params
    self.send_hci_packet(hci.HCI_Command_Complete_Event(
        num_hci_command_packets=1, command_opcode=command.op_code, return_parameters=params))
    return None


def read_rssi(self, command):
    handle = getattr(command, "connection_handle", None)
    if handle is None:
        handle = int.from_bytes(command.parameters[:2], "little")
    data = bytes([0]) + handle.to_bytes(2, "little") + (-60 & 0xFF).to_bytes(1, "little")
    params = hci.HCI_GenericReturnParameters(data=data)
    if isinstance(command, hci.HCI_SyncCommand):
        return params
    self.send_hci_packet(hci.HCI_Command_Complete_Event(
        num_hci_command_packets=1, command_opcode=command.op_code, return_parameters=params))
    return None


for name in ("on_hci_le_set_privacy_mode_command", "on_hci_le_clear_resolving_list_command",
             "on_hci_le_add_device_to_resolving_list_command",
             "on_hci_le_remove_device_from_resolving_list_command"):
    if not hasattr(Controller, name):
        setattr(Controller, name, ack_ok)
if not hasattr(Controller, "on_hci_read_rssi_command"):
    Controller.on_hci_read_rssi_command = read_rssi


def props_of(p):
    names = [(0x02, "read"), (0x04, "write_no_response"), (0x08, "write"), (0x10, "notify"), (0x20, "indicate")]
    return [n for bit, n in names if p & bit]


class Keyboard(PairingDelegate):
    """The phone's side of a pairing: it is asked for the code on the board's
    glass, and waits for a person to type it on the page."""

    def __init__(self, phone):
        super().__init__(io_capability=PairingDelegate.KEYBOARD_INPUT_ONLY)
        self.phone = phone

    async def get_number(self):
        self.phone.passkey = asyncio.get_running_loop().create_future()
        say("passkey_request")
        return await self.phone.passkey


class Phone:
    def __init__(self, device):
        self.device = device
        self.passkey = None
        device.keystore = MemoryKeyStore()
        device.pairing_config_factory = lambda connection: PairingConfig(
            sc=True, mitm=True, bonding=True, delegate=Keyboard(self))
        self.connection = None
        self.peer = None
        self.chars = {}
        self.seen = {}
        device.on("advertisement", self.on_advertisement)

    def on_advertisement(self, adv):
        """Said once an address, and again when its name comes: a device
        often puts its name in the scan response, a second report."""
        address = str(adv.address)
        raw = adv.data.get(0x09) or adv.data.get(0x08) or b""
        name = raw.decode("utf-8", "replace") if isinstance(raw, (bytes, bytearray)) else str(raw)
        if address in self.seen and (not name or self.seen[address] == name):
            return
        self.seen[address] = name or self.seen.get(address, "")
        say("adv", address=address, name=self.seen[address], rssi=adv.rssi, data=bytes(adv.data).hex(),
            scan_response=bool(getattr(adv, "is_scan_response", False)))

    async def scan(self, on):
        if on:
            self.seen.clear()
            await self.device.start_scanning()
        else:
            await self.device.stop_scanning()

    async def connect(self, address):
        if self.device.is_scanning:
            await self.device.stop_scanning()
        self.connection = await self.device.connect(address, timeout=10)
        self.connection.on("disconnection", lambda reason: self.gone(reason))
        say("connected", address=address)
        # A board bonded before: the link is encrypted with what was kept.
        if await self.device.keystore.get(str(self.connection.peer_address)):
            try:
                await self.connection.encrypt()
                say("encrypted")
            except Exception as e:
                say("error", what=f"the bond did not hold: {e}")
        self.peer = Peer(self.connection)
        await self.peer.discover_services()
        services = []
        for service in self.peer.services:
            await service.discover_characteristics()
            chars = []
            for c in service.characteristics:
                self.chars[c.handle] = c
                chars.append({"uuid": str(c.uuid), "handle": c.handle, "props": props_of(c.properties)})
            services.append({"uuid": str(service.uuid), "chars": chars})
        # Bumble's virtual link has no scan responses, where a device often
        # keeps its name: the GAP Device Name characteristic says it instead.
        name = ""
        for c in self.chars.values():
            if c.uuid == DEVICE_NAME:
                try:
                    name = bytes(await c.read_value()).decode("utf-8", "replace")
                except Exception:
                    pass
        say("gatt", name=name, services=services)

    def gone(self, reason):
        self.connection = None
        self.peer = None
        self.chars = {}
        say("disconnected", reason=int(reason) if isinstance(reason, int) else str(reason))

    async def pair(self):
        await self.connection.pair()
        say("paired")

    def typed(self, value):
        if self.passkey and not self.passkey.done():
            self.passkey.set_result(int(value))

    async def disconnect(self):
        if self.connection:
            await self.connection.disconnect()

    async def read(self, handle):
        value = await self.chars[handle].read_value()
        say("value", handle=handle, data=bytes(value).hex())

    async def write(self, handle, data):
        await self.chars[handle].write_value(bytes.fromhex(data), with_response=True)
        say("written", handle=handle)

    async def subscribe(self, handle):
        c = self.chars[handle]
        await c.discover_descriptors()
        await c.subscribe(lambda value: say("notify", handle=handle, data=bytes(value).hex()))
        say("subscribed", handle=handle)


async def run_safely(job):
    try:
        await job
    except Exception as e:
        say("error", what=f"{type(e).__name__}: {e}")


async def main(port):
    link = LocalLink()
    emu = await open_transport(f"tcp-server:127.0.0.1:{port}")
    emu_controller = Controller("kode-dot", host_source=emu.source, host_sink=emu.sink, link=link,
                                public_address=EMU_ADDRESS)
    # LocalLink routes ACL by the sender's random address: the Kode Dot's public one.
    emu_controller.random_address = hci.Address(EMU_ADDRESS, hci.Address.PUBLIC_DEVICE_ADDRESS)
    phone_controller = Controller("phone", link=link, public_address=PHONE_ADDRESS)
    host = Host()
    host.controller = phone_controller
    phone_controller.host = host
    device = Device(name="kode-emu phone", host=host)
    await device.power_on()
    phone = Phone(device)
    say("ready")

    loop = asyncio.get_running_loop()
    reader = asyncio.StreamReader()
    await loop.connect_read_pipe(lambda: asyncio.StreamReaderProtocol(reader), sys.stdin)
    while line := await reader.readline():
        try:
            c = json.loads(line)
            what = c.get("cmd")
            if what == "scan":
                await phone.scan(bool(c.get("on", True)))
            elif what == "connect":
                await phone.connect(c["address"])
            elif what == "disconnect":
                await phone.disconnect()
            elif what == "read":
                await phone.read(int(c["handle"]))
            elif what == "write":
                await phone.write(int(c["handle"]), c["data"])
            elif what == "subscribe":
                await phone.subscribe(int(c["handle"]))
            elif what == "pair":
                # Waits for the code: the commands after it go on meanwhile.
                asyncio.ensure_future(run_safely(phone.pair()))
            elif what == "passkey":
                phone.typed(c["value"])
        except Exception as e:  # one bad command must not end the phone
            say("error", what=f"{type(e).__name__}: {e}")


if __name__ == "__main__":
    asyncio.run(main(int(sys.argv[1])))
