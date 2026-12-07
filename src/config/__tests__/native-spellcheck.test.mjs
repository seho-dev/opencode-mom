import assert from 'node:assert/strict';
import test from 'node:test';
import { withServer } from './vite-harness.mjs';

// setNativeSpellcheck persistence and rollback — #27
// DOM behavior (syncPreferencesToDom) is not observable here: the store runs in
// SSR context via Vite where document is undefined and the guard short-circuits.

test('setNativeSpellcheck persists and updates preferences optimistically', async () => {
  await withServer(async (vite) => {
    const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');
    const saved = [];
    const store = createConfigStore(
      {
        savePreferences: async (prefs) => {
          saved.push(prefs);
        },
      },
      false,
      false,
    );

    assert.equal(store.preferences.nativeSpellcheck, undefined, 'absent by default');

    await store.setNativeSpellcheck(true);
    assert.equal(store.preferences.nativeSpellcheck, true, 'enabled after save');
    assert.equal(saved.length, 1);
    assert.equal(saved[0].nativeSpellcheck, true);

    await store.setNativeSpellcheck(false);
    assert.equal(store.preferences.nativeSpellcheck, false, 'explicit false distinguishable from default');
    assert.equal(saved.length, 2);
    assert.equal(saved[1].nativeSpellcheck, false);
  });
});

test('setNativeSpellcheck rejects on save failure so the caller can show an error', async () => {
  await withServer(async (vite) => {
    const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');
    const store = createConfigStore(
      {
        savePreferences: async () => {
          throw new Error('disk full');
        },
      },
      false,
      false,
    );

    const previous = { ...store.preferences };
    // Optimistic update fires before the promise settles.
    const save = store.setNativeSpellcheck(true);
    assert.equal(store.preferences.nativeSpellcheck, true, 'optimistic update visible immediately');

    await assert.rejects(
      save,
      (err) => err?.message === 'disk full' || err?.detail?.message === 'disk full',
      'error propagates to caller for toast handling',
    );
    assert.deepEqual(store.preferences, previous, 'rolled back to previous on failure');
  });
});

test('applyPreferences carrying nativeSpellcheck null/undefined resets to no stored preference', async () => {
  await withServer(async (vite) => {
    const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');
    const saved = [];
    const store = createConfigStore({ savePreferences: async (p) => saved.push(p) }, false, false);

    // Establish an explicit value first.
    await store.setNativeSpellcheck(true);
    assert.equal(store.preferences.nativeSpellcheck, true);

    // A snapshot from the backend without the field resets to absent.
    store.applyPreferences({ theme: 'dark', locale: 'en', defaultPlugin: 'native' });
    assert.equal(
      store.preferences.nativeSpellcheck,
      undefined,
      'applyPreferences with absent field resets to no stored preference',
    );
  });
});
