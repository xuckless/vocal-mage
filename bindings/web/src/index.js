// The page side: argument checks, session state and the event queue. Engines and downloads live in worker.js.
import rows from '../pkg/catalogue.json' with { type: 'json' };

export const version = '0.1.0';

export class VocalMageError extends Error {
  constructor(code, message) {
    super(message);
    this.name = 'VocalMageError';
    this.code = code;
  }
}

const fail = (code, message) => {
  throw new VocalMageError(code, message);
};

const ENGINES = ['tiny_asr', 'tiny_lid', 'phonon'];
const JOBS = { listen: 'listen', speak: 'speak', detect_language: 'detectLanguage' };
const supported = rows.filter((row) => ENGINES.includes(row.engine));

export function catalogue() {
  return supported.map((row) => ({
    id: row.id,
    name: row.name,
    job: JOBS[row.job],
    languages: [...row.languages],
    testedLanguages: [...row.tested_languages],
    capabilities: {
      partials: row.capabilities?.partials ?? false,
      endOfTurnProbability: row.capabilities?.end_of_turn_probability ?? false,
      context: row.capabilities?.context_phrases ?? false,
    },
    voices: (row.voices ?? []).map((voice) => ({ ...voice })),
    license: row.license,
    credit: row.credit,
    source: row.source,
    downloadSize: row.files.reduce((sum, file) => sum + file.size, 0),
  }));
}

// state -> what an action or the worker's final event ('end') turns it into. push is accepted in 'open' only.
const NEXT = {
  open: { finish: 'finishing', cancel: 'cancelling', end: 'ended', close: 'closed' },
  finishing: { finish: 'finishing', cancel: 'cancelling', end: 'ended', close: 'closed' },
  cancelling: { finish: 'cancelling', cancel: 'cancelling', end: 'ended', close: 'closed' },
  ended: { finish: 'ended', cancel: 'ended', close: 'closed' },
  closed: { end: 'closed', close: 'closed' },
};
const FINAL = new Set(['done', 'cancelled', 'error']);
const MAX_QUEUED_TEXT = 65536;
const MAX_QUEUED_SECONDS = 10;

class Session {
  #state = 'open';
  #events = [];
  #waiters = [];
  #queued = 0;

  constructor(id, kind, limit, post, release) {
    Object.assign(this, { id, kind, limit, post, release });
  }

  #move(action) {
    const next = NEXT[this.#state][action];
    if (!next) fail('invalid_state', `cannot ${action}: the session is ${this.#state}`);
    const previous = this.#state;
    this.#state = next;
    return previous;
  }

  #wake() {
    for (const resolve of this.#waiters.splice(0)) resolve();
  }

  /** Copies the input and returns at once. Throws would_block, taking nothing, when too much is waiting. */
  push(input) {
    if (this.#state !== 'open') fail('invalid_state', `cannot push: the session is ${this.#state}`);
    const text = typeof input === 'string';
    const audio = input instanceof Float32Array || input instanceof Int16Array;
    if (this.kind === 'listen' ? !audio : !text) {
      fail('invalid_argument', this.kind === 'listen' ? 'listening takes audio' : 'speaking takes text');
    }
    const size = input.length;
    if (this.#queued > 0 && this.#queued + size > this.limit) {
      fail('would_block', 'the input queue is full; read events, then push again');
    }
    this.#queued += size;
    const data = text
      ? input
      : input instanceof Int16Array
        ? Float32Array.from(input, (sample) => sample / 32768)
        : input.slice();
    this.post({ type: 'push', session: this.id, data }, text ? [] : [data.buffer]);
  }

  finish() {
    if (this.#move('finish') === 'open') this.post({ type: 'finish', session: this.id });
  }

  cancel() {
    const previous = this.#move('cancel');
    if (previous !== 'open' && previous !== 'finishing') return;
    this.#events.length = 0;
    this.post({ type: 'cancel', session: this.id });
  }

  close() {
    if (this.#state === 'open' || this.#state === 'finishing') this.cancel();
    this.#move('close');
    this.#events.length = 0;
    this.#wake();
  }

  /** The worker has taken `size` of the queued input. */
  took(size) {
    this.#queued -= size;
  }

  receive(event) {
    const final = FINAL.has(event.type);
    if (final) this.release(this);
    if (this.#state === 'closed' || this.#state === 'ended') return;
    if (this.#state === 'cancelling') {
      if (!final) return;
      event = { type: 'cancelled' };
    }
    this.#events.push(event);
    if (final) this.#move('end');
    this.#wake();
  }

  async #next() {
    while (!this.#events.length && this.#state !== 'ended' && this.#state !== 'closed') {
      await new Promise((resolve) => this.#waiters.push(resolve));
    }
    const value = this.#events.shift();
    if (!value) return { done: true, value: undefined };
    this.post({ type: 'read', session: this.id });
    return { done: false, value };
  }

  [Symbol.asyncIterator]() {
    if (this.#state === 'closed') fail('invalid_state', 'the session is closed');
    return {
      next: () => this.#next(),
      // Leaving a for await early cancels.
      return: async () => {
        if (this.#state !== 'closed') this.cancel();
        return { done: true, value: undefined };
      },
    };
  }
}

class Model {
  #closed = false;
  #sessions = new Map();
  #requests = new Map();
  #nextId = 0;

  constructor(info, worker) {
    this.info = info;
    this.worker = worker;
    worker.onmessage = ({ data }) => {
      const session = this.#sessions.get(data.session);
      if (data.type === 'event') session?.receive(data.event);
      else if (data.type === 'took') session?.took(data.size);
      else {
        const request = this.#requests.get(data.request);
        this.#requests.delete(data.request);
        if (data.error) request.reject(new VocalMageError(data.error.code, data.error.message));
        else request.resolve(data.result);
        this.#retire();
      }
    };
    worker.onerror = (error) => {
      const failure = { type: 'error', code: 'internal', message: error.message || 'the worker stopped' };
      for (const session of [...this.#sessions.values()]) session.receive(failure);
      for (const { reject } of this.#requests.values()) reject(new VocalMageError(failure.code, failure.message));
      this.#requests.clear();
    };
  }

  #require(job) {
    if (this.#closed) fail('invalid_state', 'the model is closed');
    if (this.info.job !== job) fail('unsupported', `${this.info.id} cannot ${job}`);
  }

  #language(language) {
    if (!this.info.languages.includes(language)) {
      fail('invalid_argument', `unknown language "${language}"; choose one of: ${this.info.languages.join(', ')}`);
    }
  }

  #open(kind, limit, options) {
    const id = this.#nextId++;
    const post = (message, transfer) => this.worker.postMessage(message, transfer ?? []);
    const session = new Session(id, kind, limit, post, () => {
      this.#sessions.delete(id);
      this.#retire();
    });
    this.#sessions.set(id, session);
    post({ type: kind, session: id, options });
    return session;
  }

  // Sessions already open keep working after close, so the worker goes with the last of them.
  #retire() {
    if (this.#closed && !this.#sessions.size && !this.#requests.size) this.worker.terminate();
  }

  listen({ language, sampleRate, context = [] } = {}) {
    this.#require('listen');
    this.#language(language);
    if (!Number.isInteger(sampleRate) || sampleRate < 1 || sampleRate > 768000) {
      fail('invalid_argument', `sample rate ${sampleRate} Hz is not between 1 and 768000`);
    }
    return this.#open('listen', sampleRate * MAX_QUEUED_SECONDS, { language, sampleRate, context });
  }

  speak({ language, voice } = {}) {
    this.#require('speak');
    this.#language(language);
    const voices = this.info.voices.map((v) => v.id);
    if (voice != null && !voices.includes(voice)) {
      fail('invalid_argument', `unknown voice "${voice}"; choose one of: ${voices.join(', ')}`);
    }
    return this.#open('speak', MAX_QUEUED_TEXT, { language, voice });
  }

  async detectLanguage(pcm, { sampleRate, allowed = [] } = {}) {
    this.#require('detectLanguage');
    const data = pcm instanceof Int16Array ? Float32Array.from(pcm, (s) => s / 32768) : pcm.slice();
    const request = this.#nextId++;
    return new Promise((resolve, reject) => {
      this.#requests.set(request, { resolve, reject });
      this.worker.postMessage({ type: 'detect', request, data, sampleRate, allowed }, [data.buffer]);
    });
  }

  close() {
    this.#closed = true;
    this.#retire();
  }
}

if (Symbol.dispose) {
  for (const type of [Session, Model]) type.prototype[Symbol.dispose] = type.prototype.close;
}

/** Downloads (or reads from the cache) and loads a model in its own worker. */
export async function loadModel(id, { baseUrl, onProgress, signal } = {}) {
  const row = supported.find((r) => r.id === id);
  if (!row) fail('invalid_argument', `unknown model "${id}"`);
  signal?.throwIfAborted();
  const worker = new Worker(new URL('./worker.js', import.meta.url), { type: 'module' });
  let abort;
  try {
    await new Promise((resolve, reject) => {
      abort = () => reject(signal.reason);
      signal?.addEventListener('abort', abort);
      worker.onerror = (error) => reject(new VocalMageError('internal', error.message || 'the worker failed'));
      worker.onmessage = ({ data }) => {
        if (data.type === 'progress') onProgress?.({ type: 'progress', done: data.done, total: data.total });
        else if (data.error) reject(new VocalMageError(data.error.code, data.error.message));
        else resolve();
      };
      const mirror = baseUrl && new URL(baseUrl, globalThis.location.href).href.replace(/\/$/, '');
      worker.postMessage({ type: 'load', id, files: row.files, mirror });
    });
  } catch (error) {
    worker.terminate();
    throw error;
  } finally {
    signal?.removeEventListener('abort', abort);
  }
  return new Model(catalogue().find((info) => info.id === id), worker);
}
