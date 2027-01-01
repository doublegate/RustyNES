#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2027 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""Tests of scripts/ci/api_signatures.py on what the pinned rustdoc writes for small crates.

python3 -B scripts/ci/test_api_signatures.py
"""

from __future__ import annotations

import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import api_signatures as sig  # noqa: E402  (the path is set just above)

ROOT = Path(__file__).resolve().parents[2]


def documented(source: str) -> dict:
    """rustdoc's JSON of a crate `a`, made as cargo-semver-checks has it made."""
    with tempfile.TemporaryDirectory() as tmp:
        (Path(tmp) / "a.rs").write_text(source, encoding="utf-8")
        subprocess.run(
            ["rustdoc", "--edition=2024", "--crate-name=a", "-Zunstable-options", "--output-format=json",
             "--document-private-items", "--document-hidden-items", "--cap-lints=allow", f"-o{tmp}", f"{tmp}/a.rs"],
            check=True, cwd=ROOT, env={**os.environ, "RUSTC_BOOTSTRAP": "1"},
        )  # fmt: skip
        return json.loads((Path(tmp) / "a.json").read_text(encoding="utf-8"))


def changed(old: str, new: str) -> list[str]:
    return sig.changed(documented(old), documented(new))[1]


# The case this was written for, #868: `IceServer::from_url`.
SERVER = "pub struct Server; impl Server { pub fn from_url(_: &str) -> %s { todo!() } }"
# One method on two types of one generic type: (type, result) twice.
W = "pub struct W<T>(T); impl W<%s> { pub fn f(&self) -> %s { todo!() } } impl W<%s> { pub fn f(&self) -> %s { todo!() } }"
# Every form of a type, in one signature.
FORMS = """
pub mod m { pub struct S<'a, T, const N: usize>(&'a [T; N]); }
pub trait Tr { type Out; fn go(&self); }
pub fn all<'a, T: Tr, const N: usize>(
    a: &'a mut [T], b: (u8,), c: *const u8, d: Option<m::S<'a, T, 3>>, e: impl Iterator<Item = u8> + Send + 'a,
    f: &dyn Fn(u8) -> bool, g: fn(&str) -> !, h: <T as Tr>::Out, i: [T; N], j: Box<dyn Tr<Out = u8> + Send + 'a>,
    k: impl for<'b> FnOnce(&'b u8), l: (), m: &(impl Tr<Out: Clone> + ?Sized),
) -> Result<(), std::io::Error> { todo!() }
"""


class Signatures(unittest.TestCase):
    def test_the_case_that_passed(self) -> None:
        self.assertEqual(
            changed(SERVER % "Self", SERVER % "Option<Self>"),
            ["a::Server::from_url: was `fn(&str) -> Self`, is `fn(&str) -> core::option::Option<Self>`"],
        )

    def test_what_is_another_signature(self) -> None:
        for old, new in (
            ("pub fn f(a: u8) {}", "pub fn f(a: u16) {}"),
            ("pub fn f(a: &u8) {}", "pub fn f(a: &mut u8) {}"),
            ("pub fn f() -> u8 { 0 }", "pub fn f() -> Result<u8, ()> { Ok(0) }"),
            ("pub fn f(a: [u8; 2]) {}", "pub fn f(a: [u8; 3]) {}"),
            ("pub fn f(a: impl Copy) {}", "pub fn f(a: impl Copy + Send) {}"),
            ("pub const fn f() {}", "pub fn f() {}"),
            ("pub fn f() {}", "pub unsafe fn f() {}"),
            ("pub fn f() {}", "pub async fn f() {}"),
            ('pub fn f() {}', 'pub extern "C" fn f() {}'),
            ("pub trait T { fn f(&self) -> u8; }", "pub trait T { fn f(&self) -> u16; }"),
            ("pub trait T { fn f(&self); }", "pub trait T { unsafe fn f(&self); }"),
            ("pub trait T { unsafe fn f(&self); }", "pub trait T { fn f(&self); }"),
            ("pub enum E { A } impl E { pub fn f(self) -> u8 { 0 } }", "pub enum E { A } impl E { pub fn f(self) -> i8 { 0 } }"),
            # Two types of one name, and a method of two `impl` blocks.
            ("pub mod x { pub struct S; } pub mod y { pub struct S; } pub fn f(_: x::S) {}",
             "pub mod x { pub struct S; } pub mod y { pub struct S; } pub fn f(_: y::S) {}"),
            ("pub struct W<T>(T); impl W<u8> { pub fn f() -> u8 { 0 } } impl W<u16> { pub fn f() -> u16 { 0 } }",
             "pub struct W<T>(T); impl W<u8> { pub fn f() -> u8 { 0 } } impl W<u16> { pub fn f() -> u32 { 0 } }"),
            # The same method on another type, and two that change places (review of #876).
            (W % ("u8", "u8", "i8", "i8"), W % ("u16", "u8", "i8", "i8")),
            (W % ("u8", "u8", "u16", "u8"), W % ("u8", "u8", "u16", "u16")),
            # A new path beside the old one, for the function and for its type.
            ("pub mod m { pub fn f(_: u8) {} }", "pub mod m { pub fn f(_: u16) {} } pub use m::f;"),
            ("pub mod m { pub struct S; impl S { pub fn f(_: u8) {} } }",
             "pub mod m { pub struct S; impl S { pub fn f(_: i8) {} } } pub use m::S;"),
            # A lifetime for one call of the function, or for each call of what it is given.
            ("pub fn f<'a>(_: impl FnOnce(&'a u8)) {}", "pub fn f(_: impl for<'a> FnOnce(&'a u8)) {}"),
            ("pub fn f<'a>(_: fn(&'a u8)) {}", "pub fn f(_: for<'a> fn(&'a u8)) {}"),
            ("pub fn f<'a>(_: &dyn Fn(&'a u8)) {}", "pub fn f(_: &dyn for<'a> Fn(&'a u8)) {}"),
            ("pub fn f<'a, 'b>(_: impl for<'c> FnOnce(&'a u8, &'c u8)) {}", "pub fn f<'a, 'b>(_: impl for<'c> FnOnce(&'b u8, &'c u8)) {}"),
            # Reached by another name, and behind a glob.
            ("mod p { pub fn g(_: u8) {} } pub use p::g as f;", "mod p { pub fn g(_: i8) {} } pub use p::g as f;"),
            ("mod p { pub fn f(_: u8) {} } pub use p::*;", "mod p { pub fn f(_: i8) {} } pub use p::*;"),
        ):  # fmt: skip
            self.assertEqual(len(changed(old, new)), 1, new)

    def test_what_is_none(self) -> None:
        for old, new in (
            ("pub fn f(a: u8) {}", "pub fn f(b: u8) {}"),
            ("pub fn f<'a, T>(a: &'a T) -> &'a T { a }", "pub fn f<'b, U>(a: &'b U) -> &'b U { a }"),
            ("pub fn f() {}", "pub const fn f() {}"),
            ("pub unsafe fn f() {}", "pub fn f() {}"),
            ("pub fn f(a: impl Copy + Send) {}", "pub fn f(a: impl Send + Copy) {}"),
            # A type with a new and shorter path beside its old one.
            ("pub mod m { pub struct S; } pub fn f(_: m::S) {}", "pub mod m { pub struct S; } pub use m::S; pub fn f(_: S) {}"),
            ("pub trait T { type A; type B; } pub fn f(_: &dyn T<A = u8, B = i8>) {}", "pub trait T { type A; type B; } pub fn f(_: &dyn T<B = i8, A = u8>) {}"),
            ("pub trait T { const C: usize; } pub fn f<const N: usize>(_: [u8; N]) {}", "pub trait T { const C: usize; } pub fn f<const M: usize>(_: [u8; M]) {}"),
            ("pub struct S; #[doc(hidden)] impl S { pub fn f(_: u8) {} }", "pub struct S; #[doc(hidden)] impl S { pub fn f(_: i8) {} }"),
            ('#[doc(alias = "x", hidden)] pub fn f(_: u8) {}', '#[doc(alias = "x", hidden)] pub fn f(_: i8) {}'),
            # Kept in another private module.
            ("mod p { pub struct S; } pub use p::S; pub fn f(_: S) {}", "mod q { pub struct S; } pub use q::S; pub fn f(_: S) {}"),
            # Nobody outside can name these.
            ("mod p { pub fn f(_: u8) {} }", "mod p { pub fn f(_: i8) {} }"),
            ("pub(crate) fn f(_: u8) {}", "pub(crate) fn f(_: i8) {}"),
            ("#[doc(hidden)] pub fn f(_: u8) {}", "#[doc(hidden)] pub fn f(_: i8) {}"),
            ("pub struct S; impl S { fn f(_: u8) {} }", "pub struct S; impl S { fn f(_: i8) {} }"),
            # New, and gone: the tool's own matter.
            ("pub fn f() {}", "pub fn g() {}"),
            # Two modules that export each other.
            ("pub mod x { pub use crate::y; } pub mod y { pub use crate::x; }",) * 2,
        ):  # fmt: skip
            self.assertEqual(changed(old, new), [], new)

    def test_two_methods_that_change_places(self) -> None:
        self.assertEqual(
            changed(W % ("u8", "u8", "u16", "u16"), W % ("u8", "u16", "u16", "u8")),
            ["a::W::f: was `fn(&Self) -> u16` for `a::W<u16>`, is `fn(&Self) -> u8` for `a::W<u16>`",
             "a::W::f: was `fn(&Self) -> u8` for `a::W<u8>`, is `fn(&Self) -> u16` for `a::W<u8>`"],
        )  # fmt: skip

    def test_a_change_is_told_once(self) -> None:
        item = "pub mod m { pub fn f(_: %s) {} } pub use m::f; pub use m::f as g;"
        self.assertEqual(changed(item % "u8", item % "i8"), ["a::f: was `fn(u8) -> ()`, is `fn(i8) -> ()`"])

    def test_an_abi_is_written_as_in_rust(self) -> None:
        for abi in ("C", "C-unwind", "system"):
            found = sig.Crate(documented(f'pub extern "{abi}" fn f() {{}}')).signatures()["a::f"]
            self.assertEqual([entry.text for entry in found], [f'extern "{abi}" fn() -> ()'])

    def test_every_form_of_a_type_is_written(self) -> None:
        self.assertEqual(
            [entry.text for entry in sig.Crate(documented(FORMS)).signatures()["a::all"]],
            ["fn(&'1 mut [T2], (u8,), *const u8, core::option::Option<a::m::S<'1, T2, 3>>, "
             "impl '1 + core::iter::traits::iterator::Iterator<Item = u8> + core::marker::Send, "
             "&dyn core::ops::function::Fn(u8) -> bool, fn(&str) -> !, <T2 as a::Tr>::Out, [T2; T3], "
             "alloc::boxed::Box<dyn a::Tr<Out = u8> + core::marker::Send + '1>, "
             "impl for<'4> core::ops::function::FnOnce(&'4 u8), (), &impl ?core::marker::Sized + a::Tr<Out: core::clone::Clone>) "
             "-> core::result::Result<(), core::io::error::Error>"],
        )  # fmt: skip

    def test_a_form_that_is_not_known_is_an_error(self) -> None:
        doc = documented("pub fn f(a: u8) {}")
        for form in ({"new_form": {}}, "new_form"):
            for item in doc["index"].values():
                if "function" in item["inner"]:
                    item["inner"]["function"]["sig"]["inputs"][0][1] = form
            with self.assertRaises(sig.Unreadable):
                sig.changed(doc, doc)
        with self.assertRaises(sig.Unreadable):
            sig.changed(doc, {**doc, "format_version": 0})


if __name__ == "__main__":
    unittest.main()
