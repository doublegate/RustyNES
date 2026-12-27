// SPDX-License-Identifier: GPL-3.0-or-later
//
// The browser's audio thread (`wasm_audio.rs`, which embeds this file and loads it
// from a Blob URL). In: a Float32Array of samples to play, or a number to throw
// away what is waiting. Out, about every 2048 samples: [samples waiting,
// callbacks that ran out, samples dropped because the ring was full, the last
// such number or 0]. By that number the page knows a report from before it.
class NesAudioProcessor extends AudioWorkletProcessor {
  constructor() {
    super();
    this.cap = Math.max(8192, Math.floor(sampleRate * 0.5));
    this.ring = new Float32Array(this.cap);
    this.clear(0);
    this.sinceReport = 0;
    this.port.onmessage = (e) => {
      const d = e.data;
      if (typeof d === "number") {
        this.clear(d);
        return;
      }
      if (!(d instanceof Float32Array)) return;
      for (let i = 0; i < d.length; i++) {
        if (this.count < this.cap) {
          this.ring[this.head] = d[i];
          this.head++; if (this.head === this.cap) this.head = 0;
          this.count++;
        } else {
          this.dropped++;
        }
      }
    };
  }
  clear(generation) {
    this.generation = generation;
    this.head = 0; this.tail = 0; this.count = 0;
    this.underruns = 0; this.dropped = 0;
  }
  process(inputs, outputs) {
    const out = outputs[0][0];
    if (!out) return true;
    let under = false;
    for (let i = 0; i < out.length; i++) {
      if (this.count > 0) {
        out[i] = this.ring[this.tail];
        this.tail++; if (this.tail === this.cap) this.tail = 0;
        this.count--;
      } else {
        out[i] = 0; under = true;
      }
    }
    if (under) this.underruns++;
    this.sinceReport += out.length;
    if (this.sinceReport >= 2048) {
      this.sinceReport = 0;
      this.port.postMessage(Float64Array.of(this.count, this.underruns, this.dropped, this.generation));
    }
    return true;
  }
}
registerProcessor('nes-audio', NesAudioProcessor);
