import asyncio
import pytest
from emu_helpers import boot, console_line, console_ready
from test_kodeos_emu import heard_from, kodeos  # noqa: F401

pytestmark = pytest.mark.emu


async def test_ir_loop(exe, kodeos, tmp_path):
    k = await boot(exe, tmp_path, kodeos)
    try:
        await console_line(k, r"kaos\.radio joined 'kode-emu'", 90)
        await console_ready(k)
        _, until = heard_from(k)
        await k.console_in("ir_rx ms=8000")
        await asyncio.sleep(1)
        print("\nRXLINE", await until(r"^>\|ir=|^>ok|^>err", 3) if False else "")
        await k.send_json({"console_in": "x"})
        for _ in range(4):
            try:
                print("\nRXLINE", await until(r"^>\|ir=|^>ok|^>err", 10))
            except TimeoutError:
                break
    finally:
        await k.stop()
