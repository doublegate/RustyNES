// SPDX-License-Identifier: GPL-3.0-or-later
//
// The browser build's audio thread (crates/rustynes-frontend/src/
// wasm_audio_worklet.js), run without a browser: the three globals its scope has
// are supplied, and its messages are handed over by hand.

import { beforeAll, describe, expect, it } from "vitest";

interface Processor {
  port: { onmessage: (e: { data: unknown }) => void; sent: number[][] };
  process(inputs: unknown, outputs: Float32Array[][]): boolean;
}

const RATE = 48_000;
const RING = RATE / 2;
let make: () => Processor;

beforeAll(async () => {
  const g = globalThis as Record<string, unknown>;
  g.sampleRate = RATE;
  g.AudioWorkletProcessor = class {
    port = {
      sent: [] as number[][],
      postMessage(m: Float64Array) {
        this.sent.push([...m]);
      },
    };
  };
  g.registerProcessor = (_name: string, Class: new () => Processor) => {
    make = () => new Class();
  };
  // @ts-expect-error -- a plain script without type declarations
  await import("../../../crates/rustynes-frontend/src/wasm_audio_worklet.js");
});

/** Play `n` samples and return them. */
function play(p: Processor, n: number): number[] {
  const out = new Float32Array(n);
  p.process([], [[out]]);
  return [...out];
}

const send = (p: Processor, data: unknown) => p.port.onmessage({ data });

describe("the audio worklet", () => {
  it("plays what it is sent, in order, then silence", () => {
    const p = make();
    send(p, Float32Array.of(1, 2, 3));
    expect(play(p, 2)).toEqual([1, 2]);
    expect(play(p, 3)).toEqual([3, 0, 0]);
  });

  it("plays none of the last game's sound after a clear, and all of the next's", () => {
    const p = make();
    send(p, new Float32Array(5000).fill(0.5));
    play(p, 128);
    send(p, "clear");
    send(p, Float32Array.of(-1, -2));
    expect(play(p, 4)).toEqual([-1, -2, 0, 0]);
  });

  it("counts the samples a full ring drops, from zero again after a clear", () => {
    const p = make();
    send(p, new Float32Array(RING + 700));
    play(p, 2048);
    expect(p.port.sent.at(-1)).toEqual([RING - 2048, 0, 700]);
    send(p, "clear");
    play(p, 2048);
    expect(p.port.sent.at(-1)).toEqual([0, 1, 0]);
  });
});
