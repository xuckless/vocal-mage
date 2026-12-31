// The page side: argument checks, session state and the event queue. Engines and downloads live in worker.js.
import rows from '../pkg/catalogue.json' with { type: 'json' };

export const version = '1.1.1';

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

// What an option may hold: [test, how to say it].
const STRING = [(v) => typeof v === 'string', 'a string'];
const STRINGS = [(v) => Array.isArray(v) && v.every((s) => typeof s === 'string'), 'an array of strings'];
const RATE = [(v) => Number.isInteger(v) && v >= 1 && v <= 768000, 'an integer between 1 and 768000'];
const SEED = [(v) => Number.isSafeInteger(v) && v >= 0, 'a safe integer of 0 or more'];
const COUNT = [(v) => Number.isInteger(v) && v >= 1, 'a positive integer'];
const URL_OR_NULL = [(v) => v === null || typeof v === 'string', 'a string or null'];
const CALLBACK_OR_NULL = [(v) => v === null || typeof v === 'function', 'a function or null'];
const SIGNAL_OR_NULL = [(v) => v === null || v instanceof AbortSignal, 'an AbortSignal or null'];

const LISTEN = { language: STRING, sampleRate: RATE, context: STRINGS };
const SPEAK = { language: STRING, voice: STRING, seed: SEED };
const DETECT = { sampleRate: RATE, allowed: STRINGS };
const FETCH = { id: STRING, cacheName: STRING, baseUrl: URL_OR_NULL, onProgress: CALLBACK_OR_NULL, signal: SIGNAL_OR_NULL };
const LOAD = { id: STRING, cacheName: STRING, threads: COUNT };

function check(call, options, rules) {
  if (typeof options !== 'object' || options === null) fail('invalid_argument', `${call}: options are required`);
  for (const name of Object.keys(options)) {
    if (!Object.hasOwn(rules, name)) fail('invalid_argument', `${call}: unknown option "${name}"`);
  }
  for (const [name, [valid, what]] of Object.entries(rules)) {
    if (!Object.hasOwn(options, name) || !valid(options[name])) {
      fail('invalid_argument', `${call}: option "${name}" must be ${what}`);
    }
  }
}

function samples(pcm) {
  if (pcm instanceof Int16Array) return Float32Array.from(pcm, (sample) => sample / 32768);
  if (pcm instanceof Float32Array) return pcm.slice();
  return fail('invalid_argument', 'audio must be a Float32Array or an Int16Array');
}

function row(id) {
  return supported.find((r) => r.id === id) ?? fail('invalid_argument', `unknown model "${id}"`);
}

const startWorker = () => new Worker(new URL('./worker.js', import.meta.url), { type: 'module' });
const crashed = (error) => new VocalMageError('internal', error.message || 'the worker stopped');

// Only warns and releases: the caller is the one who ends things.
const collected = new FinalizationRegistry(({ what, release }) => {
  console.warn(`vocal-mage: a ${what} was garbage collected without close()`);
  release();
});

// state -> what an action or the worker's final event ('end') turns it into. push is accepted in 'open' only.
const NEXT = {
  open: { finish: 'finishing', cancel: 'cancelling', end: 'ended', close: 'closed' },
  finishing: { finish: 'finishing', cancel: 'cancelling', end: 'ended', close: 'closed' },
  cancelling: { finish: 'cancelling', cancel: 'cancelling', end: 'ended', close: 'closed' },
  ended: { finish: 'ended', cancel: 'ended', close: 'closed' },
  closed: { end: 'closed', close: 'closed' },
};
const FINAL = new Set(['done', 'cancelled', 'error']);
/** A push is refused once this much waits; one into an empty queue is always taken. */
const MAX_QUEUED_TEXT = 65536;
const MAX_QUEUED_SECONDS = 10;

class Session {
  #state = 'open';
  #events = [];
  #waiters = [];
  #queued = 0;
  #failure;

  constructor(id, kind, limit, post, hold) {
    Object.assign(this, { id, kind, limit, post, hold });
  }

  #move(action) {
    // A session that failed says why, not merely that it has ended.
    if (this.#failure && this.#state === 'ended' && action === 'finish') throw this.#failure;
    const next = NEXT[this.#state][action];
    if (!next) fail('invalid_state', `cannot ${action}: the session is ${this.#state}`);
    const previous = this.#state;
    this.#state = next;
    return previous;
  }

  #wake() {
    this.hold(null);
    for (const resolve of this.#waiters.splice(0)) resolve();
  }

  /** Copies the input and returns at once. Throws would_block, taking nothing, when too much is waiting. */
  push(input) {
    if (this.#failure && this.#state === 'ended') throw this.#failure;
    if (this.#state !== 'open') fail('invalid_state', `cannot push: the session is ${this.#state}`);
    const text = this.kind === 'speak';
    if (text && typeof input !== 'string') fail('invalid_argument', 'speaking takes text');
    const data = text ? input : samples(input);
    if (this.#queued > 0 && this.#queued + data.length > this.limit) {
      fail('would_block', 'the input queue is full; read events, then push again');
    }
    this.#queued += data.length;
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
    collected.unregister(this);
    this.#wake();
  }

  /** The worker has taken `size` of the queued input. */
  took(size) {
    this.#queued -= size;
  }

  receive(event) {
    const final = FINAL.has(event.type);
    if (this.#state === 'closed' || this.#state === 'ended') return;
    if (this.#state === 'cancelling') {
      if (!final) return;
      event = { type: 'cancelled' };
    }
    if (event.type === 'error') this.#failure = new VocalMageError(event.code, event.message);
    this.#events.push(event);
    if (final) this.#move('end');
    this.#wake();
  }

  async #next() {
    while (!this.#events.length && this.#state !== 'ended' && this.#state !== 'closed') {
      // Someone is waiting, so the session must not be collected under them.
      this.hold(this);
      await new Promise((resolve) => this.#waiters.push(resolve));
    }
    const value = this.#events.shift();
    if (!value) return { done: true, value: undefined };
    this.post({ type: 'read', session: this.id });
    if (value.type === 'error') throw this.#failure;
    return { done: false, value };
  }

  // No `return`: leaving a loop neither cancels nor closes.
  [Symbol.asyncIterator]() {
    if (this.#state === 'closed') fail('invalid_state', 'the session is closed');
    return { next: () => this.#next() };
  }
}

/** One loaded model's worker. It holds neither the Model nor an idle Session, so both can be seen to be forgotten. */
class Host {
  #sessions = new Map();
  #requests = new Map();
  #nextId = 0;
  #failure;
  closed = false;

  constructor(worker) {
    this.worker = worker;
    worker.onmessage = ({ data }) => {
      const session = this.#sessions.get(data.session);
      if (data.type === 'took') session?.ref.deref()?.took(data.size);
      else if (data.type === 'event') {
        session?.ref.deref()?.receive(data.event);
        if (FINAL.has(data.event.type)) this.#forget(data.session);
      } else {
        const request = this.#requests.get(data.request);
        this.#requests.delete(data.request);
        if (data.error) request.reject(new VocalMageError(data.error.code, data.error.message));
        else request.resolve(data.result);
        this.#retire();
      }
    };
    worker.onerror = (error) => {
      this.#failure = crashed(error);
      const event = { type: 'error', code: this.#failure.code, message: this.#failure.message };
      for (const [id, { ref }] of this.#sessions) {
        ref.deref()?.receive(event);
        this.#forget(id);
      }
      for (const { reject } of this.#requests.values()) reject(this.#failure);
      this.#requests.clear();
    };
  }

  #require() {
    if (this.closed) fail('invalid_state', 'the model is closed');
    if (this.#failure) throw this.#failure;
  }

  #forget(id) {
    this.#sessions.delete(id);
    this.#retire();
  }

  // Sessions already open keep working after close, so the worker goes with the last of them.
  #retire() {
    if (this.closed && !this.#sessions.size && !this.#requests.size) this.worker.terminate();
  }

  close() {
    this.closed = true;
    this.#retire();
  }

  #release(id) {
    return () => {
      if (this.#sessions.has(id)) this.worker.postMessage({ type: 'cancel', session: id });
      this.#forget(id);
    };
  }

  open(kind, limit, options) {
    this.#require();
    const id = this.#nextId++;
    const entry = { ref: null, waiting: null };
    const post = (message, transfer = []) => this.worker.postMessage(message, transfer);
    const session = new Session(id, kind, limit, post, (held) => (entry.waiting = held));
    entry.ref = new WeakRef(session);
    this.#sessions.set(id, entry);
    collected.register(session, { what: 'session', release: this.#release(id) }, session);
    post({ type: kind, session: id, options });
    return session;
  }

  request(message, transfer = []) {
    this.#require();
    const request = this.#nextId++;
    return new Promise((resolve, reject) => {
      this.#requests.set(request, { resolve, reject });
      this.worker.postMessage({ ...message, request }, transfer);
    });
  }
}

class Model {
  #host;

  constructor(info, host) {
    this.info = info;
    this.#host = host;
    collected.register(this, { what: 'model', release: () => host.close() }, this);
  }

  #require(job, call) {
    if (this.#host.closed) fail('invalid_state', 'the model is closed');
    if (this.info.job !== job) fail('unsupported', `${this.info.id} cannot ${call}`);
  }

  #language(language) {
    if (!this.info.languages.includes(language)) {
      fail('invalid_argument', `unknown language "${language}"; choose one of: ${this.info.languages.join(', ')}`);
    }
  }

  #listening(call, options) {
    this.#require('listen', call);
    check(call, options, LISTEN);
    this.#language(options.language);
  }

  #speaking(call, options) {
    this.#require('speak', call);
    check(call, options, SPEAK);
    this.#language(options.language);
    const voices = this.info.voices.map((v) => v.id);
    if (!voices.includes(options.voice)) {
      fail('invalid_argument', `unknown voice "${options.voice}"; choose one of: ${voices.join(', ')}`);
    }
  }

  listen(options) {
    this.#listening('listen', options);
    return this.#host.open('listen', options.sampleRate * MAX_QUEUED_SECONDS, { ...options });
  }

  speak(options) {
    this.#speaking('speak', options);
    return this.#host.open('speak', MAX_QUEUED_TEXT, { ...options });
  }

  async transcribe(pcm, options) {
    this.#listening('transcribe', options);
    const data = samples(pcm);
    return this.#host.request({ type: 'transcribe', data, options: { ...options } }, [data.buffer]);
  }

  async synthesize(text, options) {
    this.#speaking('synthesize', options);
    if (typeof text !== 'string') fail('invalid_argument', 'synthesize: text must be a string');
    return this.#host.request({ type: 'synthesize', data: text, options: { ...options } });
  }

  async detectLanguage(pcm, options) {
    this.#require('detectLanguage', 'detectLanguage');
    check('detectLanguage', options, DETECT);
    const data = samples(pcm);
    return this.#host.request({ type: 'detect', data, options: { ...options } }, [data.buffer]);
  }

  close() {
    collected.unregister(this);
    this.#host.close();
  }
}

if (Symbol.dispose) {
  for (const type of [Session, Model]) type.prototype[Symbol.dispose] = type.prototype.close;
}

/** Sends one message to a worker and resolves on its answer; the worker is stopped unless `keep`. */
async function ask(message, { onProgress = null, signal = null, keep }) {
  signal?.throwIfAborted();
  const worker = startWorker();
  let abort;
  try {
    await new Promise((resolve, reject) => {
      abort = () => reject(signal.reason);
      signal?.addEventListener('abort', abort);
      worker.onerror = (error) => reject(crashed(error));
      worker.onmessage = ({ data }) => {
        if (data.type === 'progress') {
          // A callback that throws fails the call.
          try {
            onProgress?.({ type: 'progress', done: data.done, total: data.total });
          } catch (error) {
            reject(error);
          }
        } else if (data.error) reject(new VocalMageError(data.error.code, data.error.message));
        else resolve();
      };
      worker.postMessage(message);
    });
  } catch (error) {
    worker.terminate();
    throw error;
  } finally {
    signal?.removeEventListener('abort', abort);
  }
  if (!keep) worker.terminate();
  return worker;
}

/** Downloads a model's files into the named Cache, checking each. Returns what loadModel needs besides `threads`. */
export async function fetchModel(options) {
  check('fetchModel', options, FETCH);
  const { id, cacheName, baseUrl, onProgress, signal } = options;
  const { files } = row(id);
  const mirror = baseUrl === null ? null : new URL(baseUrl, globalThis.location.href).href.replace(/\/$/, '');
  await ask({ type: 'fetch', id, cacheName, files, mirror }, { onProgress, signal, keep: false });
  return { id, cacheName };
}

/** Loads a fetched model in its own worker. Never downloads. */
export async function loadModel(options) {
  check('loadModel', options, LOAD);
  const { id, cacheName, threads } = options;
  const { files } = row(id);
  if (threads !== 1) fail('unsupported', 'loadModel: the browser build runs on exactly 1 thread');
  const worker = await ask({ type: 'load', id, cacheName, files, threads }, { keep: true });
  return new Model(
    catalogue().find((info) => info.id === id),
    new Host(worker),
  );
}
