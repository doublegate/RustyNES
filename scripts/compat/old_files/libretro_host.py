#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Drive one build of the libretro core through its C interface, for old_files.py.

    libretro_host.py write|read CORE IMAGES FILES

`write` leaves a `.srm` and a state for every image that loads; `read` loads those of another build
and prints a line for each. One process for each core: a library cannot be loaded twice.
"""

from __future__ import annotations

import ctypes as c
import shutil
import sys
from pathlib import Path

from images import DISK_MARK
from verdict import pattern, same

GET_SYSTEM_DIRECTORY, SET_PIXEL_FORMAT, GET_LOG, GET_SAVE_DIRECTORY = 9, 10, 27, 31
SET_MESSAGE, SET_MESSAGE_EXT = 6, 60
SAVE_RAM, WORK_RAM = 0, 2
UNIT = "datach-main-unit.sav"


class GameInfo(c.Structure):
    _fields_ = [("path", c.c_char_p), ("data", c.c_void_p), ("size", c.c_size_t), ("meta", c.c_char_p)]


class Core:
    """The library, with a frontend that answers as little as it may."""

    def __init__(self, library: Path, system: Path, saves: Path) -> None:
        self.said: list[str] = []
        self.lib = lib = c.CDLL(str(library.resolve()))
        self.dirs = {
            GET_SYSTEM_DIRECTORY: c.create_string_buffer(str(system.resolve()).encode()),
            GET_SAVE_DIRECTORY: c.create_string_buffer(str(saves.resolve()).encode()),
        }
        log = c.CFUNCTYPE(None, c.c_int, c.c_char_p, c.c_char_p)(self.log)
        # Each callback has to outlive the library's use of it.
        self.kept = [
            log,
            c.CFUNCTYPE(c.c_bool, c.c_uint, c.c_void_p)(self.environment),
            c.CFUNCTYPE(None, c.c_void_p, c.c_uint, c.c_uint, c.c_size_t)(lambda *_: None),
            c.CFUNCTYPE(None, c.c_int16, c.c_int16)(lambda *_: None),
            c.CFUNCTYPE(c.c_size_t, c.c_void_p, c.c_size_t)(lambda _, frames: frames),
            c.CFUNCTYPE(None)(lambda: None),
            c.CFUNCTYPE(c.c_int16, c.c_uint, c.c_uint, c.c_uint, c.c_uint)(lambda *_: 0),
        ]
        lib.retro_load_game.restype = c.c_bool
        lib.retro_get_memory_data.restype = c.c_void_p
        lib.retro_get_memory_size.restype = lib.retro_serialize_size.restype = c.c_size_t
        for name in ("retro_serialize", "retro_unserialize"):
            getattr(lib, name).restype = c.c_bool
            getattr(lib, name).argtypes = [c.c_void_p, c.c_size_t]
        lib.retro_get_system_info(c.create_string_buffer(64))
        lib.retro_set_environment(self.kept[1])
        lib.retro_init()
        setters = ("video_refresh", "audio_sample", "audio_sample_batch", "input_poll", "input_state")
        for name, callback in zip(setters, self.kept[2:], strict=True):
            getattr(lib, f"retro_set_{name}")(callback)

    def log(self, level: int, form: bytes, text: bytes) -> None:
        if level >= 2:
            self.said.append((text or form or b"").decode(errors="replace").strip())

    def environment(self, command: int, data: int) -> bool:
        command &= 0xFFFF
        if command in self.dirs:
            c.cast(data, c.POINTER(c.c_void_p))[0] = c.addressof(self.dirs[command])
            return True
        if command == GET_LOG:
            c.cast(data, c.POINTER(c.c_void_p))[0] = c.cast(self.kept[0], c.c_void_p).value
            return True
        if command in (SET_MESSAGE, SET_MESSAGE_EXT):
            text = c.cast(data, c.POINTER(c.c_char_p))[0]
            self.said.append((text or b"").decode(errors="replace"))
            return True
        return command == SET_PIXEL_FORMAT

    def load(self, image: Path) -> bool:
        self.said.clear()
        data = image.read_bytes()
        self.data = c.create_string_buffer(data, len(data))
        path = str(image.resolve()).encode()
        self.game = GameInfo(path, c.addressof(self.data), len(data), None)
        return self.lib.retro_load_game(c.byref(self.game))

    def memory(self, kind: int) -> bytes:
        size, at = self.lib.retro_get_memory_size(kind), self.lib.retro_get_memory_data(kind)
        return c.string_at(at, size) if size and at else b""

    def give_srm(self, data: bytes) -> None:
        """As a frontend does: as much of the file as there is room for."""
        size, at = self.lib.retro_get_memory_size(SAVE_RAM), self.lib.retro_get_memory_data(SAVE_RAM)
        if size and at:
            c.memmove(at, data, min(size, len(data)))

    def run(self, frames: int) -> None:
        for _ in range(frames):
            self.lib.retro_run()

    def state(self) -> bytes:
        size = self.lib.retro_serialize_size()
        out = c.create_string_buffer(size)
        return out.raw if self.lib.retro_serialize(out, size) else b""

    def restore(self, state: bytes) -> bool:
        self.said.clear()
        return self.lib.retro_unserialize(c.create_string_buffer(state, len(state)), len(state))


def write(core: Core, images: Path, files: Path) -> None:
    for image in sorted(images.iterdir()):
        if not core.load(image):
            continue
        core.give_srm(pattern(core.lib.retro_get_memory_size(SAVE_RAM)))
        core.run(20)
        (files / f"{image.name}.srm").write_bytes(core.memory(SAVE_RAM))
        (files / f"{image.name}.lram").write_bytes(core.memory(WORK_RAM))
        (files / f"{image.name}.rst").write_bytes(core.state())
        core.lib.retro_unload_game()


def without_the_counter(save: bytes, file: bytes) -> bytes:
    """`save` after a frame, with the byte at $6001 as the file has it: the program counts there."""
    for start in (0, 0x2000):
        if start + 1 < len(save):
            for old in {file[1], file[start + 1] if start + 1 < len(file) else 0}:
                fixed = save[: start + 1] + bytes([old]) + save[start + 2 :]
                if "DIFFERENT" not in same(file, fixed):
                    return fixed
    return save


def read(core: Core, images: Path, files: Path, saves: Path) -> None:
    unit = files / "desktop/battery" / UNIT
    for image in sorted(images.iterdir()):
        name = image.name
        if not (files / f"{name}.rst").exists():
            continue

        def say(what: str, verdict: str, name: str = name) -> None:
            print(f"{name}\tlibretro {what}\t{verdict}")

        shared = name == "datach.nes" and unit.exists()
        if shared:
            (saves / "RustyNES").mkdir(exist_ok=True)
            shutil.copy(unit, saves / "RustyNES" / UNIT)
        if not core.load(image):
            say("image", f"refused: {core.said[-1:]}")
            continue
        file = (files / f"{name}.srm").read_bytes()
        if file:
            core.give_srm(file)
            core.run(1)
            say("save", same(file, without_the_counter(core.memory(SAVE_RAM), file)))
        if shared:
            found = unit.read_bytes() in core.state()
            say("Datach record", "same" if found else "DIFFERENT")
        state = (files / f"{name}.rst").read_bytes()
        if not state:
            say("state", "none: that version made none")
        elif not core.restore(state):
            say("state", f"refused: {core.said[-1:]}")
        elif (files / f"{name}.lram").read_bytes() != core.memory(WORK_RAM):
            say("state", "DIFFERENT work RAM")
        else:
            say("state", same(file, core.memory(SAVE_RAM)))
            core.run(3)
            if name.endswith(".fds"):
                say("disk", "same" if DISK_MARK in core.state() else "NOT THERE")
        core.lib.retro_unload_game()


def main() -> None:
    mode, library, images, files = sys.argv[1], *map(Path, sys.argv[2:5])
    system, saves = files / "lr-system", files / f"lr-saves-{mode}"
    shutil.rmtree(saves, ignore_errors=True)
    if mode == "read" and (files / "lr-saves-write").exists():
        shutil.copytree(files / "lr-saves-write", saves)
    for folder in (system, saves):
        folder.mkdir(parents=True, exist_ok=True)
    shutil.copy(images.parent / "disksys.rom", system)
    core = Core(library, system, saves)
    if mode == "write":
        write(core, images, files)
    else:
        read(core, images, files, saves)


if __name__ == "__main__":
    main()
