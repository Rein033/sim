import pytest

import kd
from emu_helpers import boot, firmware, frame_where

pytestmark = pytest.mark.emu


async def test_smoke_boots_and_lights_the_led(exe, kode_sdk, tmp_path):
    fw = firmware(exe, kode_sdk / "examples" / "buttons_led", sdk=kode_sdk)
    k = await boot(exe, tmp_path, fw)
    try:
        _, p = await frame_where(k, lambda t, p: t == kd.LED and any(p), 60)
        assert len(p) == 3
    finally:
        await k.stop()
