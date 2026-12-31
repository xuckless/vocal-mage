// Hands the microphone over in 50 ms pieces; the native 128-sample blocks would flood IPC.
registerProcessor(
  "mic",
  class extends AudioWorkletProcessor {
    chunk = new Float32Array(Math.round(sampleRate / 20));
    filled = 0;

    process([[input]]) {
      for (const sample of input ?? []) {
        this.chunk[this.filled++] = sample;
        if (this.filled === this.chunk.length) {
          this.port.postMessage(this.chunk);
          this.filled = 0;
        }
      }
      return true;
    }
  },
);
