import { expect, test } from '@playwright/test';
import { readFileSync } from 'node:fs';

const workspace = readFileSync(new URL('../../../Cargo.toml', import.meta.url), 'utf8');
const LISTEN = 'tinyasr-en-es-it-pt';
const SPEAK = 'phonon-31m-en';
// A folder of the files as published (`<id>/<path>[.gz]`), or the word "upstream" to download them.
const MIRROR = process.env.VOCAL_MAGE_MIRROR;
const BASE_URL = MIRROR === 'upstream' ? null : '/mirror';

test.beforeEach(({ page }) => page.goto('/'));

/** Run `body(vm, argument)` in the page, with `vm` the package. */
const inPage = (page, body, argument) =>
  page.evaluate(
    async ([source, argument]) => (0, eval)(source)(await import('/src/index.js'), argument),
    [body.toString(), argument],
  );

test('version and catalogue', async ({ page }) => {
  const [version, models] = await inPage(page, (vm) => [vm.version, vm.catalogue()]);
  expect(version).toBe(workspace.match(/^version = "(.+)"/m)[1]);
  expect(models.length).toBeGreaterThan(0);
  for (const model of models.filter((m) => m.job === 'speak')) expect(model.voices.length, model.id).toBeGreaterThan(0);
});

const FETCH = { id: LISTEN, cacheName: 'none', baseUrl: '/nowhere', onProgress: null, signal: null };
const LOAD = { id: LISTEN, cacheName: 'empty', threads: 1 };
// [name, call, options, code, a part of the message]
const FAILURES = [
  ['unknown model id', 'loadModel', { ...LOAD, id: 'nope' }, 'invalid_argument', 'nope'],
  ['loading what was never fetched', 'loadModel', LOAD, 'model_error', 'fetchModel'],
  ['missing option', 'loadModel', { id: LISTEN, cacheName: 'empty' }, 'invalid_argument', 'threads'],
  ['unknown option', 'loadModel', { ...LOAD, dir: 'x' }, 'invalid_argument', 'dir'],
  ['more than one thread', 'loadModel', { ...LOAD, threads: 2 }, 'unsupported', 'thread'],
  ['wrongly typed option', 'fetchModel', { ...FETCH, baseUrl: 1 }, 'invalid_argument', 'baseUrl'],
  ['missing mirror files', 'fetchModel', FETCH, 'model_error', '404'],
];

for (const [name, call, options, code, part] of FAILURES) {
  test(name, async ({ page }) => {
    const error = await inPage(
      page,
      (vm, [call, options]) =>
        vm[call](options).then(
          () => null,
          (e) => ({ code: e.code, message: e.message }),
        ),
      [call, options],
    );
    expect(error?.code).toBe(code);
    expect(error.message).toContain(part);
  });
}

test.describe('with models', () => {
  test.skip(!MIRROR, 'set VOCAL_MAGE_MIRROR to a mirror folder or "upstream"');

  /** In the page: fetch and load `id`, and read the English clip. */
  const setUp = async (page, id) => {
    await page.evaluate(
      async ([id, baseUrl]) => {
        const vm = await import('/src/index.js');
        const fetched = await vm.fetchModel({ id, cacheName: 'test', baseUrl, onProgress: null, signal: null });
        window.model = await vm.loadModel({ ...fetched, threads: 1 });
        window.code = async (act) => {
          try {
            await act();
            return 'ok';
          } catch (e) {
            return e.message ? e.code : 'no message';
          }
        };
        const wav = await (await fetch('/clips/en.wav')).arrayBuffer();
        const view = new DataView(wav);
        let at = 12;
        while (view.getUint32(at) !== 0x64617461) at += 8 + view.getUint32(at + 4, true);
        window.pcm = new Int16Array(wav.slice(at + 8, at + 8 + view.getUint32(at + 4, true)));
      },
      [id, BASE_URL],
    );
  };

  const expectWords = (words) => {
    const heard = words.map((w) => w.text).join(' ').toLowerCase();
    for (const word of ['thousands', 'miles', 'satellite']) expect(heard).toContain(word);
  };

  test('transcribes live and in one call', async ({ page }) => {
    await setUp(page, LISTEN);
    const { events, once } = await page.evaluate(async () => {
      const options = { language: 'en', sampleRate: 16000, context: [] };
      const session = model.listen(options);
      for (let i = 0; i < pcm.length; i += 1600) session.push(pcm.subarray(i, i + 1600));
      session.finish();
      const events = [];
      for await (const event of session) events.push(event);
      session.close();
      return { events, once: await model.transcribe(pcm, options) };
    });
    expectWords(events.flatMap((e) => (e.type === 'commit' ? e.words : [])));
    expect(events.filter((e) => e.type === 'done')).toHaveLength(1);
    expect(events.at(-1).type).toBe('done');
    expectWords(once.words);
    expect(once.warnings).toEqual([]);
  });

  test('rejects misuse of a listening model', async ({ page }) => {
    await setUp(page, LISTEN);
    const codes = await page.evaluate(async () => {
      const options = { language: 'en', sampleRate: 16000, context: [] };
      const session = model.listen(options);
      const codes = {
        text: await code(() => session.push('hi')),
        language: await code(() => model.listen({ ...options, language: 'de' })),
        noContext: await code(() => model.listen({ language: 'en', sampleRate: 16000 })),
        speak: await code(() => model.synthesize('hi', { language: 'en', voice: 'x', seed: 1 })),
      };
      session.finish();
      codes.afterFinish = await code(() => session.push(new Float32Array(160)));
      session.close();
      codes.closeTwice = await code(() => session.close());
      codes.closedSession = await code(() => session.push(new Float32Array(160)));
      model.close();
      codes.modelCloseTwice = await code(() => model.close());
      codes.closedModel = await code(() => model.listen(options));
      return codes;
    });
    expect(codes).toEqual({
      text: 'invalid_argument',
      language: 'invalid_argument',
      noContext: 'invalid_argument',
      speak: 'unsupported',
      afterFinish: 'invalid_state',
      closeTwice: 'ok',
      closedSession: 'invalid_state',
      modelCloseTwice: 'ok',
      closedModel: 'invalid_state',
    });
  });

  test('speaks, survives leaving a loop, and cancels', async ({ page }) => {
    await setUp(page, SPEAK);
    const spoken = await page.evaluate(async () => {
      const options = { language: 'en', voice: model.info.voices[0].id, seed: 7 };
      const text = 'Hello there. How are you?';
      const whole = await model.synthesize(text, options);
      const session = model.speak(options);
      session.push(text);
      session.finish();
      const types = [];
      for await (const event of session) {
        types.push(event.type);
        break;
      }
      session.cancel();
      for await (const event of session) types.push(event.type);
      session.close();
      const peak = whole.samples.reduce((peak, s) => Math.max(peak, Math.abs(s)), 0);
      return { peak, sampleRate: whole.sampleRate, warnings: whole.warnings, types };
    });
    expect(spoken.peak).toBeGreaterThan(0.05);
    expect(spoken.sampleRate).toBe(24000);
    expect(spoken.warnings).toEqual([]);
    expect(spoken.types).toEqual(['audio', 'cancelled']);
  });
});
