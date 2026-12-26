"""Small binding for the bundled Rust router. Source-only installs still work."""

import asyncio
import ctypes
import json
import os
from functools import cache
from pathlib import Path


@cache
def _native():
    exe = os.environ.get("FREEDIVE_CLIENT")
    if exe:
        if not os.path.isabs(exe):
            return None
        folder = Path(exe).parent
    else:
        folder = Path(__file__).resolve().parents[2] / "clients/target/release"
    try:
        fn = ctypes.CDLL(str(folder / "libfreedive_local.so")).freedive_route_v1
    except (OSError, AttributeError):
        return None
    fn.argtypes = (ctypes.c_char_p, ctypes.c_bool, ctypes.c_char_p, ctypes.c_size_t)
    fn.restype = ctypes.c_bool
    return fn


def route(text, browser):
    if len(text) > 120 or not text.isascii() or "\0" in text:
        return None
    fn = _native()
    if fn is None:
        return None
    out = ctypes.create_string_buffer(96)
    if fn(text.encode("ascii"), browser, out, len(out)):
        return out.value.decode("ascii")
    return None


async def focused_app(socket):
    """Query the compositor directly. Unknown focus never authorizes a browser shortcut."""
    try:
        async with asyncio.timeout(0.08):
            reader, writer = await asyncio.open_unix_connection(socket)
            try:
                writer.write(b'"FocusedWindow"\n')
                await writer.drain()
                reply = json.loads(await reader.readline())
                app = reply["Ok"]["FocusedWindow"]["app_id"]
                return app if isinstance(app, str) else None
            finally:
                writer.close()
                await writer.wait_closed()
    except (OSError, ValueError, KeyError, TypeError):
        return None
