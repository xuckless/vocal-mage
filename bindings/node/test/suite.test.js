// The behaviour suite of ../../SUITE.md.
'use strict';
const assert = require('node:assert/strict');
const { readFileSync } = require('node:fs');
const { join } = require('node:path');
const { test } = require('node:test');
const { setTimeout } = require('node:timers/promises');
const { abiVersion, catalogue, loadModel } = require('..');

const root = join(__dirname, '../../..');
const models = process.env.VOCAL_MAGE_MODELS;
const withModels = models ? test : test.skip;
const STT = 'tinyasr-en-es-it-pt';
const TTS = 'phonon-31m-en';
const load = (id) => loadModel(id, { dir: join(models, id) });
const failsWith = (code) => (error) => error.code === code && error.message.length > 0;

test('version matches the header', () => {
  const header = readFileSync(join(root, 'crates/vocal-mage-ffi/include/vocal_mage.h'), 'utf8');
  assert.equal(abiVersion, Number(/#define VM_ABI_VERSION (\d+)u/.exec(header)[1]));
});

test('catalogue is not empty and every speak model has a voice', () => {
  const all = catalogue();
  assert.ok(all.length > 0);
  for (const model of all.filter((m) => m.job === 'speak')) assert.ok(model.voices.length > 0, model.id);
});

for (const [name, id, options, code] of [
  ['unknown model id in a folder', 'no-such-model', { dir: root }, 'invalid_argument'],
  ['unknown model id to download', 'no-such-model', {}, 'invalid_argument'],
  ['missing model folder', STT, { dir: join(root, 'no-such-folder') }, 'model_error'],
]) {
  test(name, async () => {
    await assert.rejects(loadModel(id, options), failsWith(code));
  });
}

async function collect(session) {
  const events = [];
  for await (const event of session) events.push(event);
  return events;
}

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

withModels('transcribes a clip pushed in 100 ms pieces', async () => {
  const model = await load(STT);
  const session = model.listen({ language: 'en', sampleRate: 16000 });
  const events = collect(session);
  const pcm = wav(join(root, 'crates/vocal-mage/tests/data/en.wav'));
  for (let at = 0; at < pcm.length; at += 1600) await push(session, pcm.subarray(at, at + 1600));
  session.finish();
  assert.throws(() => session.push(pcm.subarray(0, 1600)), failsWith('invalid_state'));

  const seen = await events;
  const heard = seen
    .filter((e) => e.type === 'commit')
    .flatMap((e) => e.words.map((w) => w.text))
    .join(' ')
    .toLowerCase();
  for (const word of ['call', 'miles', 'satellite']) assert.ok(heard.includes(word), heard);
  assert.equal(seen.filter((e) => e.type === 'done').length, 1);
  assert.equal(seen.at(-1).type, 'done');
  assert.deepEqual(await collect(session), []);
  session.close();
  model.close();
});

withModels('speaks', async () => {
  const model = await load(TTS);
  const session = model.speak({ language: 'en' });
  session.push('Hello there. How are you?');
  session.finish();
  const seen = await collect(session);
  const audio = seen.filter((e) => e.type === 'audio');
  assert.ok(audio.every((e) => e.sampleRate === 24000));
  assert.ok(audio.some((e) => e.samples.some((s) => Math.abs(s) > 0.01)));
  assert.equal(seen.at(-1).type, 'done');
  session.close();
  model.close();
});

withModels('cancelled speech ends with cancelled', async () => {
  const model = await load(TTS);
  const session = model.speak({ language: 'en' });
  session.push('Hello there. How are you?');
  session.cancel();
  assert.equal((await collect(session)).at(-1).type, 'cancelled');
  session.close();
  model.close();
});

withModels('rejects wrong input', async () => {
  const model = await load(STT);
  assert.throws(() => model.listen({ language: 'xx', sampleRate: 16000 }), failsWith('invalid_argument'));
  const session = model.listen({ language: 'en', sampleRate: 16000 });
  assert.throws(() => session.push('hello'), failsWith('invalid_argument'));
  session.close();
  model.close();
});

withModels('closed objects fail and close twice is fine', async () => {
  const model = await load(STT);
  const session = model.listen({ language: 'en', sampleRate: 16000 });
  const pending = collect(session);
  session.close();
  session.close();
  assert.deepEqual(await pending, []);
  for (const use of [() => session.push(new Float32Array(1)), () => session.finish(), () => session.cancel()]) {
    assert.throws(use, failsWith('invalid_state'));
  }
  model.close();
  model.close();
  assert.throws(() => model.listen({ language: 'en', sampleRate: 16000 }), failsWith('invalid_state'));
});
