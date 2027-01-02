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
// v3: complete versions only. v2 was cache-first for the shell too. v4: the worker of v3.8.3,
// which can still be at work while this one is installed, puts an old version back (`prepare`).
const CACHE_NAME = CACHE_PREFIX + "v4";

// How long a visit waits for the network when a complete version is cached.
const SHELL_WAIT_MS = 3000;

const SCOPE = new URL(self.registration.scope);
// The key of the offline version's shell, and v2's too. A share link's `?settings=`
// is for the page to read; every one gets the same shell.
const SHELL = SCOPE.href;

// Trunk's content-hashed names: `rustynes-frontend-<hash>.js`, `..._bg.wasm`.
// `.github/workflows/web.yml` checks the build against the same pattern.
const HASHED = "[\\w.-]+-[0-9a-f]{8,}(?:_bg)?\\.(?:js|wasm)(?![\\w.-])";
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

// Whether a response is the hashed file it was asked for as. The sign-in page of a
// Wi-Fi network comes with "200 OK" too, and cached under such a name it would stay.
// So would an empty 204 or a partial 206, which are `ok` as well.
function belongs(url, resp) {
    const type = resp.headers.get("content-type") || "";
    const wanted = url.endsWith(".wasm") ? /^application\/wasm\b/i : /^\w+\/(x-)?javascript\b/i;
    return resp.status === 200 && resp.type === "basic" && !resp.redirected && wanted.test(type);
}

// A hashed file from a cache. One that does not belong there counts as missing.
async function cachedFile(cache, url) {
    const hit = await cache.match(url, MATCH);
    return hit && belongs(url, hit) ? hit : null;
}

async function hasAll(cache, urls) {
    const hits = await Promise.all(urls.map((u) => cachedFile(cache, u)));
    return hits.every(Boolean);
}

// The caches of older workers, the newest first. Other projects share a GitHub
// Pages origin, so only names of ours count.
async function olderCaches() {
    const names = await caches.keys();
    return names.filter((n) => n.startsWith(CACHE_PREFIX) && n !== CACHE_NAME).reverse();
}

// For work behind the page's back: it may fail (no room, offline), and the page
// must not.
function quietly(work) {
    return work.catch((err) => console.warn("RustyNES: offline copy not updated", err));
}

// The steps that read the cache and then write it run one at a time.
let queue = Promise.resolve();
function inTurn(step) {
    const run = queue.then(step);
    queue = run.catch(() => {});
    return run;
}

// The hashed files on their way into the cache. The page and `prepare` ask for the
// same ones at the same time, and the wasm is too big to load twice.
const coming = new Map();

// A hashed file from one of our caches, else from the network. If what comes does
// not belong, it is asked for again past the browser's own cache, which may hold it.
async function findFile(url) {
    for (const name of [CACHE_NAME, ...(await olderCaches())]) {
        const hit = await cachedFile(await caches.open(name), url);
        if (hit) {
            return hit;
        }
    }
    const resp = await fetch(url);
    return belongs(url, resp) ? resp : fetch(url, { cache: "reload" });
}

// Put a hashed file into this cache, from an older one of ours or the network.
// `resp` is only ever cloned, so that everyone who asks gets a whole body.
function keep(url) {
    let file = coming.get(url);
    if (!file) {
        const resp = findFile(url);
        const stored = resp
            .then(async (r) => {
                if (!belongs(url, r)) {
                    throw new Error(url + ": not the file, status " + r.status);
                }
                await (await caches.open(CACHE_NAME)).put(url, r.clone());
            })
            .finally(() => coming.delete(url));
        file = { resp, stored };
        coming.set(url, file);
    }
    return file;
}

async function hashedFile(url, event) {
    try {
        const hit = await cachedFile(await caches.open(CACHE_NAME), url);
        if (hit) {
            return hit;
        }
        const file = keep(url);
        event.waitUntil(quietly(file.stored));
        return (await file.resp).clone();
    } catch (err) {
        // Offline, or the cache storage itself fails.
        return fetch(event.request);
    }
}

// Make a version the offline one, once all of its files are here. This does not
// wait for the page to ask for them: a browser may take a script it has just used
// from its own memory, and the worker never hears of it.
//
// Not over one that was asked for later (v3.8.4): an answer that took its time can come
// after the next visit has made a newer version ready, and it put the older one back.
let asked = 0;
let ready = 0;
async function prepare({ resp, html, turn }) {
    if (html === null || !isShell(html)) {
        return;
    }
    if (turn < ready) {
        return; // its files are not wanted any more either
    }
    const cache = await caches.open(CACHE_NAME);
    const files = filesOf(html);
    await Promise.all(
        files.map(async (url) => (await cachedFile(cache, url)) || keep(url).stored)
    );
    await inTurn(async () => {
        // A newer worker has taken over, and numbers its own visits. Not every browser says so.
        if (self.serviceWorker?.state === "redundant") {
            return;
        }
        // Another visit may have tidied up meanwhile. It prepares its own version.
        if (turn > ready && (await hasAll(cache, files))) {
            await cache.put(SHELL, resp);
            ready = turn;
        }
    });
}

// What a visit starts with. Drops the files the offline version does not name and
// the caches of older workers; only once this cache has a complete version, for
// until then theirs is the one for offline use. Then finds that version. This is
// the only place that deletes: never when a version changes, as a page just given
// the one before may still be asking for its files.
function tidyAndFindShell() {
    return inTurn(async () => {
        const cache = await caches.open(CACHE_NAME);
        const shell = await cache.match(SHELL, MATCH);
        if (shell) {
            const named = new Set([SHELL, ...filesOf(await shell.clone().text())]);
            const stale = (await cache.keys()).filter((req) => !named.has(req.url));
            await Promise.all(stale.map((req) => cache.delete(req)));
            await Promise.all((await olderCaches()).map((name) => caches.delete(name)));
            return shell;
        }
        for (const name of await olderCaches()) {
            const old = await caches.open(name);
            // v2 kept the page under each address it was visited by.
            for (const key of [SHELL, SHELL + "index.html"]) {
                const page = await old.match(key, MATCH);
                if (page) {
                    const html = await page.clone().text();
                    if (isShell(html) && (await hasAll(old, filesOf(html)))) {
                        return page;
                    }
                }
            }
        }
        return null;
    });
}

// The shell from the server. "no-cache" asks it every time: GitHub Pages lets the
// browser keep the page for ten minutes, which would be ten minutes of the old one.
// A redirect is for the browser to follow (`visit`).
async function fetchShell() {
    const turn = ++asked;
    const resp = await fetch(SHELL, { cache: "no-cache", redirect: "manual" });
    return { resp, html: resp.status === 200 ? await resp.clone().text() : null, turn };
}

// The shell of a host that sends the bare address to index.html. A redirect to
// anywhere else leads to a page that is not ours to keep. The answer to a redirected
// request may not start a visit, so the page goes into a response of its own.
async function fetchRedirectedShell() {
    const turn = ++asked;
    const resp = await fetch(SHELL, { cache: "no-cache" });
    if (resp.status !== 200 || resp.url !== SHELL + "index.html") {
        return { resp, html: null, turn };
    }
    const html = await resp.text();
    // With the host's headers: a policy it sends is the offline page's too. Not those
    // about the bytes on the way, which were unpacked above.
    const headers = new Headers(resp.headers);
    for (const name of ["content-encoding", "content-length", "transfer-encoding"]) {
        headers.delete(name);
    }
    if (!headers.has("content-type")) {
        headers.set("content-type", "text/html");
    }
    return { resp: new Response(html, { headers }), html, turn };
}

// The version a fetched shell stands for, made ready for offline use.
async function prepareFrom(fromNetwork) {
    const got = await fromNetwork;
    await prepare(got.resp.type === "opaqueredirect" ? await fetchRedirectedShell() : got);
}

// The answer, or null if it takes longer than a visitor should wait.
function soon(answer) {
    return Promise.race([
        answer,
        new Promise((resolve) => setTimeout(resolve, SHELL_WAIT_MS, null)),
    ]);
}

async function visit(event) {
    const fromNetwork = fetchShell();
    fromNetwork.catch(() => {}); // Awaited below, after the cache has been read.
    const cached = (await quietly(tidyAndFindShell())) || null;
    let got = null;
    try {
        got = await (cached === null ? fromNetwork : soon(fromNetwork));
    } catch (err) {
        // Offline.
    }
    if (got !== null && got.resp.type === "opaqueredirect") {
        // The address as asked, with its query: a host may redirect the bare one to
        // /index.html, and that visit must not be sent there again. Past the browser's
        // own cache, as in `fetchShell`, and with the page read: headers alone can
        // arrive long before it.
        event.waitUntil(quietly(prepareFrom(fromNetwork)));
        try {
            const asked = fetch(event.request.url, { cache: "no-cache", redirect: "manual" })
                .then(async (resp) => {
                    await resp.clone().text();
                    return resp;
                });
            asked.catch(() => {}); // It may fail after the wait is over.
            if (cached === null) {
                return await asked;
            }
            // index.html itself answers here: too slow or an error is as below.
            const resp = await soon(asked);
            const fine = resp !== null && (resp.type === "opaqueredirect" || resp.status === 200);
            return fine ? resp : cached;
        } catch (err) {
            // The connection went between the two requests.
            return cached === null ? Response.error() : cached;
        }
    }
    if (got !== null && got.html !== null) {
        const copy = { resp: got.resp.clone(), html: got.html, turn: got.turn };
        event.waitUntil(quietly(prepare(copy)));
        return got.resp;
    }
    if (cached !== null) {
        // Too slow, offline, or an error from the server. If the page still
        // arrives, get that version ready for the next visit.
        event.waitUntil(quietly(prepareFrom(fromNetwork)));
        return cached;
    }
    return got === null ? Response.error() : got.resp;
}

// Get the current version ready now, so that offline play works from here on. It is
// not a condition: a worker that cannot still has to replace an older one, whose
// cache it goes on using until the next visit completes a version.
self.addEventListener("install", (event) => {
    self.skipWaiting();
    event.waitUntil(quietly(prepareFrom(fetchShell())));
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
        event.respondWith(hashedFile(SCOPE.href + name, event));
    }
});
