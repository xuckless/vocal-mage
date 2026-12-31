import { expect, test } from '@playwright/test';
import { readFileSync } from 'node:fs';

const workspace = readFileSync(new URL('../../../Cargo.toml', import.meta.url), 'utf8');
const LISTEN = 'tinyasr-en-es-it-pt';
const SPEAK = 'phonon-31m-en';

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

const FAILURES = [
  ['unknown model id', 'nope', undefined, 'invalid_argument'],
  ['missing model folder', LISTEN, '/nowhere', 'model_error'],
];

for (const [name, id, baseUrl, code] of FAILURES) {
  test(name, async ({ page }) => {
    const error = await inPage(
      page,
      (vm, [id, baseUrl]) =>
        vm.loadModel(id, { baseUrl }).then(
          () => null,
          (e) => ({ code: e.code, message: e.message }),
        ),
      [id, baseUrl],
    );
    expect(error?.code).toBe(code);
    expect(error.message).toBeTruthy();
  });
}

test.describe('with models', () => {
  test.skip(!process.env.VOCAL_MAGE_MODELS, 'set VOCAL_MAGE_MODELS to the models folder');

  test('transcribes a clip pushed in 100 ms pieces', async ({ page }) => {
    const events = await inPage(
      page,
      async (vm, id) => {
        const model = await vm.loadModel(id, { baseUrl: '/models' });
        const wav = await (await fetch('/clips/en.wav')).arrayBuffer();
        const view = new DataView(wav);
        let at = 12;
        while (view.getUint32(at) !== 0x64617461) at += 8 + view.getUint32(at + 4, true);
        const pcm = new Int16Array(wav.slice(at + 8, at + 8 + view.getUint32(at + 4, true)));
        const session = model.listen({ language: 'en', sampleRate: 16000 });
        for (let i = 0; i < pcm.length; i += 1600) session.push(pcm.subarray(i, i + 1600));
        session.finish();
        const events = [];
        for await (const event of session) events.push(event);
        return events;
      },
      LISTEN,
    );
    const heard = events.flatMap((e) => (e.type === 'commit' ? e.words.map((w) => w.text) : [])).join(' ');
    for (const word of ['thousands', 'miles', 'satellite']) expect(heard.toLowerCase()).toContain(word);
    expect(events.filter((e) => e.type === 'done')).toHaveLength(1);
    expect(events.at(-1).type).toBe('done');
  });

  test('rejects misuse of a listening model', async ({ page }) => {
    const codes = await inPage(
      page,
      async (vm, id) => {
        const model = await vm.loadModel(id, { baseUrl: '/models' });
        const code = (act) => {
          try {
            act();
            return 'ok';
          } catch (e) {
            return e.message ? e.code : 'no message';
          }
        };
        const options = { language: 'en', sampleRate: 16000 };
        const session = model.listen(options);
        const codes = {
          text: code(() => session.push('hi')),
          language: code(() => model.listen({ ...options, language: 'de' })),
        };
        session.finish();
        codes.afterFinish = code(() => session.push(new Float32Array(160)));
        session.close();
        codes.closeTwice = code(() => session.close());
        codes.closedSession = code(() => session.push(new Float32Array(160)));
        model.close();
        codes.modelCloseTwice = code(() => model.close());
        codes.closedModel = code(() => model.listen(options));
        return codes;
      },
      LISTEN,
    );
    expect(codes).toEqual({
      text: 'invalid_argument',
      language: 'invalid_argument',
      afterFinish: 'invalid_state',
      closeTwice: 'ok',
      closedSession: 'invalid_state',
      modelCloseTwice: 'ok',
      closedModel: 'invalid_state',
    });
  });

  test('speaks, and cancels', async ({ page }) => {
    const spoken = await inPage(
      page,
      async (vm, id) => {
        const model = await vm.loadModel(id, { baseUrl: '/models' });
        const say = async (cancel) => {
          const session = model.speak({ language: 'en' });
          session.push('Hello there. How are you?');
          session.finish();
          const heard = { types: [], peak: 0, rates: [] };
          for await (const event of session) {
            heard.types.push(event.type);
            if (event.type !== 'audio') continue;
            heard.rates.push(event.sampleRate);
            heard.peak = event.samples.reduce((peak, s) => Math.max(peak, Math.abs(s)), heard.peak);
            if (cancel) session.cancel();
          }
          return heard;
        };
        return { whole: await say(false), cut: await say(true) };
      },
      SPEAK,
    );
    expect(spoken.whole.peak).toBeGreaterThan(0.05);
    expect(new Set(spoken.whole.rates)).toEqual(new Set([24000]));
    expect(spoken.whole.types.at(-1)).toBe('done');
    expect(spoken.cut.types).toEqual(['audio', 'cancelled']);
  });
});
