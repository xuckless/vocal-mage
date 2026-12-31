// The page owns the audio devices: these two move samples between them and the main thread.
registerProcessor(
  'capture',
  class extends AudioWorkletProcessor {
    process([input]) {
      if (input.length) this.port.postMessage(input[0].slice());
      return true;
    }
  },
);

registerProcessor(
  'playback',
  class extends AudioWorkletProcessor {
    constructor() {
      super();
      this.queue = [];
      // null flushes: the user has started talking.
      this.port.onmessage = ({ data }) => (data ? this.queue.push(data) : (this.queue.length = 0));
    }

    process(_, [[out]]) {
      for (let at = 0; at < out.length && this.queue.length; ) {
        const head = this.queue[0];
        const n = Math.min(head.length, out.length - at);
        out.set(head.subarray(0, n), at);
        at += n;
        if (n === head.length) this.queue.shift();
        else this.queue[0] = head.subarray(n);
      }
      return true;
    }
  },
);
