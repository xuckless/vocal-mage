'use strict';
const { existsSync } = require('node:fs');
const { join } = require('node:path');
const { setImmediate, setTimeout } = require('node:timers/promises');

const target = `${process.platform}-${process.arch}`;
const local = join(__dirname, 'npm', target, 'addon.node');
const native = require(existsSync(local) ? local : `vocal-mage-${target}`);

const dispose = Symbol.dispose ?? Symbol.for('nodejs.dispose');
const MAX_POLL_MS = 10;

class Session {
  #handle;

  constructor(handle) {
    this.#handle = handle;
  }

  push(data) {
    native.push(this.#handle, data);
  }

  finish() {
    native.finish(this.#handle);
  }

  cancel() {
    native.cancel(this.#handle);
  }

  close() {
    if (!this.#handle) return;
    native.freeSession(this.#handle);
    this.#handle = null;
  }

  [dispose]() {
    this.close();
  }

  // Polls with timers: no thread waits, the process stays alive only while someone awaits, and close() just makes the
  // next poll end. Every poll yields to the event loop first, so a fast producer cannot starve it.
  async #read() {
    for (let wait = 0; ; wait = Math.min(wait * 2 || 1, MAX_POLL_MS)) {
      await (wait ? setTimeout(wait) : setImmediate());
      if (!this.#handle) return null;
      const event = native.next(this.#handle);
      if (event !== undefined) return event;
    }
  }

  async *[Symbol.asyncIterator]() {
    try {
      for (let event; (event = await this.#read()); ) yield event;
    } finally {
      // Leaving early cancels; after the end this does nothing.
      if (this.#handle) native.cancel(this.#handle);
    }
  }
}

class Model {
  #handle;
  #detecting = new Set();

  constructor(handle) {
    this.#handle = handle;
  }

  listen({ language, sampleRate, context } = {}) {
    return new Session(native.listen(this.#handle, language, sampleRate, context));
  }

  speak({ language, voice } = {}) {
    return new Session(native.speak(this.#handle, language, voice));
  }

  clean({ language } = {}) {
    return new Session(native.clean(this.#handle, language));
  }

  async detectLanguage(pcm, { sampleRate, allowed } = {}) {
    const job = native.detect(this.#handle, pcm, sampleRate, allowed);
    this.#detecting.add(job);
    try {
      return await job;
    } finally {
      this.#detecting.delete(job);
    }
  }

  close() {
    const handle = this.#handle;
    if (!handle) return;
    this.#handle = null;
    // A running detection reads the model.
    Promise.allSettled(this.#detecting).then(() => native.freeModel(handle));
  }

  [dispose]() {
    this.close();
  }
}

async function download(id, { cacheDir, onProgress, signal }) {
  const session = new Session(native.fetch(id, cacheDir));
  const abort = () => session.cancel();
  signal?.addEventListener('abort', abort, { once: true });
  try {
    for await (const event of session) {
      if (event.type === 'progress') onProgress?.({ bytesDone: event.bytesDone, bytesTotal: event.bytesTotal });
      if (event.type === 'error') throw Object.assign(new Error(event.message), { code: event.code });
    }
  } finally {
    signal?.removeEventListener('abort', abort);
    session.close();
  }
  signal?.throwIfAborted();
  return native.fetchDir(id, cacheDir);
}

async function loadModel(id, { dir, cacheDir, onProgress, signal } = {}) {
  signal?.throwIfAborted();
  const folder = dir ?? (await download(id, { cacheDir, onProgress, signal }));
  const model = new Model(await native.load(id, folder));
  if (signal?.aborted) {
    model.close();
    throw signal.reason;
  }
  return model;
}

module.exports = { abiVersion: native.abiVersion, catalogue: native.catalogue, loadModel };
