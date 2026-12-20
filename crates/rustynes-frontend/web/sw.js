// RustyNES PWA service worker (v1.7.0; v3.8.0: a visit runs the current version).
//
// Makes the web version installable and playable offline. It answers two kinds of
// request and leaves every other one to the browser:
//
// - The app page ("the shell"): from the network, so that the first visit after a
//   deploy runs what was deployed. If that takes longer than SHELL_WAIT_MS or
//   fails, the last complete version is used.
// - The script and the wasm that Trunk names after their content: from the cache.
//   A name never stands for two contents, so they cannot be out of date.
//
// A version counts as complete, and replaces the one before, only when every file
// its shell names is cached. A visit broken off halfway would otherwise leave a new
// shell without its wasm, and nothing to play offline.
//
// The icons, the manifest, the handbook and the API documentation keep their names
// from version to version. They are not cached here, so an old one is never served
// next to a new page. ROMs come from the local disk and are never fetched, so
// nothing proprietary is cached.
//
// Bump CACHE_NAME when the layout of the cache changes. A deploy does not need it.

"use strict";

const CACHE_PREFIX = "rustynes-shell-";
// v3: complete versions only. v2 was cache-first for the shell too.
const CACHE_NAME = CACHE_PREFIX + "v3";

// How long a visit waits for the network when a complete version is cached.
const SHELL_WAIT_MS = 3000;

const SCOPE = new URL(self.registration.scope);
// Keys in the cache. The bare scope URL is also v2's key for its shell. A share
// link's `?settings=` is for the page to read; every one gets the same shell.
const SHELL = SCOPE.href;
const PREVIOUS = SCOPE.href + "?previous";
const PENDING = SCOPE.href + "?pending";

// Trunk's content-hashed names: `rustynes-frontend-<hash>.js`, `..._bg.wasm`.
// `.github/workflows/web.yml` checks the build against the same pattern.
const HASHED = "[\\w.-]+-[0-9a-f]{8,}(?:_bg)?\\.(?:js|wasm)";
const HASHED_NAME = new RegExp("^" + HASHED + "$");

const MATCH = { ignoreVary: true };

// The URLs of the hashed files a shell names.
function filesOf(html) {
    const names = new Set(html.match(new RegExp(HASHED, "g")) || []);
    return [...names].map((name) => new URL(name, SCOPE).href);
}

// Whether this is a page of ours that can be kept: it names a script and a wasm.
function isShell(html) {
    const files = filesOf(html);
    return files.some((f) => f.endsWith(".js")) && files.some((f) => f.endsWith(".wasm"));
}

function page(html) {
    return new Response(html, { headers: { "content-type": "text/html; charset=utf-8" } });
}

async function read(cache, key) {
    const hit = await cache.match(key, MATCH);
    return hit ? hit.text() : null;
}

async function hasAll(cache, urls) {
    const hits = await Promise.all(urls.map((u) => cache.match(u, MATCH)));
    return hits.every(Boolean);
}

// The steps below read the cache and then write it, so they run one at a time.
let queue = Promise.resolve();
function inTurn(step) {
    const run = queue.then(step);
    queue = run.catch(() => {});
    return run;
}

// Note a shell from the network as the version to change to.
function stage(html) {
    return inTurn(async () => {
        const cache = await caches.open(CACHE_NAME);
        if ((await read(cache, SHELL)) === html) {
            await cache.delete(PENDING);
        } else {
            await cache.put(PENDING, page(html));
        }
    });
}

// Change to the noted version if all of its files are here. The one before is kept
// for a page that was just given it and still has to ask for its files.
function commit() {
    return inTurn(async () => {
        const cache = await caches.open(CACHE_NAME);
        const html = await read(cache, PENDING);
        if (html === null || !(await hasAll(cache, filesOf(html)))) {
            return;
        }
        const old = await read(cache, SHELL);
        if (old !== null) {
            await cache.put(PREVIOUS, page(old));
        }
        await cache.put(SHELL, page(html));
        await cache.delete(PENDING);
    });
}

// Fetch what the cache lacks of a shell's files, then change to it.
async function complete(html) {
    const cache = await caches.open(CACHE_NAME);
    for (const url of filesOf(html)) {
        if (!(await cache.match(url, MATCH))) {
            await cache.add(url);
        }
    }
    await commit();
}

// Drop the files no kept version names, and the caches of older workers. Only once
// this cache has a complete version: until then theirs is the one for offline use.
// Other projects share a GitHub Pages origin, so only our own caches are touched.
function retire() {
    return inTurn(async () => {
        const cache = await caches.open(CACHE_NAME);
        if ((await read(cache, SHELL)) === null) {
            return;
        }
        const keep = new Set([SHELL, PREVIOUS, PENDING]);
        for (const key of [SHELL, PREVIOUS, PENDING]) {
            filesOf((await read(cache, key)) || "").forEach((f) => keep.add(f));
        }
        for (const req of await cache.keys()) {
            if (!keep.has(req.url)) {
                await cache.delete(req);
            }
        }
        for (const name of await caches.keys()) {
            if (name.startsWith(CACHE_PREFIX) && name !== CACHE_NAME) {
                await caches.delete(name);
            }
        }
    });
}

// The last complete version's shell, if need be from an older worker's cache.
async function cachedShell() {
    const names = (await caches.keys()).filter(
        (n) => n.startsWith(CACHE_PREFIX) && n !== CACHE_NAME
    );
    for (const name of [CACHE_NAME, ...names]) {
        const cache = await caches.open(name);
        const html = await read(cache, SHELL);
        if (html !== null && isShell(html) && (await hasAll(cache, filesOf(html)))) {
            return html;
        }
    }
    return null;
}

// The shell from the server. "no-cache" asks it every time: GitHub Pages lets the
// browser keep the page for ten minutes, which would be ten minutes of the old one.
async function fetchShell() {
    const resp = await fetch(SHELL, { cache: "no-cache" });
    return { resp, html: resp.ok ? await resp.clone().text() : null };
}

async function visit(event) {
    const fromNetwork = fetchShell();
    fromNetwork.catch(() => {}); // Awaited below, after the cache has been read.
    const cached = await cachedShell();
    let timer;
    const bound = new Promise((resolve) => {
        timer = setTimeout(resolve, SHELL_WAIT_MS, null);
    });
    let got = null;
    try {
        got = await (cached === null ? fromNetwork : Promise.race([fromNetwork, bound]));
    } catch (err) {
        // Offline.
    }
    clearTimeout(timer);

    if (got !== null && got.html !== null) {
        if (isShell(got.html)) {
            // The page now asks for its files, and the last to arrive commits. A
            // full disk must not keep the page from being shown.
            await stage(got.html).catch(() => {});
            event.waitUntil(commit().then(retire).catch(() => {}));
        }
        // Not a shell we know how to keep: still what the server has now.
        return page(got.html);
    }
    if (cached !== null) {
        // Too slow, offline, or an error from the server. If the page still
        // arrives, get that version ready for the next visit.
        event.waitUntil(
            fromNetwork
                .then(async ({ html }) => {
                    if (html !== null && isShell(html)) {
                        await stage(html);
                        await complete(html);
                    }
                })
                .catch(() => {})
        );
        return page(cached);
    }
    return got === null ? Response.error() : got.resp;
}

async function hashedFile(event) {
    const url = event.request.url;
    const hit = await caches.match(url, MATCH);
    if (hit) {
        return hit;
    }
    const resp = await fetch(event.request);
    if (resp.ok) {
        const copy = resp.clone();
        event.waitUntil(
            caches
                .open(CACHE_NAME)
                .then((cache) => cache.put(url, copy))
                .then(commit)
                .catch(() => {})
        );
    }
    return resp;
}

// Get the current version ready now, so that offline play works from here on. It is
// not a condition: a worker that cannot (no room, a broken connection) still has to
// replace an older one, whose cache it goes on using.
self.addEventListener("install", (event) => {
    self.skipWaiting();
    event.waitUntil(
        fetchShell()
            .then(async ({ html }) => {
                if (html !== null && isShell(html)) {
                    await stage(html);
                    await complete(html);
                }
            })
            .catch(() => {})
    );
});

self.addEventListener("activate", (event) => {
    event.waitUntil(self.clients.claim());
});

self.addEventListener("fetch", (event) => {
    const req = event.request;
    const url = new URL(req.url);
    if (
        req.method !== "GET" ||
        url.origin !== SCOPE.origin ||
        !url.pathname.startsWith(SCOPE.pathname)
    ) {
        return;
    }
    const name = url.pathname.slice(SCOPE.pathname.length);
    if (req.mode === "navigate" && (name === "" || name === "index.html")) {
        event.respondWith(visit(event));
    } else if (HASHED_NAME.test(name)) {
        event.respondWith(hashedFile(event));
    }
});
