// Either fetches a model into a Cache, or owns one loaded model and drives its sessions one step at a time,
// yielding between steps so that input and cancel messages get in.
import init, { Engine, Files } from '../pkg/vocal_mage_web.js';

/** A session the page is not reading waits once this many events are unread. */
const MAX_UNREAD = 64;
/** What Phonon speaks at; needed when a text holds nothing to say and no audio tells. */
const SPEECH_RATE = 24000;
const FINAL = new Set(['done', 'cancelled', 'error']);
const sessions = new Map();
let engine;
let scheduled = false;

const problem = (error) => ({ code: error.code ?? 'internal', message: String(error.message ?? error) });
const failure = (code, message) => Object.assign(new Error(message), { code });

const tick = new MessageChannel();
tick.port1.onmessage = pump;

function wake() {
  if (scheduled) return;
  scheduled = true;
  tick.port2.postMessage(null);
}

function drop(id) {
  const session = sessions.get(id);
  sessions.delete(id);
  try {
    session?.task?.free();
  } catch (error) {
    // A task that trapped stays borrowed and refuses to be freed.
    console.warn('vocal-mage: a failed task could not be freed', error);
  }
}

function emit(id, event) {
  const session = sessions.get(id);
  if (session.collect) session.collect(event);
  else {
    session.unread++;
    postMessage({ type: 'event', session: id, event }, event.samples ? [event.samples.buffer] : []);
  }
  if (FINAL.has(event.type)) drop(id);
}

/** One step of one session; whether there may be more to do. */
function advance(id, session) {
  try {
    const event = session.task.step();
    if (event === undefined) return true;
    if (event !== null) {
      emit(id, event);
      return true;
    }
    // Input is handed over only when the task has used up what it had, which is what bounds the page's queue.
    if (!session.inbox.length) return false;
    const data = session.inbox.shift();
    if (data === null) session.task.finish();
    else {
      const size = data.length;
      if (typeof data === 'string') session.task.pushText(data);
      else session.task.pushAudio(data);
      if (!session.collect) postMessage({ type: 'took', session: id, size });
    }
    return true;
  } catch (error) {
    emit(id, { type: 'error', ...problem(error) });
    return false;
  }
}

function pump() {
  scheduled = false;
  let more = false;
  for (const [id, session] of sessions) {
    if (session.unread < MAX_UNREAD) more = advance(id, session) || more;
  }
  if (more) wake();
}

function open(id, create, inbox, collect) {
  const session = { task: null, inbox, collect, unread: 0 };
  sessions.set(id, session);
  try {
    session.task = create();
  } catch (error) {
    emit(id, { type: 'error', ...problem(error) });
  }
}

/** A task run to its end, answered as one result. */
function collector(request, result, take) {
  result.warnings = [];
  return (event) => {
    if (event.type === 'warning') result.warnings.push({ code: event.code, message: event.message });
    else if (event.type === 'error') postMessage({ type: 'result', request, error: event });
    else if (event.type === 'done') postMessage({ type: 'result', request, result: take.done() });
    else take.event(event);
  };
}

const listening = ({ language, sampleRate, context }) => () => engine.listen(language, sampleRate, context);
const speaking = ({ language, voice, seed }) => () => engine.speak(language, voice, seed);

const key = (id, file) => new URL(`/vocal-mage/${id}/${file.path}`, self.location.origin).href;

async function matches(bytes, sha256) {
  const digest = new Uint8Array(await crypto.subtle.digest('SHA-256', bytes));
  return Array.from(digest, (b) => b.toString(16).padStart(2, '0')).join('') === sha256;
}

function requireStorage() {
  // Both exist in secure contexts only.
  if (!self.caches || !self.crypto?.subtle) {
    throw failure('unsupported', 'the Cache API and crypto.subtle are needed: serve over https or from localhost');
  }
}

async function download(url, report) {
  const chunks = [];
  try {
    const response = await fetch(url);
    if (!response.ok) {
      const code = response.status === 404 ? 'model_error' : 'network_error';
      throw failure(code, `${url}: HTTP ${response.status}`);
    }
    let received = 0;
    for (const reader = response.body.getReader(); ; ) {
      const { done, value } = await reader.read();
      if (done) break;
      chunks.push(value);
      received += value.length;
      report(received);
    }
  } catch (error) {
    throw typeof error.code === 'string' ? error : failure('network_error', `${url}: ${error.message}`);
  }
  return new Uint8Array(await new Blob(chunks).arrayBuffer());
}

/** The cache holds the bytes as published (gzipped where upstream is), so every file can be checked. */
async function fetchFiles({ id, cacheName, files, mirror }) {
  requireStorage();
  const cache = await caches.open(cacheName);
  const total = files.reduce((sum, file) => sum + file.size, 0);
  let before = 0;
  for (const file of files) {
    const report = (received) =>
      postMessage({ type: 'progress', done: before + Math.min(received, file.size), total });
    const cached = await cache.match(key(id, file));
    if (cached) {
      if (!(await matches(await cached.arrayBuffer(), file.sha256))) {
        await cache.delete(key(id, file));
        throw failure('model_error', `${file.path}: the cached copy was damaged and has been removed; fetch again`);
      }
    } else {
      const url = mirror === null ? file.url : `${mirror}/${id}/${file.path}${file.gzip ? '.gz' : ''}`;
      const bytes = await download(url, report);
      if (!(await matches(bytes, file.sha256))) throw failure('model_error', `${url}: checksum mismatch`);
      await cache.put(key(id, file), new Response(bytes));
    }
    report(file.size);
    before += file.size;
  }
}

async function readFiles({ id, cacheName, files }) {
  requireStorage();
  const missing = (path) => failure('model_error', `${id}: ${path} is not in cache "${cacheName}"; call fetchModel`);
  // Asked first because opening would create it.
  if (!(await caches.has(cacheName))) throw missing(files[0].path);
  const cache = await caches.open(cacheName);
  const loaded = new Files();
  for (const file of files) {
    const cached = await cache.match(key(id, file));
    if (!cached) throw missing(file.path);
    let bytes = new Uint8Array(await cached.arrayBuffer());
    if (!(await matches(bytes, file.sha256))) throw failure('model_error', `${file.path}: checksum mismatch`);
    if (file.gzip) {
      const unpacked = new Blob([bytes]).stream().pipeThrough(new DecompressionStream('gzip'));
      bytes = new Uint8Array(await new Response(unpacked).arrayBuffer());
    }
    loaded.add(file.path, bytes);
  }
  return loaded;
}

async function answer(work) {
  try {
    await work();
    postMessage({ type: 'ready' });
  } catch (error) {
    postMessage({ type: 'failed', error: problem(error) });
  }
}

const handlers = {
  fetch: (message) => answer(() => fetchFiles(message)),
  load: (message) =>
    answer(async () => {
      await init();
      engine = new Engine(message.id, await readFiles(message), message.threads);
    }),
  listen: ({ session, options }) => open(session, listening(options), []),
  speak: ({ session, options }) => open(session, speaking(options), []),
  transcribe({ request, data, options }) {
    const result = { words: [] };
    const take = {
      event: (event) => event.type === 'commit' && result.words.push(...event.words),
      done: () => result,
    };
    open(request, listening(options), [data, null], collector(request, result, take));
  },
  synthesize({ request, data, options }) {
    const result = { samples: null, sampleRate: SPEECH_RATE };
    const chunks = [];
    const take = {
      event(event) {
        if (event.type !== 'audio') return;
        chunks.push(event.samples);
        result.sampleRate = event.sampleRate;
      },
      done() {
        result.samples = new Float32Array(chunks.reduce((sum, chunk) => sum + chunk.length, 0));
        let at = 0;
        for (const chunk of chunks) {
          result.samples.set(chunk, at);
          at += chunk.length;
        }
        return result;
      },
    };
    open(request, speaking(options), [data, null], collector(request, result, take));
  },
  push: ({ session, data }) => sessions.get(session)?.inbox.push(data),
  finish: ({ session }) => sessions.get(session)?.inbox.push(null),
  cancel({ session }) {
    if (sessions.has(session)) emit(session, { type: 'cancelled' });
  },
  read({ session }) {
    const found = sessions.get(session);
    if (found) found.unread--;
  },
  detect({ request, data, options: { sampleRate, allowed } }) {
    try {
      postMessage({ type: 'result', request, result: engine.detect(data, sampleRate, allowed) });
    } catch (error) {
      postMessage({ type: 'result', request, error: problem(error) });
    }
  },
};

onmessage = ({ data }) => {
  handlers[data.type](data);
  wake();
};
