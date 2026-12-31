// The behaviour suite of ../../SUITE.md.
'use strict';
const assert = require('node:assert/strict');
const { readFileSync } = require('node:fs');
const { join } = require('node:path');
const { test } = require('node:test');
const { setTimeout } = require('node:timers/promises');
const { abiVersion, catalogue, fetchModel, loadModel } = require('..');

const root = join(__dirname, '../../..');
const models = process.env.VOCAL_MAGE_MODELS;
const withModels = models ? test : test.skip;
const STT = 'tinyasr-en-es-it-pt';
const TTS = 'phonon-31m-en';
const TEXT = 'Hello there. How are you?';
const LISTEN = { language: 'en', sampleRate: 16000, context: [] };
const speech = () => ({
  language: 'en',
  voice: catalogue().find((m) => m.id === TTS).voices.find((v) => v.language === 'en').id,
  seed: 1,
});
const load = (id) => loadModel({ id, dir: join(models, id), threads: 2 });
const failsWith = (code, mention = '') => (error) =>
  error.code === code && error.message.length > 0 && error.message.includes(mention);

test('version matches the header', () => {
  const header = readFileSync(join(root, 'crates/vocal-mage-ffi/include/vocal_mage.h'), 'utf8');
  assert.equal(abiVersion, Number(/#define VM_ABI_VERSION (\d+)u/.exec(header)[1]));
});

test('catalogue is not empty and every speak model has a voice', () => {
  const all = catalogue();
  assert.ok(all.length > 0);
  for (const model of all.filter((m) => m.job === 'speak')) assert.ok(model.voices.length > 0, model.id);
});

const LOAD = { id: STT, dir: join(root, 'no-such-folder'), threads: 1 };
const FETCH = { id: 'no-such-model', cacheDir: root, proxy: null, onProgress: null };
for (const [name, call, code, mention] of [
  ['unknown model id to load', () => loadModel({ ...LOAD, id: 'no-such-model' }), 'invalid_argument', ''],
  ['unknown model id to fetch', () => fetchModel(FETCH), 'invalid_argument', ''],
  ['missing model folder', () => loadModel(LOAD), 'model_error', ''],
  ['missing option', () => loadModel({ id: STT, dir: root }), 'invalid_argument', 'threads'],
  ['unknown option', () => loadModel({ ...LOAD, cacheDir: root }), 'invalid_argument', 'cacheDir'],
  ['wrongly typed option', () => loadModel({ ...LOAD, threads: '1' }), 'invalid_argument', 'threads'],
  ['proxy left out', () => fetchModel({ ...FETCH, proxy: undefined }), 'invalid_argument', 'proxy'],
]) {
  test(name, async () => {
    await assert.rejects(call(), failsWith(code, mention));
  });
}

async function collect(session) {
  const events = [];
  for await (const event of session) events.push(event);
  return events;
}

const spoken = (words) =>
  words
    .map((w) => w.text)
    .join(' ')
    .toLowerCase();

/** The samples of a 16-bit mono WAV file. */
function wav(path) {
  const file = readFileSync(path);
  for (let at = 12; at + 8 <= file.length; ) {
    const size = file.readUInt32LE(at + 4);
    if (file.toString('ascii', at, at + 4) === 'data') {
      return Int16Array.from({ length: size / 2 }, (_, i) => file.readInt16LE(at + 8 + 2 * i));
    }
    at += 8 + size + (size % 2);
  }
  throw new Error(`no data chunk in ${path}`);
}

const clip = () => wav(join(root, 'crates/vocal-mage/tests/data/en.wav'));
const audible = (samples) => samples.some((s) => Math.abs(s) > 0.01);

async function push(session, data) {
  for (;;) {
    try {
      return session.push(data);
    } catch (error) {
      if (error.code !== 'would_block') throw error;
      await setTimeout(10);
    }
  }
}

withModels('transcribes in one call', async () => {
  const model = await load(STT);
  const { words, warnings } = await model.transcribe(clip(), LISTEN);
  for (const word of ['call', 'miles', 'satellite']) assert.ok(spoken(words).includes(word), spoken(words));
  assert.ok(Array.isArray(warnings));
  const loud = await model.transcribe(new Float32Array(16000).fill(2), LISTEN);
  assert.ok(loud.warnings.some((w) => w.code === 'clipped_input' && w.message.length > 0));
  model.close();
});

withModels('transcribes a clip pushed in 100 ms pieces', async () => {
  const model = await load(STT);
  const session = model.listen(LISTEN);
  const events = collect(session);
  const pcm = clip();
  for (let at = 0; at < pcm.length; at += 1600) await push(session, pcm.subarray(at, at + 1600));
  session.finish();
  assert.throws(() => session.push(pcm.subarray(0, 1600)), failsWith('invalid_state'));

  const seen = await events;
  const heard = spoken(seen.filter((e) => e.type === 'commit').flatMap((e) => e.words));
  for (const word of ['call', 'miles', 'satellite']) assert.ok(heard.includes(word), heard);
  assert.equal(seen.filter((e) => e.type === 'done').length, 1);
  assert.equal(seen.at(-1).type, 'done');
  assert.deepEqual(await collect(session), []);
  session.close();
  model.close();
});

withModels('synthesizes in one call', async () => {
  const model = await load(TTS);
  const { samples, sampleRate, warnings } = await model.synthesize(TEXT, speech());
  assert.equal(sampleRate, 24000);
  assert.ok(audible(samples));
  assert.ok(Array.isArray(warnings));
  model.close();
});

withModels('speaks, and leaving the loop neither cancels nor closes', async () => {
  const model = await load(TTS);
  const session = model.speak(speech());
  session.push(TEXT);
  session.finish();
  const seen = [];
  for await (const event of session) {
    seen.push(event);
    break;
  }
  seen.push(...(await collect(session)));
  const audio = seen.filter((e) => e.type === 'audio');
  assert.ok(audio.every((e) => e.sampleRate === 24000));
  assert.ok(audio.some((e) => audible(e.samples)));
  assert.equal(seen.at(-1).type, 'done');
  session.close();
  model.close();
});

withModels('cancelled speech ends with cancelled', async () => {
  const model = await load(TTS);
  const session = model.speak(speech());
  session.push(TEXT);
  session.cancel();
  assert.equal((await collect(session)).at(-1).type, 'cancelled');
  session.close();
  model.close();
});

withModels('rejects wrong input', async () => {
  const model = await load(STT);
  assert.throws(() => model.listen({ ...LISTEN, language: 'xx' }), failsWith('invalid_argument'));
  assert.throws(() => model.listen({ language: 'en', sampleRate: 16000 }), failsWith('invalid_argument', 'context'));
  const session = model.listen(LISTEN);
  assert.throws(() => session.push('hello'), failsWith('invalid_argument'));
  session.close();
  model.close();
});

withModels('closed objects fail and close twice is fine', async () => {
  const model = await load(STT);
  const session = model.listen(LISTEN);
  const pending = assert.rejects(collect(session), failsWith('invalid_state'));
  session.close();
  session.close();
  await pending;
  for (const use of [() => session.push(new Float32Array(1)), () => session.finish(), () => session.cancel()]) {
    assert.throws(use, failsWith('invalid_state'));
  }
  model.close();
  model.close();
  assert.throws(() => model.listen(LISTEN), failsWith('invalid_state'));
});
