# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""A cartridge's battery save in the web version, in a real browser: written, kept, left alone.

The fault behind the netplay test: until v3.8.0 a browser netplay session wrote the session's save
memory over each player's own save. The record is read back from IndexedDB, whole.

    python3 -B tests/web/test_saves.py

Beside `harness.py`'s settings:
  RUSTYNES_SIGNALING  the signalling server (`cargo build -p rustynes-netplay --features
                      signaling-server --example signaling_server`); without it the netplay test
                      is skipped, unless RUSTYNES_WEB_ALL is set (CI), when it fails
  RUSTYNES_WEB_SHOTS  a folder for a screenshot of each page of a failed test
"""

from __future__ import annotations

import contextlib
import functools
import hashlib
import os
import socket
import subprocess
import tempfile
import threading
import time
import unittest
from pathlib import Path

import harness
from playwright.sync_api import Error, sync_playwright

# Where things are drawn, in px from the canvas's corner, in a window of 1280 x 1000. The window is
# egui's, drawn into the canvas, so there is no element to ask for. When a menu or this window
# changes, run with RUSTYNES_WEB_SHOTS set and read the new places off the screenshot.
TOOLS_MENU = (222, 13)
NETPLAY_ITEM = (281, 194)
URL_FIELD = (520, 215)
ROOM_FIELD = (490, 239)
JOIN_ROLE = (520, 263)
CONNECT = (408, 311)
LEAVE = (400, 345)
LEAVE_LOWER = (400, 364)  # the same button once the status says that the other player left
# The close button of the first visit's welcome window, and only the game's picture once that is
# gone. So it is clicked before every press: a click too early on a slow machine is made good.
CLOSE_WELCOME = (584, 52)

SAVES = """async () => {
  if (!(await indexedDB.databases()).some((d) => d.name === "rustynes")) return [];
  const wait = (q) => new Promise((r, j) => { q.onsuccess = () => r(q.result); q.onerror = () => j(q.error); });
  const db = await wait((window.__open ?? indexedDB.open).call(indexedDB, "rustynes"));
  try {
    if (!db.objectStoreNames.contains("save-states")) return [];
    const store = db.transaction("save-states").objectStore("save-states");
    const keys = await wait(store.getAllKeys()), all = await wait(store.getAll());
    return keys.flatMap((k, i) => String(k).endsWith(":battery") ? [Array.from(all[i])] : []);
  } finally { db.close(); }
}"""

# Every record of the store by its key, and the way to put some there.
RECORDS = """async () => {
  const wait = (q) => new Promise((r, j) => { q.onsuccess = () => r(q.result); q.onerror = () => j(q.error); });
  const db = await wait(indexedDB.open("rustynes"));
  try {
    const store = db.transaction("save-states").objectStore("save-states");
    const keys = await wait(store.getAllKeys()), all = await wait(store.getAll());
    return Object.fromEntries(keys.map((k, i) => [k, Array.from(all[i])]));
  } finally { db.close(); }
}"""
# Until the page is loaded again its database takes this long to open, in milliseconds.
SLOW_DATABASE = """(late) => {
  const open = IDBFactory.prototype.open;
  IDBFactory.prototype.open = function (...args) {
    return new Proxy(open.apply(this, args), {
      get(real, name) {
        const value = real[name];
        return typeof value === "function" ? value.bind(real) : value;
      },
      set(real, name, value) {
        real[name] = name === "onsuccess" && value ? (e) => setTimeout(() => value(e), late) : value;
        return true;
      },
    });
  };
}"""

# The key of the memory the Datach's games share.
MAIN_UNIT = "datach-main-unit:battery"

SEED = """async (records) => {
  const open = indexedDB.open("rustynes", 1);
  open.onupgradeneeded = () => open.result.createObjectStore("save-states");
  const wait = (q) => new Promise((r, j) => { q.onsuccess = () => r(q.result); q.onerror = () => j(q.error); });
  const db = await wait(open);
  try {
    const tx = db.transaction("save-states", "readwrite"), store = tx.objectStore("save-states");
    store.clear();
    for (const [k, v] of Object.entries(records)) store.put(new Uint8Array(v), k);
    await new Promise((r, j) => { tx.oncomplete = r; tx.onabort = tx.onerror = () => j(tx.error); });
  } finally { db.close(); }
}"""


# WebGL2 alone, which the software renderers of both browsers can show in a screenshot; and a
# note when the page has got a context, for without one the program starts and plays nothing.
WEBGL2_ONLY = """delete Navigator.prototype.gpu;
const get = HTMLCanvasElement.prototype.getContext;
HTMLCanvasElement.prototype.getContext = function (kind) {
  const context = get.apply(this, arguments);
  if (kind === "webgl2" && context) window.__surface = true;
  return context;
};"""
# An IndexedDB that will not open while `window.__refused` is set, as in a private window or one
# whose storage is broken. This file's own reads go past it.
REFUSABLE = """window.__open = IDBFactory.prototype.open;
IDBFactory.prototype.open = function () {
  if (window.__refused) throw new DOMException("refused by the test", "UnknownError");
  return window.__open.apply(this, arguments);
};"""
# A localStorage of which the test can order each part to fail: `window.__local` names the calls
# that do. This file's own reads go past it.
LOCAL_FAULTS = """window.__local = [];
window.__get = Storage.prototype.getItem;
for (const name of ["getItem", "setItem", "removeItem"]) {
  const real = Storage.prototype[name];
  Storage.prototype[name] = function () {
    if (window.__local.includes(name)) throw new DOMException("refused by the test", "UnknownError");
    return real.apply(this, arguments);
  };
}"""
# The battery save in localStorage: [whether it says that it is newer, its bytes].
LOCAL = """() => Object.keys(localStorage).filter((k) => k.includes("battery")).map((k) => {
  const value = window.__get.call(localStorage, k), newer = value.startsWith("newer:");
  const bytes = atob(value.slice(value.lastIndexOf(":") + 1));
  return [newer, Array.from(bytes, (c) => c.charCodeAt(0))];
})"""
# The bytes of the last save under `own` that localStorage did not take, as `window.__lost`.
REFUSED_WRITES = """(own) => {
  const failing = Storage.prototype.setItem;
  Storage.prototype.setItem = function (key, value) {
    try { return failing.apply(this, arguments); } catch (e) {
      if (key === own) {
        const bytes = atob(value.slice(value.lastIndexOf(":") + 1));
        window.__lost = Array.from(bytes, (c) => c.charCodeAt(0));
      }
      throw e;
    }
  };
}"""
# Another page's save: it is put into localStorage while the first save of this one is on its way
# to IndexedDB. `window.__theirs` is its bytes then. localStorage is read again from that save
# on, and not by the clock: the game writes to its save memory when it starts, so the first save
# comes by itself, sooner or later after the load.
ANOTHER_PAGE = """() => {
  const get = IDBObjectStore.prototype.get, open = IDBFactory.prototype.open;
  let loaded = false;
  IDBObjectStore.prototype.get = function (key) {
    loaded ||= /:battery$/.test(key);
    return get.apply(this, arguments);
  };
  IDBFactory.prototype.open = function () {
    if (loaded) window.__local = [];
    return open.apply(this, arguments);
  };
  const put = IDBObjectStore.prototype.put;
  window.__theirs = null;
  IDBObjectStore.prototype.put = function (value, key) {
    if (!window.__theirs && /:battery$/.test(key)) {
      const name = Object.keys(localStorage).find((k) => k.includes("battery"));
      const now = localStorage.getItem(name), from = now.lastIndexOf(":") + 1;
      const bytes = Array.from(atob(now.slice(from)), (c) => c.charCodeAt(0));
      bytes[1] ^= 0x55;
      localStorage.setItem(name, now.slice(0, from) + btoa(String.fromCharCode(...bytes)));
      window.__theirs = bytes;
    }
    return put.apply(this, arguments);
  };
}"""
AUDIO = """const Made = window.AudioContext;
window.AudioContext = class extends Made {
  constructor(...args) { super(...args); window.__audio = this; window.__asked = 0; }
  resume() { window.__asked += 1; return super.resume(); }
};
// Whether this browser has a sound output at all: a context of the test's own, which the page
// knows nothing of. One without a device (a CI machine) never gets it to run.
window.__sounds = async () => {
  const own = new Made();
  own.resume().catch(() => {});
  for (let i = 0; i < 100 && own.state !== "running"; i++) await new Promise((r) => setTimeout(r, 100));
  const state = own.state;
  own.close().catch(() => {});
  return state === "running";
};"""
# Faults of a connection between two players, ordered before the page connects: `__lose` of its
# first words about what it runs are lost, as its channel may lose any; `__epoch` makes it say that
# it is of another emulation epoch; `__refuse` names a step of connecting that its browser refuses;
# `__late` holds back the other one's description, in ms; `__stuck` is a connection that failed.
# `__room` is the room it has asked the signalling server for, until it leaves.
RTC_FAULTS = """window.__room = null;
const line = WebSocket.prototype.send, hang = WebSocket.prototype.close;
WebSocket.prototype.send = function (text) {
  const said = String(text).match(/"type":"join","room":"([^"]*)"/);
  if (said) window.__room = said[1];
  return line.call(this, text);
};
WebSocket.prototype.close = function (...args) {
  window.__room = null;
  return hang.apply(this, args);
};
window.__lose = 0; window.__words = 0;
const say = RTCDataChannel.prototype.send;
RTCDataChannel.prototype.send = function (data) {
  const bytes = new Uint8Array(data.buffer ? data.slice().buffer : data.slice(0));
  if (bytes[0] === 2) {  // what this player runs
    window.__words++;
    if (window.__lose-- > 0) return;
    if (window.__epoch) bytes[5] ^= 0x40;
    return say.call(this, bytes);
  }
  return say.call(this, data);
};
const peer = RTCPeerConnection.prototype;
for (const name of ["createOffer", "createAnswer", "setLocalDescription", "setRemoteDescription"]) {
  const real = peer[name];
  peer[name] = async function (...args) {
    if (window.__refuse === name) throw new DOMException("ordered by the test", "OperationError");
    if (window.__late && name === "setRemoteDescription") {
      await new Promise((r) => setTimeout(r, window.__late));
    }
    return real.apply(this, args);
  };
}
const state = Object.getOwnPropertyDescriptor(peer, "iceConnectionState").get;
Object.defineProperty(peer, "iceConnectionState", {
  get() { return window.__stuck ? "failed" : state.call(this); },
});"""
# A signalling server that says more than it should; the page's own handler gets it.
CHATTY_SERVER = """() => {
  const Real = window.WebSocket;
  window.__extra = 0;
  window.WebSocket = class extends Real {
    constructor(...args) {
      super(...args);
      const say = (text) => {
        window.__extra++;
        this.onmessage?.(new MessageEvent("message", { data: text }));
      };
      const left = (slot) => say(`{"type":"peer-left","slot":${slot}}`);
      const came = (slot) => say(`{"type":"peer-joined","slot":${slot}}`);
      const offer = (from) => say(`{"type":"offer","from":${from},"to":0,"sdp":"none"}`);
      const answer = (from) => say(`{"type":"answer","from":${from},"to":0,"sdp":"none"}`);
      this.addEventListener("open", () => { left(1); came(1); came(0); });
      // This one is called before the page's own handler; what `after` says comes after that.
      const after = (what) => setTimeout(what, 0);
      this.addEventListener("message", (e) => {
        const said = JSON.parse(e.data), { type, slot, from } = said;
        if (type === "joined") {
          left(slot); came(slot);
          after(() => { left(255); left(7); left(slot); came(slot); came(200); });
          // Who was there before this player offers, and nobody else does.
          if (slot > 0) after(() => came(slot - 1));
          else after(() => { offer(1); answer(1); });
        }
        if (type === "peer-joined") { came(slot); after(() => offer(slot)); }
        // The same once more, at once and when the first has been taken in.
        if (type === "offer" || type === "answer") {
          after(() => say(e.data));
          setTimeout(() => { say(e.data); answer(from); offer(from); }, 300);
        }
      });
    }
  };
}"""
NO_GRAPHICS = "wgpu init failed"  # what the page logs, and then goes on without a picture


def drain(pipe) -> None:
    with pipe:
        while pipe.read(4096):
            pass


class Player:
    """One visitor: a browser context of its own, with the game loaded or not."""

    def __init__(self, test: Saves, name: str) -> None:
        self.test, self.name, self.log = test, name, []
        self.context = test.browser.new_context(viewport={"width": 1280, "height": 1000})
        self.page = self.context.new_page()
        self.page.set_default_timeout(180000)  # of each single step, on a busy machine
        self.page.add_init_script(WEBGL2_ONLY)
        self.page.add_init_script(REFUSABLE)
        self.page.add_init_script(LOCAL_FAULTS)
        self.page.add_init_script(AUDIO)
        self.page.add_init_script(RTC_FAULTS)
        self.page.on("console", lambda m: self.log.append(m.text))
        self.open()

    def open(self) -> None:
        self.log.clear()  # what an earlier page said is not about this one
        self.page.goto(self.test.site.url)
        # The browser compiles the whole emulator: 65 s were measured on a machine at load 62.
        self.page.wait_for_function(
            "() => window.rustynesStarted === true && !!window.wasmBindings", timeout=180000
        )
        self.until(lambda: self.page.evaluate("() => !!window.__surface"), "a WebGL2 context")
        self.page.wait_for_timeout(1500)

    def load(self, rom: Path) -> None:
        self.page.set_input_files("#rom-input", rom)
        self.until(lambda: any("ROM selected" in line for line in self.log), "the ROM to load")
        self.page.wait_for_timeout(1500)
        self.click(CLOSE_WELCOME)

    def switch(self, rom: Path) -> None:
        """Load a game on the page as it is, after another."""
        self.log.clear()
        self.load(rom)

    def store(self, *, opens: bool, local_fails: tuple[str, ...] = ()) -> None:
        """Whether the page can open IndexedDB from now on, and which calls of localStorage fail."""
        self.page.evaluate(
            "([refused, local]) => { window.__refused = refused; window.__local = local; }",
            [not opens, list(local_fails)],
        )

    def until(self, met, what: str, seconds: int = 60) -> None:
        for _ in range(seconds * 4):
            if met():
                return
            if bad := [line for line in self.log if NO_GRAPHICS in line]:
                self.test.fail(f"{self.name}: this browser has no graphics here: {bad[0]}")
            self.page.wait_for_timeout(250)
        self.test.fail(f"{self.name}: waited {seconds} s for {what}; console: {self.log[-12:]}")

    def drawn(self, frames: int = 3) -> None:
        """Wait until the page has drawn some pictures more. It reads the pointer and the keys when
        it draws one, so on a machine that draws two a second a click of a fixed time is lost, and
        with the one that opens a window everything that is typed into it."""
        self.page.evaluate(
            """(n) => new Promise((done) => {
              const next = () => (n-- > 0 ? requestAnimationFrame(next) : done());
              next();
            })""",
            frames,
        )

    def click(self, at: tuple[int, int]) -> None:
        box = self.page.locator("canvas").first.bounding_box()
        self.page.mouse.move(box["x"] + at[0], box["y"] + at[1])
        self.page.wait_for_timeout(120)
        self.drawn()
        # Let go at once: egui takes both out of one picture, and a button that is held for more
        # than 0.8 s, which can be one picture here, for no click.
        self.page.mouse.down()
        self.page.mouse.up()
        self.page.wait_for_timeout(400)
        self.drawn()

    def type(self, at: tuple[int, int], text: str) -> None:
        self.click(at)
        self.page.keyboard.press("Control+A")  # over what an earlier try left
        self.page.wait_for_timeout(200)
        self.drawn()
        self.page.keyboard.type(text, delay=40)
        self.drawn()

    def press_a(self, times: int) -> None:
        self.click(CLOSE_WELCOME)
        for _ in range(times):
            self.page.keyboard.down("z")
            self.page.wait_for_timeout(300)
            self.drawn()
            self.page.keyboard.up("z")
            self.page.wait_for_timeout(300)
            self.drawn()

    def save(self) -> list[int] | None:
        saves = self.page.evaluate(SAVES)
        self.test.assertLessEqual(len(saves), 1, f"{self.name} has the saves of several games")
        return saves[0] if saves else None

    def local(self) -> list | None:
        kept = self.page.evaluate(LOCAL)
        self.test.assertLessEqual(len(kept), 1, f"{self.name}: {kept}")
        return kept[0] if kept else None

    def settled(self, read):
        """What `read` gives once it stays the same: a slow machine writes the last save late."""
        last, since = read(), 0
        for _ in range(120):
            self.page.wait_for_timeout(250)
            now = read()
            last, since = now, since + 1 if now == last else 0
            if since == 16:
                return now
        self.test.fail(f"{self.name}: it goes on changing, {last} by now; {self.log[-12:]}")

    def press_until(self, met, what: str) -> None:
        """Press A, which makes a save, until `met`; a press can be lost on a slow machine."""
        for _ in range(8):
            self.press_a(1)
            for _ in range(16):
                if met():
                    return
                self.page.wait_for_timeout(250)
        self.test.fail(f"{self.name}: pressed A in vain for {what}; console: {self.log[-12:]}")

    def count(self) -> int | None:
        save = self.save()
        return save[1] if save else None

    def play_until(self, count: int) -> int:
        """Press A until the save on disk counts at least `count`, and return what it counts.

        A press can fall between two slow frames, so each one is waited for and then repeated.
        On a slow machine the save of the first can also come after the second was made, and
        then both count: the number may go past `count`."""
        presses = 0
        while (self.count() or 0) < count and presses < count * 3:
            have = self.count() or 0
            self.press_a(1)
            presses += 1
            self.changes_from(have)
        self.settle(presses)
        reached = self.count() or 0
        self.test.assertTrue(
            count <= reached <= presses,
            f"{self.name}: {reached} after {presses} presses; console: {self.log[-12:]}",
        )
        return reached

    def changes_from(self, have: int | None, seconds: int = 6) -> bool:
        """Whether the save counts something else than `have` within `seconds`."""
        for _ in range(seconds * 4):
            if (self.count() or 0) != (have or 0):
                return True
            self.page.wait_for_timeout(250)
        return False

    def settle(self, presses: int) -> None:
        """Wait for the save of a press that has not counted yet, unless it never will."""
        while (have := self.count() or 0) < presses and self.changes_from(have, 8):
            pass

    def starts_with(self, saved: int) -> None:
        """The game found exactly `saved` in its save when it was switched on. It notes that by
        itself, so no press can make up for a count that was lost."""
        found = None
        for _ in range(80):
            save = self.save() or []
            found = save[2] if len(save) > 2 else None
            if found == saved:
                return
            self.page.wait_for_timeout(250)
        self.test.fail(f"{self.name}: started with {found}, not {saved}; console: {self.log[-12:]}")

    def goes_on_from(self, saved: int) -> None:
        """The game has its save back: the next one it writes counts more than `saved`. A game
        that lost it starts again at 1 and counts the presses, so with no more presses than
        `saved` it cannot get past it."""
        presses = 0
        while self.count() == saved and presses < min(saved, 4):
            self.press_a(1)
            presses += 1
            self.changes_from(saved)
        # The page looks for a changed save every so many frames, and not seconds.
        if self.count() == saved:
            self.changes_from(saved, 40)
        now = self.count() or 0
        self.test.assertTrue(
            saved < now <= saved + presses,
            f"{self.name}: {now} after {saved} and {presses} presses; console: {self.log[-12:]}",
        )

    def lobby(self, url: str, room: str, join: bool) -> None:
        """Ask for `room`. A click can be lost on a machine that draws a picture in two seconds, so
        what counts is what the page has said to the server."""
        for _ in range(4):
            ended = len(self.ended())
            self.click(TOOLS_MENU)
            self.click(NETPLAY_ITEM)
            self.type(URL_FIELD, url)
            self.type(ROOM_FIELD, room)
            if join:
                self.click(JOIN_ROLE)
            self.click(CONNECT)
            for _ in range(20):
                if self.page.evaluate("() => window.__room") == room:
                    return
                if len(self.ended()) > ended:  # it has asked, and that is over already
                    return
                self.page.wait_for_timeout(250)
            self.leave()  # a room with a letter less
        self.test.fail(f"{self.name}: the lobby did not ask for {room}; {self.log[-12:]}")

    def leave(self) -> None:
        for _ in range(4):
            if self.page.evaluate("() => window.__room") is None:
                return
            self.click(LEAVE)
            self.click(LEAVE_LOWER)

    def ended(self) -> list[str]:
        """Why its session ended, if it did."""
        mark = "browser netplay: ended: "
        return [line.partition(mark)[2] for line in self.log if mark in line]

    def in_session(self) -> bool:
        return any("session started" in line for line in self.log)


def photographed(test):
    """Leaves a screenshot of every page when the test fails, if RUSTYNES_WEB_SHOTS names a folder."""

    @functools.wraps(test)
    def run(self: Saves) -> None:
        try:
            test(self)
        except Exception:
            if shots := os.environ.get("RUSTYNES_WEB_SHOTS"):
                Path(shots).mkdir(parents=True, exist_ok=True)
                for p in self.players:
                    with contextlib.suppress(Error):  # the test's own failure is the news
                        p.page.screenshot(path=f"{shots}/{test.__name__}-{p.name}.png")
            raise

    return run


class Saves(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        tmp = tempfile.TemporaryDirectory(prefix="rustynes-web-")
        cls.addClassCleanup(tmp.cleanup)
        cls.rom = Path(tmp.name) / "game.nes"
        cls.rom.write_bytes(harness.battery_rom())
        cls.site = harness.Site(harness.read_build(harness.DIST))
        cls.addClassCleanup(cls.site.close)
        playwright = sync_playwright().start()
        cls.addClassCleanup(playwright.stop)
        cls.browser = harness.launch(playwright)
        cls.addClassCleanup(cls.browser.close)

    def setUp(self) -> None:
        self.players: list[Player] = []

    def tearDown(self) -> None:
        for p in self.players:
            p.context.close()

    def player(self, name: str) -> Player:
        p = Player(self, name)
        self.players.append(p)
        return p

    @photographed
    def test_a_save_is_written_and_is_there_after_a_reload(self) -> None:
        p = self.player("solo")
        p.load(self.rom)
        saved = p.play_until(3)
        self.assertEqual(p.save()[:2], [0x5A, saved])
        self.assertEqual(len(p.save()), 8192)
        self.assertTrue(p.page.locator("#no-graphics").is_hidden())
        p.open()
        p.load(self.rom)
        p.starts_with(saved)
        p.goes_on_from(saved)

    def datach(self, counts_from: int | None) -> tuple[Path, str]:
        """A Datach game's file and the key of its own record."""
        rom = harness.datach_rom(counts_from)
        path = self.rom.with_name(f"datach-{counts_from}.nes")
        path.write_bytes(rom)
        return path, hashlib.sha256(rom[16:]).hexdigest() + ":battery"

    @photographed
    def test_the_states_of_the_two_datach_records(self) -> None:
        """The table in docs/mappers.md ("Where the Datach's memory is saved"), through the
        browser's own store: opening a game writes nothing, whatever is there."""
        path, own = self.datach(None)
        ours, theirs = [0x11] * 384, [0x22] * 256
        p = self.player("datach")
        # What is there, and what the player is told.
        for records, said in [
            ({own: ours}, None),
            ({MAIN_UNIT: theirs}, None),
            ({own: ours, MAIN_UNIT: theirs}, None),
            ({own: ours[:256], MAIN_UNIT: [0xFF] * 256}, None),
            ({own: ours[:100], MAIN_UNIT: theirs}, "is 100 bytes"),
            ({own: ours[:300]}, "is 300 bytes"),
            ({own: ours, MAIN_UNIT: theirs[:100]}, "is not saved: the stored save is 100 bytes"),
        ]:
            with self.subTest(records={k[-14:]: len(v) for k, v in records.items()}):
                p.page.evaluate(SEED, records)
                p.open()
                p.load(path)
                p.page.wait_for_timeout(2500)  # longer than the game waits before it saves
                self.assertEqual(p.page.evaluate(RECORDS), records)
                troubles = [x for x in p.log if "is not saved" in x or "not loaded" in x]
                self.assertEqual(len(troubles), 1 if said else 0, p.log[-12:])
                self.assertTrue(said is None or said in troubles[0], troubles)

    @photographed
    def test_a_save_that_was_longer_is_copied_before_it_is_written(self) -> None:
        """A v3.8.2 record with both RAM chips of an MMC1 board: the game gets the chip with the
        battery, and the next write is shorter, so the old record is copied first. If it cannot
        be, the game is not saved and the record stays."""
        rom = harness.two_chip_rom()
        path = self.rom.with_name("two-chips.nes")
        path.write_bytes(rom)
        own = hashlib.sha256(rom[16:]).hexdigest() + ":battery"
        both = [0x11] * 0x2000 + [0x22] * 0x2000
        names = [f"{own}:before-v3.8.3"] + [f"{own}:before-v3.8.3.{n}" for n in range(2, 10)]
        p = self.player("two-chips")
        p.page.evaluate(SEED, {own: both, names[0]: [1]})
        p.open()
        p.load(path)
        p.until(lambda: len(p.page.evaluate(RECORDS)[own]) == 0x2000, "the save in its new form")
        records = p.page.evaluate(RECORDS)
        self.assertEqual(records[own], [0x5A, 0, 0] + [0x22] * 0x1FFD)
        self.assertEqual(
            {k: v for k, v in records.items() if k != own}, {names[0]: [1], names[1]: both}
        )
        # Every name is taken.
        records = {own: both, **{name: [n] for n, name in enumerate(names)}}
        p.page.evaluate(SEED, records)
        p.open()
        p.load(path)
        p.until(lambda: any("not loaded" in x and "copy" in x for x in p.log), "the refusal")
        p.page.wait_for_timeout(2500)
        self.assertEqual(p.page.evaluate(RECORDS), records)

    @photographed
    def test_two_datach_games_and_the_memory_they_share(self) -> None:
        """Both have a save from before the shared memory, and the second is opened while the
        browser still opens its database for the first. What a game writes into the memory goes to
        the shared record and to nothing else, and the other game goes on from it."""
        (first, left), (second, stays) = self.datach(0x40), self.datach(0x80)
        a, b = [0x11] * 384, [0x22] * 384
        p = self.player("datach")
        p.page.evaluate(SEED, {left: a, stays: b})
        p.open()
        p.page.evaluate(SLOW_DATABASE, 1200)
        for path in (first, second):
            p.page.set_input_files("#rom-input", path)
            p.page.wait_for_timeout(700)

        def shared(base: int) -> list[int] | None:
            """The shared record, once it has a number of the game that counts from `base`."""
            memory = p.page.evaluate(RECORDS).get(MAIN_UNIT)
            return memory if memory and base <= memory[0] < base + 0x40 else None

        p.until(lambda: shared(0x80) is not None, "the second game's memory", 30)
        self.assertEqual(shared(0x80)[1:], b[1:256])
        # The first one now starts from the second's memory, and not from its own old one.
        p.open()
        p.load(first)
        p.until(lambda: shared(0x40) is not None, "the first game's memory", 30)
        self.assertEqual(shared(0x40)[1:], b[1:256])
        records = p.page.evaluate(RECORDS)
        del records[MAIN_UNIT]
        self.assertEqual(records, {left: a, stays: b})
        # The record is damaged while the game goes on writing: it stays as it is.
        p.page.evaluate(SEED, {left: a, MAIN_UNIT: [7] * 100})
        p.until(lambda: any("is not replaced" in x for x in p.log), "the refusal", 30)
        self.assertEqual(p.page.evaluate(RECORDS), {left: a, MAIN_UNIT: [7] * 100})

    @photographed
    def test_a_visit_that_cannot_read_the_save_does_not_replace_it(self) -> None:
        p = self.player("solo")
        p.load(self.rom)
        saved = p.play_until(3)
        before = p.save()
        p.open()
        p.page.evaluate("() => { window.__refused = true; }")
        p.load(self.rom)
        p.press_until(lambda: p.local() is not None, "a save beside the one it was not shown")
        self.assertFalse(p.local()[0], "it does not follow from that one, and says so")
        # Not even once the browser opens it again.
        p.page.evaluate("() => { window.__refused = false; }")
        have = p.local()[1][1]
        p.press_until(lambda: p.local()[1][1] > have, "the next save")
        self.assertEqual(p.save(), before)
        p.open()
        p.load(self.rom)
        p.starts_with(saved)

    @photographed
    def test_a_save_the_browser_refused_is_there_at_the_next_visit(self) -> None:
        p = self.player("solo")
        p.load(self.rom)
        saved = p.play_until(2)
        p.page.evaluate("() => { window.__refused = true; }")
        p.press_until(lambda: p.local() is not None, "a save in the other store")
        newer, kept = p.local()
        self.assertTrue(newer and kept[1] > saved, f"{newer}, {kept[1]} after {saved}")
        self.assertEqual(p.count(), saved, "the older one is untouched")
        p.open()  # and the browser opens its store again
        p.load(self.rom)
        p.starts_with(kept[1])
        self.assertIsNone(p.local(), "the copy went when its successor was stored")

    def beside(self, p: Player) -> list[list[int]]:
        """What IndexedDB keeps beside the game's save."""
        records = p.page.evaluate(RECORDS)
        return [v for k, v in sorted(records.items()) if ":battery:apart" in k]

    @photographed
    def test_play_that_could_be_stored_nowhere_does_not_replace_the_save(self) -> None:
        """v3.8.4. Neither store takes what is played, so the page holds it in memory. When the
        game is opened again on the same page, the browser has the save the first one never saw."""
        other = self.rom.with_name("other.nes")
        other.write_bytes(harness.battery_rom(2))
        p = self.player("solo")
        p.load(self.rom)
        saved = p.play_until(3)
        before = p.save()
        p.open()
        p.store(opens=False, local_fails=("setItem",))
        p.load(self.rom)
        own = hashlib.sha256(harness.battery_rom()[16:]).hexdigest() + ":battery"
        p.page.evaluate(REFUSED_WRITES, "rustynes-battery-" + own.split(":")[0])
        p.press_a(2)
        p.until(lambda: any("not stored" in x for x in p.log), "a save that is refused")
        p.switch(other)
        p.store(opens=True, local_fails=("setItem",))
        p.switch(self.rom)
        p.until(lambda: len(self.beside(p)) == 1, "a copy beside the save", 20)
        record = lambda: p.page.evaluate(RECORDS)[own]  # noqa: E731
        refused = p.page.evaluate("() => window.__lost")
        self.assertEqual(self.beside(p)[0], refused, "all of what was played without the save")
        self.assertEqual(refused[0], 0x5A)
        self.assertTrue(0 < refused[1] < saved, refused[:2])
        p.until(lambda: record()[2] == saved, "the game to have found its save", 20)
        self.assertEqual(record()[:2], before[:2])
        p.press_until(lambda: record()[1] > saved, "saving to go on from there")

    @photographed
    def test_a_newer_copy_that_cannot_be_read_is_not_lost(self) -> None:
        """v3.8.4. localStorage has a newer save than IndexedDB and does not say so."""
        p = self.player("solo")
        p.load(self.rom)
        saved = p.play_until(2)
        p.store(opens=False)
        p.press_until(lambda: p.local() is not None, "a save in the other store")
        p.page.wait_for_timeout(1500)
        kept = p.local()[1]
        self.assertGreater(kept[1], saved)
        p.open()
        p.store(opens=True, local_fails=("getItem",))
        p.load(self.rom)
        p.starts_with(saved)
        p.goes_on_from(saved)
        self.assertEqual(p.local()[1], kept, "it is still there")
        # The browser says what it holds again: it is kept, and what is played goes on.
        p.store(opens=True)
        have = p.count()
        p.press_until(lambda: p.count() > have, "the next save")
        # What IndexedDB noted while it could not be read makes the copy the older one.
        now = p.count()
        p.open()
        p.load(self.rom)
        p.starts_with(now)
        # It does not follow from that record, nor the record from it.
        self.assertIn(kept, self.beside(p))
        self.assertIsNone(p.local())

    @photographed
    def test_a_save_of_another_page_is_not_removed_unseen(self) -> None:
        """v3.8.4. The newer copy could not be read at first. It is kept beside the record before
        the next save, and another page writes a save of its own there in the meantime."""
        p = self.player("solo")
        p.load(self.rom)
        p.play_until(2)
        p.store(opens=False)
        p.press_until(lambda: p.local() is not None, "a save in the other store")
        p.page.wait_for_timeout(1500)
        first = p.local()[1]
        p.open()
        p.store(opens=True, local_fails=("getItem",))
        p.page.evaluate(ANOTHER_PAGE)
        p.load(self.rom)
        p.press_until(lambda: p.page.evaluate("() => window.__theirs") is not None, "a save")
        theirs = p.page.evaluate("() => window.__theirs")
        self.assertNotEqual(theirs, first)
        p.page.wait_for_timeout(1500)
        kept = self.beside(p)
        self.assertIn(first, kept)
        self.assertIn(theirs, [*kept, (p.local() or [None, None])[1]])

    @photographed
    def test_a_copy_that_cannot_be_removed_does_not_come_back(self) -> None:
        """v3.8.4. The save goes on in IndexedDB, and the browser keeps the older copy."""
        p = self.player("solo")
        p.load(self.rom)
        saved = p.play_until(2)
        p.store(opens=False)
        p.press_until(lambda: p.local() is not None, "a save in the other store")
        kept = p.settled(lambda: p.local()[1][1])
        p.open()
        p.store(opens=True, local_fails=("removeItem",))
        p.load(self.rom)
        p.press_until(lambda: (p.count() or 0) > max(kept, saved), "a later save")
        now = p.settled(p.count)
        self.assertEqual(p.local()[1][1], kept)
        p.open()
        p.load(self.rom)
        p.starts_with(now)
        # What is played after that comes first, though the clock has been set back.
        p.page.evaluate("() => { const now = Date.now; Date.now = () => now() - 3600e3; }")
        p.store(opens=False)
        # The copy that is over goes to another name, and the new one takes its place.
        copy = lambda: next(  # noqa: E731
            save for _, save in p.page.evaluate(LOCAL) if len(save) > 1 and save[1] != kept
        )
        p.press_until(lambda: len(p.page.evaluate(LOCAL)) == 2, "a save after the note")
        newest = p.settled(copy)[1]
        self.assertGreater(newest, now)
        p.open()
        p.load(self.rom)
        p.starts_with(newest)

    @photographed
    def test_a_save_the_game_did_not_take_is_moved_and_not_written_over(self) -> None:
        """v3.8.4. An old copy without the mark is in localStorage. It is kept beside the record
        when the game is loaded, and the place is free for what is played while IndexedDB does not
        open."""
        p = self.player("solo")
        p.load(self.rom)
        p.play_until(2)
        key = "rustynes-battery-" + hashlib.sha256(harness.battery_rom()[16:]).hexdigest()
        p.page.evaluate("(k) => localStorage.setItem(k, btoa('old'))", key)
        p.open()
        p.load(self.rom)
        value = lambda k: p.page.evaluate("(k) => localStorage.getItem(k)", k)  # noqa: E731
        p.until(lambda: value(key) is None, "the old copy to go", 20)
        self.assertEqual(self.beside(p), [list(b"old")])
        p.store(opens=False)
        p.press_until(lambda: (value(key) or "").startswith("newer:"), "a save in the other store")
        p.store(opens=True)
        self.assertEqual(self.beside(p), [list(b"old")])

    @photographed
    def test_a_state_goes_over_a_copy_that_cannot_be_removed(self) -> None:
        """v3.8.4. The same for a save state: IndexedDB notes when it had something later."""
        p = self.player("solo")
        p.load(self.rom)
        p.store(opens=False)
        states = "() => Object.entries(localStorage).filter(([k]) => k.includes('-slot'))"
        press = lambda: (p.click(CLOSE_WELCOME), p.page.keyboard.press("F1"))  # noqa: E731
        press()
        p.until(lambda: len(p.page.evaluate(states)) == 1, "a state in the other store", 20)
        own = int(p.page.evaluate(states)[0][1].split(":")[1].split(".")[1])
        p.store(opens=True, local_fails=("removeItem",))
        press()
        notes = lambda: [  # noqa: E731
            v for k, v in p.page.evaluate(RECORDS).items() if k.endswith(":slot0:local-over")
        ]
        p.until(lambda: len(notes()) == 1, "the note", 20)
        note = [int.from_bytes(bytes(notes()[0][n : n + 8]), "little") for n in (0, 8)]
        self.assertEqual(note, [1, own], "the first note, about that copy")
        # Once the browser removes it, it is gone.
        p.store(opens=True)
        press()
        p.until(lambda: p.page.evaluate(states) == [], "the copy to go", 20)

    @photographed
    def test_stopped_sound_starts_again_at_a_click(self) -> None:
        p = self.player("solo")
        p.load(self.rom)
        # The page's part is to ask, which needs no device: at a click, while the sound stands.
        # Whether it then runs is the browser's part, and shown where the browser can.
        sounds = p.page.evaluate("() => window.__sounds()")
        state = "() => window.__audio.state"
        if sounds:
            p.until(lambda: p.page.evaluate(state) == "running", "sound")
            p.page.evaluate("() => window.__audio.suspend()")
        self.assertNotEqual(p.page.evaluate(state), "running")
        asked = p.page.evaluate("() => window.__asked")
        p.click(CLOSE_WELCOME)
        self.assertGreater(p.page.evaluate("() => window.__asked"), asked, "asked at the click")
        if sounds:
            p.until(lambda: p.page.evaluate(state) == "running", "sound after a click", 10)
        elif harness.BROWSER == "chromium":
            self.fail("Chromium plays without a device, so here it must")

    def test_a_browser_that_cannot_draw_is_told_so(self) -> None:
        context = self.browser.new_context()
        self.addCleanup(context.close)
        page = context.new_page()
        page.add_init_script("""delete Navigator.prototype.gpu;
            HTMLCanvasElement.prototype.getContext = () => null;""")
        page.goto(self.site.url)
        note = page.locator("#no-graphics")
        note.wait_for(state="visible", timeout=60000)
        self.assertIn("WebGL", note.inner_text())

    def test_one_failed_look_at_the_gamepads_is_not_the_last(self) -> None:
        p = self.player("solo")
        p.page.evaluate("""() => {
            window.__looks = 0;
            navigator.getGamepads = () => {
                if (++window.__looks === 1) throw new Error("ordered by the test");
                return [];
            };
        }""")
        p.until(lambda: p.page.evaluate("() => window.__looks") > 3, "another look", 10)

    def test_the_touch_controls_reach_a_program_that_has_just_started(self) -> None:
        context = self.browser.new_context()
        self.addCleanup(context.close)
        page = context.new_page()
        # Ahead of the page's own listener, so what the page then calls is written down; and
        # behind it, so what it has called by the end of that very event is counted.
        page.add_init_script("""const started = "TrunkApplicationStarted", said = [];
            window.addEventListener(started, () => {
                const real = window.wasmBindings;
                window.wasmBindings = new Proxy(real, { get: (b, name) =>
                    !String(name).startsWith("rustynes_touch_set") ? b[name]
                        : (...args) => { said.push(`${String(name)} ${args}`); return b[name](...args); } });
            });
            window.addEventListener("DOMContentLoaded", () => {
                document.getElementById("touch-powerpad").click();
                window.addEventListener(started, () => { window.__said = [...said]; });
            });""")
        page.goto(self.site.url)
        page.wait_for_function("() => window.__said", timeout=60000)
        self.assertIn(
            "rustynes_touch_set_power_pad_active true", page.evaluate("() => window.__said")
        )

    @contextlib.contextmanager
    def server(self):
        """The signalling server, running: its process and its address."""
        server = os.environ.get("RUSTYNES_SIGNALING")
        if not server:
            if os.environ.get("RUSTYNES_WEB_ALL"):
                self.fail("RUSTYNES_SIGNALING is not set")
            self.skipTest("RUSTYNES_SIGNALING is not set")
        process, address = self.signalling(server)
        try:
            yield process, f"ws://{address}/"
        finally:
            process.kill()
            process.wait()

    def signalling(self, server: str) -> tuple[subprocess.Popen, str]:
        """The server, listening. Another program can take the free port first, so three tries."""
        for _ in range(3):
            with socket.socket() as s:
                s.bind(("127.0.0.1", 0))
                port = s.getsockname()[1]
            process = subprocess.Popen(
                [server, f"127.0.0.1:{port}"], stdout=subprocess.DEVNULL, stderr=subprocess.PIPE
            )
            for _ in range(100):
                if process.poll() is not None:
                    break
                with contextlib.suppress(OSError), socket.create_connection(("127.0.0.1", port)):
                    # Its log goes nowhere from here on, and must not fill the pipe.
                    threading.Thread(target=drain, args=(process.stderr,), daemon=True).start()
                    return process, f"127.0.0.1:{port}"
                time.sleep(0.1)
            process.kill()
            said = process.communicate()[1].decode(errors="replace").strip()
        self.fail(f"the signalling server did not start (exit {process.returncode}): {said}")

    def meet(self, host: Player, guest: Player, url: str) -> None:
        """Bring both into one session. A machine busy enough to draw two pictures a second can
        lose a click or a letter, so there are three tries, each in a room of its own."""
        for room in ("r1", "r2", "r3"):
            for p in (host, guest):
                p.lobby(url, room, join=p is guest)
            for _ in range(180):
                if host.in_session() and guest.in_session():
                    return
                host.page.wait_for_timeout(250)
            for p in (host, guest):
                p.leave()
        self.fail(f"no session; consoles: {host.log[-12:]} {guest.log[-12:]}")

    @photographed
    def test_a_netplay_session_leaves_both_saves_alone(self) -> None:
        with self.server() as (signalling, url):
            host, guest = self.player("host"), self.player("guest")
            guest.load(self.rom)
            guest_saved = guest.play_until(3)
            host.load(self.rom)
            host_saved = host.play_until(guest_saved + 2)  # never the same number
            before = [host.save(), guest.save()]
            self.meet(host, guest, url)
            # The server has done its part, and a match does not end with it (v3.8.3).
            signalling.kill()
            host.press_a(3)
            guest.press_a(1)
            host.page.wait_for_timeout(4000)  # longer than the game waits before it saves
            self.assertEqual([host.save(), guest.save()], before, "during the session")
            self.assertEqual([p.ended() for p in (host, guest)], [[], []])
            host.click(LEAVE)
            # Nobody else can say so now: the connection itself does.
            guest.until(lambda: guest.ended() == ["player 1 left"], "the host's leaving")
            guest.click(LEAVE)
            guest.click(LEAVE_LOWER)  # the host's leaving may have reached it first
            host.page.wait_for_timeout(4000)
            # Each player's own game was switched on again with its save, and noted what it found.
            host.starts_with(host_saved)
            guest.starts_with(guest_saved)
            # That note is the one byte that may differ from the save before the session.
            noted = [[*save[:2], save[1], *save[3:]] for save in before]
            self.assertEqual([host.save(), guest.save()], noted, "after leaving it")
            # Saving goes on from there.
            host.goes_on_from(host_saved)
            guest.goes_on_from(guest_saved)

    def pair(self) -> tuple[Player, Player]:
        """Two players with a game each, and a save in it."""
        host, guest = self.player("host"), self.player("guest")
        for p in (host, guest):
            p.load(self.rom)
            p.play_until(2)
        return host, guest

    def connect(self, host: Player, guest: Player, url: str, met, seconds: int = 30) -> None:
        """Both press Connect until `met`: a slow machine can lose a click or a letter."""
        for room in ("r1", "r2", "r3"):
            for p in (host, guest):
                p.lobby(url, room, join=p is guest)
            for _ in range(4 * seconds):
                if met():
                    return
                host.page.wait_for_timeout(250)
            for p in (host, guest):
                p.leave()
        self.fail(f"it did not come to that; consoles: {host.log[-12:]} {guest.log[-12:]}")

    @photographed
    def test_players_of_two_versions_do_not_begin(self) -> None:
        """v3.8.4. One is of another emulation epoch, and what it says first is lost, as a channel
        that sends nothing twice may lose it. Both are told, before either's save is touched."""
        with self.server() as (_, url):
            host, guest = self.pair()
            before = [host.save(), guest.save()]
            for p in (host, guest):
                # Each hears of the other what it would from another version.
                p.page.evaluate("() => { window.__lose = 2; window.__epoch = true; }")
            self.connect(host, guest, url, lambda: host.ended() and guest.ended())
            self.assertIn("player 2: ", host.ended()[0])
            self.assertIn("emulates differently", host.ended()[0])
            self.assertFalse(host.in_session() or guest.in_session())
            self.assertEqual([host.save(), guest.save()], before)
            # The game goes on, and goes on being saved.
            have = host.count()
            host.goes_on_from(have)

    @photographed
    def test_a_match_begins_though_the_first_words_are_lost(self) -> None:
        """v3.8.4. And what one says goes out until the other has it, also from a session."""
        with self.server() as (_, url):
            host, guest = self.pair()
            host.page.evaluate("() => { window.__lose = 6; }")
            # The descriptions come late too, so the candidates are there before them.
            for p in (host, guest):
                p.page.evaluate("() => { window.__late = 1500; }")
            self.connect(host, guest, url, lambda: host.in_session() and guest.in_session())
            self.assertGreater(host.page.evaluate("() => window.__words"), 6)
            said = lambda p: p.page.evaluate("() => window.__words")  # noqa: E731
            host.page.wait_for_timeout(3000)
            words = [said(host), said(guest)]
            host.page.wait_for_timeout(2000)
            self.assertEqual([said(host), said(guest)], words, "both have it and say it no more")
            self.assertEqual([host.ended(), guest.ended()], [[], []])
            self.assertFalse([x for x in host.log + guest.log if "candidate" in x])

    @photographed
    def test_a_match_begins_though_the_server_says_too_much(self) -> None:
        """v3.8.4. A place that no room has, one before this player has its own, its own, each
        player who comes twice, offers and answers that are not that player's to make, and each
        real one again. The attempt ended with "player 0 left", or with a refused description."""
        with self.server() as (_, url):
            host, guest = self.pair()
            for p in (host, guest):
                p.page.evaluate(CHATTY_SERVER)
            self.connect(host, guest, url, lambda: host.in_session() and guest.in_session())
            for p in (host, guest):
                self.assertGreater(p.page.evaluate("() => window.__extra"), 4)
                self.assertEqual(p.ended(), [])
            host.page.wait_for_timeout(2000)
            self.assertTrue(host.in_session() and guest.in_session())

    @photographed
    def test_a_connection_that_cannot_be_made_ends_with_a_word(self) -> None:
        """v3.8.4. Until then the game stood still for good while the server's line was open."""
        with self.server() as (_, url):
            host, guest = self.pair()
            for order, why in [
                ("window.__refuse = 'setRemoteDescription'", "does not take the other one's"),
                ("window.__refuse = 'createAnswer'", "makes no answer"),
                (
                    "window.__refuse = ''; window.__late = 60000; window.__stuck = true",
                    "came about",
                ),
            ]:
                with self.subTest(order=order):
                    # The lobby as it is when a page has just begun: what it says of an
                    # attempt that failed moves the buttons.
                    for p in (host, guest):
                        p.open()
                        p.load(self.rom)
                    guest.page.evaluate(f"() => {{ {order}; }}")
                    self.connect(host, guest, url, lambda: guest.ended() and host.ended())
                    self.assertIn("no connection to player 1", guest.ended()[0])
                    self.assertIn(why, guest.ended()[0])
                    have = guest.count()
                    guest.goes_on_from(have)

    @photographed
    def test_a_player_who_offers_no_connection_is_not_waited_for_for_ever(self) -> None:
        """v3.8.4. The one who came later hears nothing of it, and has to end by itself."""
        with self.server() as (_, url):
            host, guest = self.pair()
            host.page.evaluate(
                """() => {
                  const send = WebSocket.prototype.send;
                  WebSocket.prototype.send = function (text) {
                    if (!String(text).includes('"offer"')) send.call(this, text);
                  };
                }"""
            )
            told = lambda: any("it offers none" in why for why in guest.ended())  # noqa: E731
            self.connect(host, guest, url, told, seconds=60)
            have = guest.count()
            guest.goes_on_from(have)


if __name__ == "__main__":
    unittest.main(verbosity=2)
