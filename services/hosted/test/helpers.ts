// SPDX-License-Identifier: GPL-3.0-or-later
//
// Test helpers: a signalling client over a real WebSocket into the lobby
// Durable Object, and polling waits (the runtime delivers frames
// asynchronously, so a test waits for a condition rather than sleeping a guess).

import { vi } from "vitest";
import { CLIENT_IP_HEADER } from "../src/env";

/** The close a socket received: its code and reason. */
export interface Closed {
  code: number;
  reason: string;
}

/** Anything with a close signal: a lobby or a spectate test client. */
export interface Closable {
  closed: () => boolean;
  /** Settles on the socket's `close` event, with its code and reason. */
  whenClosed: Promise<Closed>;
}

export interface TestClient extends Closable {
  ws: WebSocket;
  inbox: string[];
  send: (text: string) => void;
}

/**
 * The close signal of `ws`: a flag for polling and a promise for waiting on
 * the event itself. Register it before anything can close the socket.
 */
export function closeSignal(ws: WebSocket): Closable {
  let closed = false;
  const whenClosed = new Promise<Closed>((resolve) => {
    ws.addEventListener(
      "close",
      (e) => {
        closed = true;
        resolve({ code: e.code, reason: e.reason });
      },
      { once: true },
    );
  });
  return { closed: () => closed, whenClosed };
}

export function wrap(ws: WebSocket): TestClient {
  ws.accept();
  const inbox: string[] = [];
  ws.addEventListener("message", (e) => {
    inbox.push(String(e.data));
  });
  return { ws, inbox, ...closeSignal(ws), send: (t) => ws.send(t) };
}

/** Open a socket straight into a lobby object (bypassing the router). */
export async function connectStub(stub: DurableObjectStub, ip: string): Promise<TestClient> {
  const resp = await stub.fetch("https://lobby.internal/signal", {
    headers: { Upgrade: "websocket", [CLIENT_IP_HEADER]: ip },
  });
  if (resp.status !== 101 || !resp.webSocket) throw new Error(`upgrade refused: ${resp.status}`);
  return wrap(resp.webSocket);
}

export async function waitFor(cond: () => boolean, what: string, timeoutMs = 2000): Promise<void> {
  const start = Date.now();
  while (!cond()) {
    if (Date.now() - start > timeoutMs) throw new Error(`timed out waiting for ${what}`);
    await new Promise((r) => setTimeout(r, 2));
  }
}

export const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

/**
 * The bound on waiting for a server-side close. Generous on purpose: the wait
 * ends on the `close` event itself, so a healthy run never comes near it, and
 * it only decides how long a genuinely missing close takes to fail. A fixed
 * 2-second poll here flaked on loaded CI runners (#699, #710).
 */
export const CLOSE_BOUND_MS = 15_000;

/** Wait for the socket's `close` event, failing after `timeoutMs`. */
export async function waitForClose(c: Closable, what: string, timeoutMs = CLOSE_BOUND_MS): Promise<Closed> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const timeout = new Promise<never>((_, reject) => {
    timer = setTimeout(() => reject(new Error(`timed out after ${timeoutMs} ms waiting for ${what}`)), timeoutMs);
  });
  try {
    return await Promise.race([c.whenClosed, timeout]);
  } finally {
    clearTimeout(timer);
  }
}

/**
 * Make every digest take a turn of the event loop. The local runtime answers
 * one so quickly that no other request gets in, which would hide a read and a
 * write that a crypto call separates; nothing promises that in production.
 * Undone by `vi.restoreAllMocks`.
 */
export function slowDigests(): void {
  const digest = crypto.subtle.digest.bind(crypto.subtle);
  vi.spyOn(crypto.subtle, "digest").mockImplementation(async (algorithm, data) => {
    await sleep(1 + Math.random() * 3);
    return digest(algorithm, data);
  });
}
