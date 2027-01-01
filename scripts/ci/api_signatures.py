#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2027 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""What the public functions of a crate take and return, from rustdoc's JSON.

`cargo semver-checks` 0.52.0 has no lint for a parameter or a return value of another type
(only for their number, for `()` and for the receiver), so `-> Self` could become
`-> Option<Self>` and pass (found in the review of #868). This compares the text of every public
function, method and trait method between the two JSON files that the tool has built anyway.

What it does not see: types of fields, constants and aliases; bounds of generic parameters,
unless they stand in the type as `impl Trait`; the methods of a trait's `impl`; code for another
target than the one the tool builds for, so nothing that is for the browser only; and what a
function does. A function that is gone is the tool's own matter. Another text need not break a
caller (a parameter that takes more than before); such a case goes into `ACCEPTED`.
"""

from __future__ import annotations

from collections import defaultdict


class Unreadable(Exception):
    """The JSON has a form that is not known here."""


def kind(value: dict) -> tuple[str, object]:
    (name, inner), = value.items()
    return name, inner


class Crate:
    """One crate's JSON: where its public items can be reached, and how a type is written."""

    def __init__(self, doc: dict) -> None:
        self.index = {str(k): v for k, v in doc["index"].items()}
        self.paths = {str(k): v["path"] for k, v in doc["paths"].items()}
        self.public: dict[str, set[str]] = defaultdict(set)
        root = self.index[str(doc["root"])]
        self.items(root["inner"]["module"]["items"], (root["name"],), (str(doc["root"]),))
        # A type of this crate goes by its shortest public path, wherever it is kept.
        self.names = {i: min(p, key=lambda x: (x.count("::"), x)) for i, p in self.public.items()}

    def items(self, idents: list[int], here: tuple[str, ...], inside: tuple[str, ...]) -> None:
        """Note every path on which these items of a module can be reached. `inside` are the
        modules on the way, because one may export another that exports it."""
        for ident in map(str, idents):
            item = self.index.get(ident)
            if item is None or item["visibility"] != "public" or hidden(item):
                continue
            what, inner = kind(item["inner"])
            if what == "use":
                target = self.index.get(str(inner["id"]))
                if target is None or target["crate_id"] != item["crate_id"] or hidden(target):
                    continue
                if inner["is_glob"]:
                    if "module" in target["inner"] and str(target["id"]) not in inside:
                        self.items(target["inner"]["module"]["items"], here, (*inside, str(target["id"])))
                    continue
                name, ident, what = inner["name"], str(target["id"]), kind(target["inner"])[0]
            else:
                name = item["name"]
            if name is None:
                continue
            self.public[ident].add("::".join((*here, name)))
            if what == "module" and ident not in inside:
                self.items(self.index[ident]["inner"]["module"]["items"], (*here, name), (*inside, ident))

    def signatures(self) -> dict[str, list[str]]:
        """Every public function by its path. A method can stand in several `impl` blocks."""
        found: dict[str, list[str]] = defaultdict(list)
        for ident, path in self.names.items():
            what, inner = kind(self.index[ident]["inner"])
            if what == "function":
                found[path].append(self.function(inner, {}, free=True))
            elif what == "trait":
                own = self.renamed(inner["generics"], {})
                self.methods(inner["items"], path, own, found, trait=True)
            elif what in ("struct", "enum", "union"):
                for block in (self.index[str(i)]["inner"]["impl"] for i in inner["impls"]):
                    if block["trait"] is None:
                        own = self.renamed(block["generics"], {})
                        self.methods(block["items"], path, own, found, trait=False)
        return found

    def methods(self, idents: list[int], path: str, own: dict, found: dict, *, trait: bool) -> None:
        for item in (self.index[str(i)] for i in idents):
            what, inner = kind(item["inner"])
            # A trait's items have no visibility of their own.
            if what == "function" and (trait or item["visibility"] == "public") and not hidden(item):
                found[f"{path}::{item['name']}"].append(self.function(inner, own, free=not trait))

    def renamed(self, generics: dict, outer: dict[str, str]) -> dict[str, str]:
        """Generic parameters by their place, so that another name for one is no change."""
        names = dict(outer)
        for param in generics["params"]:
            synthetic = "type" in param["kind"] and param["kind"]["type"]["is_synthetic"]
            if not synthetic:
                mark = "'" if param["name"].startswith("'") else "T"
                names[param["name"]] = f"{mark}{len(names) + 1}"
        return names

    def function(self, inner: dict, outer: dict[str, str], *, free: bool) -> str:
        """The signature. `free`: nobody else implements it, so a promise more is no break."""
        names = self.renamed(inner["generics"], outer)
        header, sig = inner["header"], inner["sig"]
        words = [w for w in ("const", "async", "unsafe") if header[f"is_{w}"]]
        if not free and not header["is_unsafe"]:
            words.append("safe")
        abi = header["abi"]
        if abi != "Rust":
            words.append(f"extern {abi}")
        takes = [self.type(t, names) for _, t in sig["inputs"]] + ["..."] * sig["is_c_variadic"]
        gives = self.type(sig["output"], names) if sig["output"] else "()"
        return f"{' '.join([*words, 'fn'])}({', '.join(takes)}) -> {gives}"

    def name(self, ref: dict) -> str:
        ident = str(ref["id"])
        return self.names.get(ident) or "::".join(self.paths.get(ident, [])) or ref["path"]

    def type(self, value: dict | str, names: dict[str, str]) -> str:
        """A type as text. A kind that is not known here is an error, never left out."""
        if value == "infer":
            return "_"
        what, x = kind(value)
        sub = lambda t: self.type(t, names)  # noqa: E731
        life = lambda n: f"{names.get(n, n)} " if n else ""  # noqa: E731
        if what == "primitive":
            return {"never": "!"}.get(x, x)
        if what == "generic":
            return names.get(x, x)
        if what == "resolved_path":
            return self.name(x) + self.args(x["args"], names)
        if what == "borrowed_ref":
            return f"&{life(x['lifetime'])}{'mut ' if x['is_mutable'] else ''}{sub(x['type'])}"
        if what == "raw_pointer":
            return f"*{'mut' if x['is_mutable'] else 'const'} {sub(x['type'])}"
        if what == "tuple":
            return f"({', '.join(map(sub, x))}{',' if len(x) == 1 else ''})"
        if what == "slice":
            return f"[{sub(x)}]"
        if what == "array":
            return f"[{sub(x['type'])}; {names.get(x['len'], x['len'])}]"
        if what == "impl_trait":
            return f"impl {self.bounds(x, names)}"
        if what == "dyn_trait":
            bounds = [self.trait(t["trait"], t["generic_params"], names) for t in x["traits"]]
            return f"dyn {' + '.join(sorted(bounds) + ([life(x['lifetime']).strip()] if x['lifetime'] else []))}"
        if what == "qualified_path":
            of = f" as {self.name(x['trait'])}{self.args(x['trait']['args'], names)}" if x["trait"] else ""
            return f"<{sub(x['self_type'])}{of}>::{x['name']}{self.args(x['args'], names)}"
        if what == "function_pointer":
            return self.function({**x, "generics": {"params": x["generic_params"]}}, names, free=True)
        raise Unreadable(f"a type of the kind `{what}`")

    def bounds(self, bounds: list[dict], names: dict[str, str]) -> str:
        found = []
        for what, x in map(kind, bounds):
            if what == "trait_bound":
                mark = {"none": "", "maybe": "?", "maybe_const": "~const "}[x["modifier"]]
                found.append(mark + self.trait(x["trait"], x["generic_params"], names))
            elif what == "outlives":
                found.append(names.get(x, x))
            elif what == "use":
                found.append(f"use<{', '.join(names.get(n, n) for _, n in map(kind, x))}>")
            else:
                raise Unreadable(f"a bound of the kind `{what}`")
        return " + ".join(sorted(found))

    def trait(self, ref: dict, params: list[dict], names: dict[str, str]) -> str:
        names = self.renamed({"params": params}, names)
        return self.name(ref) + self.args(ref["args"], names)

    def args(self, args: dict | str | None, names: dict[str, str]) -> str:
        if args is None:
            return ""
        what, x = kind(args) if isinstance(args, dict) else (args, None)
        if what == "parenthesized":
            gives = f" -> {self.type(x['output'], names)}" if x["output"] else ""
            return f"({', '.join(self.type(t, names) for t in x['inputs'])}){gives}"
        if what != "angle_bracketed":
            raise Unreadable(f"arguments of the kind `{what}`")
        found = []
        for arg in x["args"]:
            if arg == "infer":
                found.append("_")
                continue
            which, a = kind(arg)
            if which == "const":
                found.append(names.get(a["expr"], a["expr"]))
            else:
                found.append(names.get(a, a) if which == "lifetime" else self.type(a, names))
        for c in x["constraints"]:
            which, a = kind(c["binding"])
            if which == "constraint":
                is_ = f": {self.bounds(a, names)}"
            else:
                term, t = kind(a)
                is_ = f" = {self.type(t, names) if term == 'type' else t['expr']}"
            found.append(c["name"] + self.args(c["args"], names) + is_)
        return f"<{', '.join(found)}>" if found else ""


def hidden(item: dict) -> bool:
    """`#[doc(hidden)]`: reachable, and said to be nobody's business."""
    return any("doc(hidden)" in (a if isinstance(a, str) else str(a.get("other", ""))) for a in item["attrs"])


def without_promise(signature: str) -> str:
    """A function that became `const`, or safe to call, serves every caller it had."""
    words, _, rest = signature.partition("fn(")
    return " ".join(w for w in words.split() if w not in ("const", "unsafe")) + " fn(" + rest


def serves(new: str, old: str) -> bool:
    """Whether a caller of `old` can go on with `new`."""
    had, has = old.partition("fn(")[0].split(), new.partition("fn(")[0].split()
    if without_promise(new) != without_promise(old):
        return False
    return ("const" in has or "const" not in had) and ("unsafe" not in has or "unsafe" in had)


def changed(before: dict, now: dict) -> tuple[int, list[str]]:
    """How many public functions both have, and each that has another signature now."""
    if before["format_version"] != now["format_version"]:
        raise Unreadable("the two files are of different versions of rustdoc's format")
    old, new = Crate(before).signatures(), Crate(now).signatures()
    found = []
    for path in sorted(old.keys() & new.keys()):
        lost = [s for s in old[path] if not any(serves(n, s) for n in new[path])]
        added = [n for n in new[path] if n not in old[path]]
        found += [f"{path}: was `{s}`, is `{'` or `'.join(added or new[path])}`" for s in sorted(set(lost))]
    return len(old.keys() & new.keys()), found
