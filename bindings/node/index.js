'use strict';
const { existsSync } = require('node:fs');
const { join } = require('node:path');
const { setImmediate, setTimeout } = require('node:timers/promises');

const target = `${process.platform}-${process.arch}`;
const local = join(__dirname, 'npm', target, 'addon.node');
const native = require(existsSync(local) ? local : `vocal-mage-${target}`);

const dispose = Symbol.dispose ?? Symbol.for('nodejs.dispose');
const MAX_POLL_MS = 10;
const WARNING = 'VocalMageWarning';

const failure = (code, message) => Object.assign(new Error(message), { code });

// What an option may be: its test, and how an error describes it. Strings reach C, which would cut them at a NUL.
const isText = (v) => typeof v === 'string' && !v.includes('\0');
const TEXT = [isText, 'a string without NUL'];
const TEXTS = [(v) => Array.isArray(v) && v.every(isText), 'an array of strings without NUL'];
const COUNT = [(v) => Number.isInteger(v) && v >= 0 && v <= 0xffffffff, 'a whole number from 0 to 4294967295'];
const SEED = [
  (v) => (typeof v === 'bigint' ? v >= 0n && v < 1n << 64n : Number.isSafeInteger(v) && v >= 0),
  'a non-negative safe integer or a 64-bit bigint',
];
const PROXY = [(v) => v === null || isText(v), 'a string or null'];
const CALLBACK = [(v) => v === null || typeof v === 'function', 'a function or null'];

const FETCH = { id: TEXT, cacheDir: TEXT, proxy: PROXY, onProgress: CALLBACK };
const LOAD = { id: TEXT, dir: TEXT, threads: COUNT };
const LISTEN = { language: TEXT, sampleRate: COUNT, context: TEXTS };
const SPEAK = { language: TEXT, voice: TEXT, seed: SEED };
const CLEAN = { language: TEXT };
const DETECT = { sampleRate: COUNT, allowed: TEXTS };

/** `given` with exactly the options of `schema`, each of its type. */
function exactly(given, schema) {
  const invalid = (message) => failure('invalid_argument', message);
  if (typeof given !== 'object' || given === null) throw invalid('the options must be an object');
  const unknown = Object.keys(given).find((name) => !Object.hasOwn(schema, name));
  if (unknown !== undefined) throw invalid(`unknown option ${unknown}`);
  for (const [name, [accepts, description]] of Object.entries(schema)) {
    if (given[name] === undefined) throw invalid(`missing option ${name}`);
    if (!accepts(given[name])) throw invalid(`option ${name} must be ${description}`);
  }
  return given;
}

// Releases what was collected without close(). The held value must not reach the object itself.
const leaks = new FinalizationRegistry(({ kind, free, handle }) => {
  process.emitWarning(`a ${kind} was collected without close()`, WARNING);
  free(handle);
});

class Session {
  #handle;

  constructor(handle) {
    this.#handle = handle;
    leaks.register(this, { kind: 'session', free: native.freeSession, handle }, this);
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
    leaks.unregister(this);
    native.freeSession(this.#handle);
    this.#handle = null;
  }

  [dispose]() {
    this.close();
  }

  // Polls with timers: no thread waits, and the process stays alive only while someone awaits. Every poll yields to the
  // event loop first, so a fast producer cannot starve it. A closed session makes native.next throw.
  async #read() {
    for (let wait = 0; ; wait = Math.min(wait * 2 || 1, MAX_POLL_MS)) {
      await (wait ? setTimeout(wait) : setImmediate());
      const event = native.next(this.#handle);
      if (event !== undefined) return event;
    }
  }

  // No finally: leaving the loop must neither cancel nor close.
  async *[Symbol.asyncIterator]() {
    for (let event; (event = await this.#read()); ) {
      if (event.type === 'error') throw failure(event.code, event.message);
      yield event;
      if (event.type === 'done' || event.type === 'cancelled') return;
    }
  }
}

class Model {
  #handle;
  /** Calls on the pool that read the model. */
  #running = new Set();

  constructor(handle) {
    this.#handle = handle;
    leaks.register(this, { kind: 'model', free: native.freeModel, handle }, this);
  }

  async #run(job) {
    this.#running.add(job);
    try {
      return await job;
    } finally {
      this.#running.delete(job);
    }
  }

  listen(options) {
    const { language, sampleRate, context } = exactly(options, LISTEN);
    return new Session(native.listen(this.#handle, language, sampleRate, context));
  }

  speak(options) {
    const { language, voice, seed } = exactly(options, SPEAK);
    return new Session(native.speak(this.#handle, language, voice, BigInt(seed)));
  }

  clean(options) {
    const { language } = exactly(options, CLEAN);
    return new Session(native.clean(this.#handle, language));
  }

  async transcribe(pcm, options) {
    const { language, sampleRate, context } = exactly(options, LISTEN);
    return this.#run(native.transcribe(this.#handle, pcm, language, sampleRate, context));
  }

  async synthesize(text, options) {
    const { language, voice, seed } = exactly(options, SPEAK);
    return this.#run(native.synthesize(this.#handle, text, language, voice, BigInt(seed)));
  }

  async detectLanguage(pcm, options) {
    const { sampleRate, allowed } = exactly(options, DETECT);
    return this.#run(native.detect(this.#handle, pcm, sampleRate, allowed));
  }

  close() {
    const handle = this.#handle;
    if (!handle) return;
    this.#handle = null;
    leaks.unregister(this);
    if (this.#running.size === 0) native.freeModel(handle);
    else Promise.allSettled(this.#running).then(() => native.freeModel(handle));
  }

  [dispose]() {
    this.close();
  }
}

async function fetchModel(options) {
  const { id, cacheDir, proxy, onProgress } = exactly(options, FETCH);
  const session = new Session(native.fetch(id, cacheDir, proxy));
  try {
    for await (const event of session) {
      if (event.type === 'progress') onProgress?.({ bytesDone: event.bytesDone, bytesTotal: event.bytesTotal });
      // The result is a path, so a warning has no other way out.
      if (event.type === 'warning') process.emitWarning(event.message, { type: WARNING, code: event.code });
    }
  } finally {
    // Also cancels, when onProgress threw.
    session.close();
  }
  return native.fetchDir(id, cacheDir, proxy);
}

async function loadModel(options) {
  const { id, dir, threads } = exactly(options, LOAD);
  return new Model(await native.load(id, dir, threads));
}

module.exports = { abiVersion: native.abiVersion, catalogue: native.catalogue, fetchModel, loadModel };
