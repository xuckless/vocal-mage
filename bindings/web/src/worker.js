// Owns one model: downloads it, then drives its sessions one step at a time, yielding between steps so that
// input and cancel messages get in.
import init, { Engine, Files } from '../pkg/vocal_mage_web.js';

/** A session the page is not reading waits once this many events are unread. */
const MAX_UNREAD = 64;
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
  // A task that trapped stays borrowed and refuses to be freed.
  try {
    session?.task?.free();
  } catch {}
}

function emit(id, event) {
  const session = sessions.get(id);
  session.unread++;
  postMessage({ type: 'event', session: id, event }, event.samples ? [event.samples.buffer] : []);
  if (event.type === 'done' || event.type === 'cancelled' || event.type === 'error') drop(id);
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
      postMessage({ type: 'took', session: id, size });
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

async function download(id, files, mirror) {
  // Cache API and crypto.subtle exist in secure contexts only.
  if (!globalThis.crypto?.subtle) throw failure('unsupported', 'serve the page over https or from localhost');
  const cache = await globalThis.caches?.open('vocal-mage');
  const total = files.reduce((sum, file) => sum + file.size, 0);
  const loaded = new Files();
  let before = 0;
  for (const file of files) {
    // A mirror holds unpacked files, so the pinned hash of a gzipped download cannot be checked against them.
    const url = mirror ? `${mirror}/${id}/${file.path}` : file.url;
    const gzip = !mirror && file.gzip;
    const sha256 = mirror && file.gzip ? null : file.sha256;
    const report = (received) =>
      postMessage({ type: 'progress', done: before + Math.min(received, file.size), total });

    const cached = await cache?.match(url);
    let bytes;
    if (cached) bytes = new Uint8Array(await cached.arrayBuffer());
    else {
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
        throw error.code ? error : failure('network_error', `${url}: ${error.message}`);
      }
      bytes = new Uint8Array(await new Blob(chunks).arrayBuffer());
    }

    if (sha256) {
      const digest = new Uint8Array(await crypto.subtle.digest('SHA-256', bytes));
      const hex = Array.from(digest, (b) => b.toString(16).padStart(2, '0')).join('');
      if (hex !== sha256) {
        await cache?.delete(url);
        throw failure('model_error', `${url}: checksum mismatch`);
      }
    }
    // A full disk or private browsing only costs the next visit a download.
    if (!cached) await cache?.put(url, new Response(bytes)).catch(() => {});
    report(file.size);
    before += file.size;

    if (gzip) {
      const unpacked = new Blob([bytes]).stream().pipeThrough(new DecompressionStream('gzip'));
      bytes = new Uint8Array(await new Response(unpacked).arrayBuffer());
    }
    loaded.add(file.path, bytes);
  }
  return loaded;
}

const handlers = {
  async load({ id, files, mirror }) {
    try {
      await init();
      engine = new Engine(id, await download(id, files, mirror));
      postMessage({ type: 'loaded' });
    } catch (error) {
      postMessage({ type: 'failed', error: problem(error) });
    }
  },
  listen: ({ session, options: { language, sampleRate, context } }) =>
    open(session, () => engine.listen(language, sampleRate, context)),
  speak: ({ session, options: { language, voice } }) => open(session, () => engine.speak(language, voice)),
  push: ({ session, data }) => sessions.get(session)?.inbox.push(data),
  finish: ({ session }) => sessions.get(session)?.inbox.push(null),
  cancel({ session }) {
    if (sessions.has(session)) emit(session, { type: 'cancelled' });
  },
  read({ session }) {
    const found = sessions.get(session);
    if (found) found.unread--;
  },
  detect({ request, data, sampleRate, allowed }) {
    try {
      postMessage({ type: 'detected', request, result: engine.detect(data, sampleRate, allowed) });
    } catch (error) {
      postMessage({ type: 'detected', request, error: problem(error) });
    }
  },
};

function open(id, create) {
  const session = { task: null, inbox: [], unread: 0 };
  sessions.set(id, session);
  try {
    session.task = create();
  } catch (error) {
    emit(id, { type: 'error', ...problem(error) });
  }
}

onmessage = ({ data }) => {
  handlers[data.type](data);
  wake();
};
