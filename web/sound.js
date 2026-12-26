// Plays the sound that the worker sends, on the browser's audio thread. When the phone cannot keep
// up there are pauses, not noise.

const LEAD = 48 * 60; // 60 ms

class Speaker extends AudioWorkletProcessor {
  constructor() {
    super();
    this.chunks = [];
    this.at = 0; // in the first chunk
    this.waiting = 0;
    this.playing = false;
    this.last = [0, 0];
    this.port.onmessage = ({ data: { port } }) => {
      port.onmessage = ({ data }) => this.push(new Int16Array(data));
    };
  }

  push(samples) {
    this.chunks.push(samples);
    this.waiting += samples.length / 2;
    // Too far behind, for example after the page was asleep.
    if (this.waiting > 4 * LEAD) while (this.waiting > LEAD) this.next();
    this.playing ||= this.waiting >= LEAD;
  }

  next() {
    const [chunk] = this.chunks;
    const pair = [chunk[this.at] / 32768, chunk[this.at + 1] / 32768];
    this.waiting--;
    this.at += 2;
    if (this.at >= chunk.length) {
      this.chunks.shift();
      this.at = 0;
    }
    return pair;
  }

  process(_, [[left, right]]) {
    for (let i = 0; i < left.length; i++) {
      this.playing &&= this.waiting > 0;
      this.last = this.playing ? this.next() : this.last.map(v => v * 0.99);
      left[i] = this.last[0];
      if (right) right[i] = this.last[1];
    }
    return true;
  }
}
registerProcessor('speaker', Speaker);

// Sends the worker what a microphone hears, mixed to one channel and in pieces of about 10 ms.
class Listener extends AudioWorkletProcessor {
  constructor() {
    super();
    this.piece = new Float32Array(512);
    this.at = 0;
    this.port.onmessage = ({ data: { port } }) => { this.to = port; };
  }

  process([channels]) {
    const length = channels[0]?.length ?? 0;
    for (let i = 0; i < length; i++) {
      this.piece[this.at++] = channels.reduce((sum, channel) => sum + channel[i], 0) / channels.length;
      if (this.at < this.piece.length) continue;
      this.to?.postMessage(this.piece.slice().buffer);
      this.at = 0;
    }
    return true;
  }
}
registerProcessor('listener', Listener);
