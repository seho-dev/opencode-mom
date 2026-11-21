import assert from 'node:assert/strict';
import test from 'node:test';
import { deferred, withServer } from './vite-harness.mjs';

const state = (id) => ({
  providers: [],
  agents: [],
  groups: [{ id, type: 'opencode' }],
  preferences: { theme: 'dark', locale: 'en' },
});

test('failed theme and locale persistence rolls back without rejecting fire-and-forget callers', async () => {
  await withServer(async (vite) => {
    const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');
    const store = createConfigStore(
      {
        savePreferences: async () => {
          throw new Error('disk is read-only');
        },
      },
      false,
      false,
    );
    const previous = { ...store.preferences };
    const themeSave = store.setTheme('light');
    assert.equal(store.preferences.theme, 'light');
    await assert.doesNotReject(themeSave);
    assert.deepEqual(store.preferences, previous);
    assert.equal(store.error?.message, 'disk is read-only');

    const localeSave = store.setLocale('zh');
    assert.equal(store.preferences.locale, 'zh');
    await assert.doesNotReject(localeSave);
    assert.deepEqual(store.preferences, previous);
    assert.equal(store.error?.message, 'disk is read-only');
  });
});

test('token usage records store delegates without arguments or refreshing configuration', async () => {
  await withServer(async (vite) => {
    const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');
    const calls = [];
    const records = [{ time: 1791030514564, input: 100, output: 20 }];
    const store = createConfigStore(
      {
        loadAppState: async () => {
          calls.push('loadAppState');
          return state('initial');
        },
        opencodeTokenUsageRecords: async (...args) => {
          calls.push(args);
          return records;
        },
      },
      false,
    );
    await new Promise(setImmediate);
    assert.strictEqual(await store.loadTokenUsageRecords(), records);
    assert.deepEqual(calls, ['loadAppState', []]);
  });
});

test('startup, save, and full refresh use the correct splash and reload paths', async () => {
  await withServer(async (vite) => {
    const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');
    const states = [];
    const catalogs = [];
    const save = deferred();
    const store = createConfigStore({
      loadAppState() {
        const request = deferred();
        states.push(request);
        return request.promise;
      },
      opencodeListModels() {
        const request = deferred();
        catalogs.push(request);
        return request.promise;
      },
      saveGroup() {
        return save.promise;
      },
    });

    assert.equal(store.splashLoading, true);
    assert.equal(store.loading, true);
    assert.equal(states.length, 1);
    assert.equal(catalogs.length, 1);
    states[0].resolve(state('initial'));
    await new Promise(setImmediate);
    assert.equal(store.loading, false);
    assert.equal(store.splashLoading, true);
    catalogs[0].resolve([]);
    await new Promise(setImmediate);
    assert.equal(store.splashLoading, false);
    assert.equal(store.groups[0].id, 'initial');

    const savedGroup = { id: 'saved' };
    const saving = store.saveGroup(savedGroup);
    assert.equal(store.splashLoading, false);
    assert.equal(states.length, 1);
    save.resolve();
    await new Promise(setImmediate);
    assert.equal(states.length, 2);
    assert.equal(catalogs.length, 2);
    assert.equal(store.loading, true);
    assert.equal(store.splashLoading, false);
    states[1].resolve(state('after-save'));
    await new Promise(setImmediate);
    assert.equal(store.loading, false);
    assert.equal(store.splashLoading, false);
    catalogs[1].resolve([]);
    await saving;
    assert.equal(store.groups[0].id, 'after-save');
    assert.equal(store.splashLoading, false);
    assert.equal(catalogs.length, 2);

    const refreshing = store.refreshAll();
    assert.equal(store.splashLoading, false);
    assert.equal(states.length, 3);
    assert.equal(catalogs.length, 3);
    states[2].resolve(state('refreshed'));
    await new Promise(setImmediate);
    assert.equal(store.groups[0].id, 'refreshed');
    assert.equal(store.splashLoading, false);
    const catalog = [{ modelId: 'new-model' }];
    catalogs[2].resolve(catalog);
    await refreshing;
    assert.deepEqual(store.catalog, catalog);
    assert.equal(store.splashLoading, false);
    assert.equal(store.error, null);

    const failing = store.refreshAll();
    assert.equal(store.splashLoading, false);
    assert.equal(states.length, 4);
    assert.equal(catalogs.length, 4);
    states[3].resolve(state('after-failure'));
    catalogs[3].reject(new Error('catalog unavailable'));
    await assert.rejects(failing, { code: 'ipc_error', message: 'catalog unavailable' });
    assert.equal(store.groups[0].id, 'after-failure');
    assert.equal(store.catalogError, null);
    assert.equal(store.error?.message, 'catalog unavailable');
    assert.equal(store.splashLoading, false);
    assert.deepEqual(store.catalog, catalog);
  });
});

test('OpenCode reload invokes the selected service before full refresh and skips refresh on failure', async () => {
  await withServer(async (vite) => {
    const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');
    const commands = [];
    let reload = deferred();
    let catalog;
    const adapter = {
      loadAppState: async () => {
        commands.push('load_app_state');
        return state('initial');
      },
      opencodeListModels: async () => {
        commands.push('opencode_list_models');
        return catalog?.promise ?? [];
      },
      opencodeReload: async () => {
        commands.push('opencode_reload');
        return reload.promise;
      },
    };
    const store = createConfigStore(adapter);
    await new Promise(setImmediate);
    assert.deepEqual(commands, ['opencode_list_models', 'load_app_state']);

    const success = store.reloadOpencode();
    assert.equal(store.reloading, true);
    assert.equal(store.splashLoading, true);
    await store.reloadOpencode();
    assert.deepEqual(commands, ['opencode_list_models', 'load_app_state', 'opencode_reload']);
    catalog = deferred();
    reload.resolve();
    await new Promise(setImmediate);
    assert.equal(store.loading, false);
    assert.equal(store.reloading, true);
    assert.equal(store.splashLoading, true);
    catalog.resolve([]);
    await success;
    assert.deepEqual(commands, [
      'opencode_list_models',
      'load_app_state',
      'opencode_reload',
      'opencode_list_models',
      'load_app_state',
    ]);
    assert.equal(store.reloading, false);
    assert.equal(store.splashLoading, false);
    assert.equal(store.error, null);

    reload = deferred();
    const failure = store.reloadOpencode();
    assert.equal(store.splashLoading, true);
    reload.reject({ code: 'configuration_failed', message: 'OpenCode reload failed' });
    await assert.rejects(failure, (error) => {
      assert.deepEqual(error, { code: 'configuration_failed', message: 'OpenCode reload failed', detail: undefined });
      return true;
    });
    assert.deepEqual(commands, [
      'opencode_list_models',
      'load_app_state',
      'opencode_reload',
      'opencode_list_models',
      'load_app_state',
      'opencode_reload',
    ]);
    assert.equal(store.error?.message, 'OpenCode reload failed');
    // Unclassified failures do not invent outcome evidence.
    assert.equal(store.error?.outcome, undefined);
    assert.equal(store.splashLoading, false);
    assert.equal(store.reloading, false);

    reload = deferred();
    catalog = deferred();
    const catalogFailure = store.reloadOpencode();
    reload.resolve();
    await new Promise(setImmediate);
    assert.equal(store.splashLoading, true);
    catalog.reject(new Error('catalog unavailable'));
    // Reload ACK succeeded, so the follow-up refresh failure reports an applied mutation.
    await assert.rejects(catalogFailure, {
      code: 'ipc_error',
      message: 'catalog unavailable',
      outcome: { disposition: 'applied' },
    });
    assert.equal(store.error?.message, 'catalog unavailable');
    assert.deepEqual(store.error?.outcome, { disposition: 'applied' });
    assert.equal(store.catalogError, null);
    assert.equal(store.splashLoading, false);
    assert.equal(store.reloading, false);
  });
});

test('automatic refreshes update the catalog once without failing successful mutations', async () => {
  await withServer(async (vite) => {
    const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');
    let catalogCalls = 0;
    let stateCalls = 0;
    let failCatalog = false;
    // Field editors are the only provider/model write path: the adapter surface has no legacy commands.
    const operations = [
      ['createProvider', [{ name: 'provider', fields: {} }]],
      ['updateProvider', [{ id: 'provider', expectedRevision: 'rev', fields: {} }]],
      ['deleteProvider', ['provider']],
      ['createModel', [{ providerId: 'provider', id: 'model', fields: {} }]],
      ['updateModel', [{ ref: 'provider/model', expectedRevision: 'rev', fields: {} }]],
      ['deleteModel', ['provider/model']],
      ['createAgent', [{}]],
      ['updateAgent', [{}]],
      ['deleteAgent', ['agent']],
      ['saveGroup', [{}]],
      ['deleteGroup', ['group']],
      ['switchGroup', ['group']],
    ];
    const store = createConfigStore({
      loadAppState() {
        stateCalls += 1;
        return Promise.resolve(state(`state-${stateCalls}`));
      },
      opencodeListModels() {
        catalogCalls += 1;
        return failCatalog ? Promise.reject(new Error('catalog unavailable')) : Promise.resolve([]);
      },
      createProviderFields: () => Promise.resolve({}),
      updateProviderFields: () => Promise.resolve({}),
      createModelFields: () => Promise.resolve({}),
      updateModelFields: () => Promise.resolve({}),
      ...Object.fromEntries(
        operations
          .filter(([name]) => !['createProvider', 'updateProvider', 'createModel', 'updateModel'].includes(name))
          .map(([name]) => [name, () => Promise.resolve()]),
      ),
    });
    await new Promise(setImmediate);
    assert.equal(catalogCalls, 1);
    for (const [name, args] of operations) {
      failCatalog = name === 'createProvider' || name === 'switchGroup';
      await store[name](...args);
      assert.equal(catalogCalls, stateCalls, `${name} must refresh the catalog exactly once`);
      assert.equal(store.groups[0].id, `state-${stateCalls}`);
      assert.equal(store.catalogError?.message, failCatalog ? 'catalog unavailable' : undefined);
      assert.equal(store.error, null);
      assert.equal(store.draftRecovery, null);
    }
    assert.equal(store.splashLoading, false);
    failCatalog = true;
    const before = stateCalls;
    await store.reloadKeepingDraft();
    assert.equal(stateCalls, before + 1);
    assert.equal(catalogCalls, stateCalls);
    await store.discardDraftAndRefresh();
    assert.equal(stateCalls, before + 2);
    assert.equal(catalogCalls, stateCalls);
    assert.equal(store.splashLoading, false);
  });
});

test('startup catalog failure still closes splash without an unhandled rejection', async () => {
  await withServer(async (vite) => {
    const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');
    const store = createConfigStore({
      loadAppState: () => Promise.resolve(state('initial')),
      opencodeListModels: () => Promise.reject(new Error('catalog unavailable')),
    });
    await new Promise(setImmediate);
    assert.equal(store.loading, false);
    assert.equal(store.splashLoading, false);
    assert.equal(store.catalogError?.message, 'catalog unavailable');
    assert.equal(store.groups[0].id, 'initial');
  });
});

test('conflict recovery snapshots nested drafts and keeps or discards them on refresh', async () => {
  await withServer(async (vite) => {
    const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');
    let stateCalls = 0;
    const store = createConfigStore({
      loadAppState: () => Promise.resolve(state(`state-${++stateCalls}`)),
      opencodeListModels: () => Promise.resolve([]),
      saveGroup: () => Promise.reject({ code: 'conflict', message: 'Group changed on disk' }),
    });
    await new Promise(setImmediate);
    const draft = { id: 'draft', overrides: [{ model: { id: 'original' } }] };
    const initialResetVersion = store.formResetVersion;
    await assert.rejects(store.saveGroup(draft), { code: 'conflict', message: 'Group changed on disk' });
    assert.equal(store.draftRecovery?.operation, 'saveGroup');
    assert.equal(store.draftRecovery?.conflict, true);
    assert.deepEqual(store.draftRecovery?.payload, draft);
    assert.notStrictEqual(store.draftRecovery?.payload, draft);
    assert.notStrictEqual(store.draftRecovery?.payload.overrides, draft.overrides);
    draft.overrides[0].model.id = 'edited after conflict';

    await store.reloadKeepingDraft();
    assert.deepEqual(store.draftRecovery?.payload, {
      id: 'draft',
      overrides: [{ model: { id: 'original' } }],
    });
    assert.equal(store.error?.code, 'conflict');
    assert.equal(store.formResetVersion, initialResetVersion);
    assert.equal(store.groups[0].id, 'state-2');

    await store.discardDraftAndRefresh();
    assert.equal(store.draftRecovery, null);
    assert.equal(store.error, null);
    assert.equal(store.formResetVersion, initialResetVersion + 1);
    assert.equal(store.groups[0].id, 'state-3');
  });
});

test('selectedGroupId is independent of eligibility and switchGroup waits for refreshed state and catalog', async () => {
  await withServer(async (vite) => {
    const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');
    const groups = [
      { id: 'first', isEnabled: true },
      { id: 'second', isEnabled: true },
    ];
    const states = [];
    const catalogs = [];
    const switchRequest = deferred();
    const store = createConfigStore({
      loadAppState() {
        const request = deferred();
        states.push(request);
        return request.promise;
      },
      opencodeListModels() {
        const request = deferred();
        catalogs.push(request);
        return request.promise;
      },
      switchGroup(id) {
        assert.equal(id, 'first');
        return switchRequest.promise;
      },
    });
    assert.equal(store.selectedGroupId, null);
    states[0].resolve({ ...state('initial'), groups, selectedGroupId: 'second' });
    catalogs[0].resolve([]);
    await new Promise(setImmediate);
    assert.equal(store.selectedGroupId, 'second');
    assert.deepEqual(store.groups, groups);

    let completed = false;
    const switching = store.switchGroup('first').then(() => {
      completed = true;
    });
    assert.equal(store.selectedGroupId, 'second');
    assert.equal(states.length, 1);
    switchRequest.resolve();
    await new Promise(setImmediate);
    assert.equal(states.length, 2);
    assert.equal(store.selectedGroupId, 'second');
    assert.equal(store.switching, true);
    assert.equal(completed, false);
    states[1].resolve({ ...state('refreshed'), groups, selectedGroupId: 'first' });
    await new Promise(setImmediate);
    assert.equal(store.selectedGroupId, 'first');
    assert.deepEqual(store.groups, groups);
    assert.equal(store.switching, true);
    assert.equal(completed, false);
    catalogs[1].resolve([]);
    await switching;
    assert.equal(store.switching, false);
    assert.equal(completed, true);

    const legacyRefresh = store.refresh();
    states[2].resolve({ ...state('legacy'), groups });
    catalogs[2].resolve([]);
    await legacyRefresh;
    assert.equal(store.selectedGroupId, null);
    assert.deepEqual(store.groups, groups);

    const nullRefresh = store.refresh();
    states[3].resolve({ ...state('unselected'), groups, selectedGroupId: null });
    catalogs[3].resolve([]);
    await nullRefresh;
    assert.equal(store.selectedGroupId, null);
    assert.deepEqual(store.groups, groups);
  });
});

test('switchGroup keeps a successful mutation when its catalog refresh fails', async () => {
  await withServer(async (vite) => {
    const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');
    const switchRequest = deferred();
    let selected = 'initial';
    let failCatalog = false;
    const store = createConfigStore({
      loadAppState: () => Promise.resolve(state(selected)),
      opencodeListModels: () =>
        failCatalog ? Promise.reject(new Error('catalog unavailable')) : Promise.resolve([{ modelId: 'original' }]),
      switchGroup: (id) => {
        selected = id;
        return switchRequest.promise;
      },
    });
    await new Promise(setImmediate);
    const switching = store.switchGroup('second');
    assert.equal(store.switching, true);
    assert.equal(store.saving, true);
    switchRequest.resolve();
    await switching;
    assert.equal(store.groups[0].id, 'second');
    assert.equal(store.switching, false);
    assert.equal(store.saving, false);
    assert.equal(store.catalogError, null);
    assert.equal(store.error, null);

    failCatalog = true;
    await store.switchGroup('third');
    assert.equal(store.groups[0].id, 'third');
    assert.deepEqual(store.catalog, [{ modelId: 'original' }]);
    assert.equal(store.catalogError?.message, 'catalog unavailable');
    assert.equal(store.error, null);
    assert.equal(store.draftRecovery, null);
    assert.equal(store.switching, false);
    assert.equal(store.saving, false);
    assert.equal(store.loading, false);
  });
});

test('latest catalog request owns catalog, loading, and errors despite stale completions', async () => {
  await withServer(async (vite) => {
    const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');
    const requests = [];
    const store = createConfigStore({
      loadAppState: () => Promise.resolve(state('initial')),
      opencodeListModels: () => {
        const request = deferred();
        requests.push(request);
        return request.promise;
      },
    });
    requests[0].resolve([{ modelId: 'startup' }]);
    await new Promise(setImmediate);

    const older = store.refreshCatalog();
    const newer = store.refreshCatalog();
    requests[2].resolve([{ modelId: 'latest' }]);
    await newer;
    requests[1].resolve([{ modelId: 'stale' }]);
    await older;
    assert.deepEqual(store.catalog, [{ modelId: 'latest' }]);
    assert.equal(store.catalogLoading, false);

    const staleFailure = store.refreshCatalog();
    const latest = store.refreshCatalog();
    requests[4].resolve([{ modelId: 'newest' }]);
    await latest;
    requests[3].reject(new Error('stale failure'));
    await assert.rejects(staleFailure, { code: 'ipc_error', message: 'stale failure' });
    assert.equal(store.catalogError, null);
    assert.equal(store.catalogLoading, false);
    assert.deepEqual(store.catalog, [{ modelId: 'newest' }]);

    const failed = store.refreshCatalog();
    requests[5].reject(new Error('latest failure'));
    await assert.rejects(failed, { code: 'ipc_error', message: 'latest failure' });
    assert.equal(store.catalogError?.message, 'latest failure');
    assert.equal(store.catalogLoading, false);
    assert.deepEqual(store.catalog, [{ modelId: 'newest' }]);
  });
});

test('tray configuration skips service catalog work and latest state read wins over a hidden startup response', async () => {
  await withServer(async (vite) => {
    const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');
    const requests = [];
    let catalogCalls = 0;
    const store = createConfigStore(
      {
        loadAppState() {
          const request = deferred();
          requests.push(request);
          return request.promise;
        },
        opencodeListModels() {
          catalogCalls += 1;
          return Promise.resolve([]);
        },
      },
      false,
    );
    const shown = store.refresh();
    requests[1].resolve({ ...state('latest'), selectedGroupId: 'latest' });
    await shown;
    requests[0].resolve({ ...state('hidden-startup'), selectedGroupId: 'old' });
    await new Promise(setImmediate);
    assert.equal(store.selectedGroupId, 'latest');
    assert.equal(store.groups[0].id, 'latest');
    assert.equal(store.loading, false);
    assert.equal(store.error, null);
    assert.equal(catalogCalls, 0);
    const stale = store.refresh();
    const next = store.refresh();
    requests[3].resolve({ ...state('newest'), selectedGroupId: 'newest' });
    await next;
    requests[2].reject(new Error('stale read failure'));
    await stale;
    assert.equal(store.selectedGroupId, 'newest');
    assert.equal(store.error, null);
    assert.equal(catalogCalls, 0);
  });
});

test('uncertain preference outcomes keep the optimistic value and fence later setters', async () => {
  await withServer(async (vite) => {
    const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');
    const authoritative = { theme: 'dark', locale: 'en', defaultPlugin: 'native' };

    for (const disposition of ['unknown', 'partial', 'applied']) {
      let saveCalls = 0;
      const store = createConfigStore(
        {
          readPreferences: async () => authoritative,
          savePreferences: async () => {
            saveCalls += 1;
            throw { code: 'configuration_failed', message: 'write failed', outcome: { disposition } };
          },
        },
        false,
        false,
      );

      const writing = store.setTheme('light');
      assert.equal(store.preferences.theme, 'light', `${disposition}: optimistic value applied immediately`);
      assert.equal(store.preferencesBlocked, true, `${disposition}: blocked while the write is in flight`);
      await writing;
      assert.equal(store.preferences.theme, 'light', `${disposition}: optimistic value kept, not rolled back`);
      assert.equal(store.preferencesBlocked, true, `${disposition}: fence stays after an uncertain failure`);
      await new Promise(setImmediate);
      assert.equal(saveCalls, 1, `${disposition}: no automatic retry`);

      // A fenced setter neither dispatches nor mutates; busy is observable on the propagating setter.
      await assert.rejects(store.setDefaultPlugin('slim'), (cause) => {
        assert.equal(cause.code, 'busy');
        assert.deepEqual(cause.outcome, { disposition: 'not_dispatched' });
        return true;
      });
      assert.equal(saveCalls, 1, `${disposition}: fenced setter did not dispatch`);
      assert.equal(store.preferences.theme, 'light');
      assert.equal(store.preferences.defaultPlugin, 'native');
    }
  });
});

test('definitive no-write preference outcomes roll back and release the fence', async () => {
  await withServer(async (vite) => {
    const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');

    for (const disposition of ['not_dispatched', 'not_applied']) {
      let saveCalls = 0;
      const store = createConfigStore(
        {
          readPreferences: async () => ({ theme: 'dark', locale: 'en', defaultPlugin: 'native' }),
          savePreferences: async () => {
            saveCalls += 1;
            throw { code: 'configuration_failed', message: 'write failed', outcome: { disposition } };
          },
        },
        false,
        false,
      );
      const previous = { ...store.preferences };

      const writing = store.setTheme('light');
      assert.equal(store.preferences.theme, 'light', `${disposition}: optimistic before the response`);
      await writing;
      await new Promise(setImmediate);
      assert.deepEqual(store.preferences, previous, `${disposition}: rolled back`);
      assert.equal(store.preferencesBlocked, false, `${disposition}: fence released`);
      assert.equal(saveCalls, 1, `${disposition}: no automatic retry`);

      // A fresh user action dispatches again; it is not an automatic replay of the failed write.
      await assert.rejects(store.setDefaultPlugin('slim'), {
        code: 'configuration_failed',
        outcome: { disposition },
      });
      assert.equal(saveCalls, 2);
    }
  });
});

test('a second theme or locale setter during an in-flight write is blocked without dispatching a merged object', async () => {
  await withServer(async (vite) => {
    const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');
    const save = deferred();
    const saved = [];
    const store = createConfigStore(
      {
        readPreferences: async () => ({ theme: 'dark', locale: 'en', defaultPlugin: 'native' }),
        savePreferences: async (next) => {
          saved.push(next);
          return save.promise;
        },
      },
      false,
      false,
    );

    const theme = store.setTheme('light');
    assert.equal(store.preferences.theme, 'light');
    const locale = store.setLocale('zh');
    assert.equal(store.preferences.locale, 'en', 'the blocked setter did not mutate locale');
    assert.equal(saved.length, 1, 'only the first write dispatched');
    assert.deepEqual(saved[0], { theme: 'light', locale: 'en', defaultPlugin: 'native' }, 'no merged whole object');

    save.resolve();
    await Promise.all([theme, locale]);
    await new Promise(setImmediate);
    assert.equal(saved.length, 1, 'no retry after the fence released');
    assert.equal(store.preferencesBlocked, false);
    assert.equal(store.preferences.locale, 'en');
  });
});

test('a state refresh overlapping a preference write never overwrites the optimistic preference', async () => {
  await withServer(async (vite) => {
    const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');
    const authoritative = { theme: 'dark', locale: 'en', defaultPlugin: 'native' };

    // Refresh started before the write; its state resolves while the write is in flight.
    {
      const save = deferred();
      const stateRead = deferred();
      const store = createConfigStore(
        {
          loadAppState: () => stateRead.promise,
          readPreferences: async () => authoritative,
          savePreferences: () => save.promise,
        },
        false,
        false,
      );
      const refresh = store.refresh();
      const writing = store.setTheme('light');
      assert.equal(store.preferences.theme, 'light');
      stateRead.resolve({ ...state('before-write'), preferences: authoritative });
      await refresh;
      assert.equal(
        store.preferences.theme,
        'light',
        'a refresh started before the write cannot revert the optimistic value',
      );
      save.resolve();
      await writing;
      assert.equal(store.preferences.theme, 'light');
    }

    // Refresh started during the write; its state resolves after the fence released.
    {
      const save = deferred();
      const stateRead = deferred();
      const store = createConfigStore(
        {
          loadAppState: () => stateRead.promise,
          readPreferences: async () => authoritative,
          savePreferences: () => save.promise,
        },
        false,
        false,
      );
      const writing = store.setTheme('light');
      const refresh = store.refresh();
      save.resolve();
      await writing;
      stateRead.resolve({ ...state('during-write'), preferences: authoritative });
      await refresh;
      assert.equal(
        store.preferences.theme,
        'light',
        'a refresh started during the write cannot revert the optimistic value',
      );
    }
  });
});

test('an authoritative read cannot clear an unknown or partial preference fence', async () => {
  await withServer(async (vite) => {
    const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');
    const authoritative = { theme: 'dark', locale: 'en', defaultPlugin: 'native' };

    // A GET only proves the current snapshot; cross-connection ordering means it
    // cannot prove an uncertain PUT was not delayed before admission. The fence
    // must survive the read, even though the displayed snapshot may refresh.
    for (const disposition of ['unknown', 'partial']) {
      let saveCalls = 0;
      let readCalls = 0;
      const store = createConfigStore(
        {
          loadAppState: async () => {
            throw new Error('refreshPreferences must not run a full state refresh');
          },
          readPreferences: async () => {
            readCalls += 1;
            return authoritative;
          },
          savePreferences: async () => {
            saveCalls += 1;
            throw { code: 'configuration_failed', message: 'write failed', outcome: { disposition } };
          },
        },
        false,
        false,
      );

      const writing = store.setTheme('light');
      assert.equal(store.preferences.theme, 'light');
      await writing;
      assert.equal(store.preferencesBlocked, true, `${disposition}: fenced after the uncertain failure`);
      assert.equal(readCalls, 0, `${disposition}: no automatic authoritative read`);
      await new Promise(setImmediate);
      assert.equal(saveCalls, 1, `${disposition}: no automatic write retry`);

      await store.refreshPreferences();
      assert.equal(readCalls, 1);
      assert.deepEqual(store.preferences, authoritative, `${disposition}: displayed snapshot refreshed by the read`);
      assert.equal(store.preferencesBlocked, true, `${disposition}: fence survives a successful read`);

      await assert.rejects(store.setDefaultPlugin('slim'), (cause) => {
        assert.equal(cause.code, 'busy');
        return true;
      });
      assert.equal(saveCalls, 1, `${disposition}: fenced setter still does not dispatch`);
      assert.deepEqual(store.preferences, authoritative, `${disposition}: blocked setter did not mutate the snapshot`);
    }
  });
});

test('an applied preference fence clears only after a successful authoritative read', async () => {
  await withServer(async (vite) => {
    const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');
    const authoritative = { theme: 'dark', locale: 'en', defaultPlugin: 'native' };
    let saveCalls = 0;
    let readCalls = 0;
    let failRead = false;
    const store = createConfigStore(
      {
        loadAppState: async () => {
          throw new Error('refreshPreferences must not run a full state refresh');
        },
        readPreferences: async () => {
          readCalls += 1;
          if (failRead) throw { code: 'service_unavailable', message: 'owner unreachable' };
          return authoritative;
        },
        // Acknowledged post-commit: the write applied, only the response failed.
        savePreferences: async () => {
          saveCalls += 1;
          throw { code: 'configuration_failed', message: 'write failed', outcome: { disposition: 'applied' } };
        },
      },
      false,
      false,
    );

    const writing = store.setTheme('light');
    assert.equal(store.preferences.theme, 'light');
    await writing;
    assert.equal(store.preferencesBlocked, true, 'applied outcome leaves the fence up until an explicit read');
    assert.equal(store.preferences.theme, 'light');
    assert.equal(readCalls, 0, 'no automatic authoritative read after an uncertain write');
    await new Promise(setImmediate);
    assert.equal(saveCalls, 1, 'no automatic write retry');

    failRead = true;
    await assert.rejects(store.refreshPreferences(), { code: 'service_unavailable', message: 'owner unreachable' });
    assert.equal(store.preferencesBlocked, true, 'a failed authoritative read keeps the fence');
    assert.equal(store.preferences.theme, 'light');
    assert.equal(readCalls, 1);
    assert.equal(saveCalls, 1);

    failRead = false;
    await store.refreshPreferences();
    assert.equal(readCalls, 2);
    assert.equal(store.preferencesBlocked, false, 'an applied outcome clears after a successful read');
    assert.deepEqual(store.preferences, authoritative, 'authoritative preferences replace the optimistic value');

    await assert.rejects(store.setDefaultPlugin('slim'), {
      code: 'configuration_failed',
      outcome: { disposition: 'applied' },
    });
    assert.equal(saveCalls, 2, 'a setter dispatches again only after the fence cleared');
  });
});

test('preference recovery preserves group draft recovery and never retries writes automatically', async () => {
  await withServer(async (vite) => {
    const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');
    let saveCalls = 0;
    const store = createConfigStore(
      {
        loadAppState: () => Promise.resolve(state('initial')),
        saveGroup: () => Promise.reject({ code: 'conflict', message: 'Group changed on disk' }),
        readPreferences: async () => ({ theme: 'dark', locale: 'en', defaultPlugin: 'native' }),
        savePreferences: async () => {
          saveCalls += 1;
          throw { code: 'configuration_failed', message: 'write failed', outcome: { disposition: 'unknown' } };
        },
      },
      false,
      false,
    );
    const draft = { id: 'draft', overrides: [{ model: { id: 'original' } }] };
    await assert.rejects(store.saveGroup(draft), { code: 'conflict', message: 'Group changed on disk' });
    const recovery = store.draftRecovery;
    assert.equal(recovery?.operation, 'saveGroup');

    await assert.rejects(store.setDefaultPlugin('slim'), { code: 'configuration_failed' });
    await new Promise(setImmediate);
    assert.equal(saveCalls, 1, 'no automatic retry of a failed preference write');

    await store.refreshPreferences();
    assert.strictEqual(store.draftRecovery, recovery, 'group draft recovery survives preference recovery');
    assert.deepEqual(store.draftRecovery?.payload, {
      id: 'draft',
      overrides: [{ model: { id: 'original' } }],
    });
  });
});

test('applyPreferences discards an island snapshot during an in-flight or uncertain write', async () => {
  await withServer(async (vite) => {
    const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');
    const islandSnapshot = { theme: 'light', locale: 'zh', defaultPlugin: 'slim' };
    const authoritative = { theme: 'dark', locale: 'en', defaultPlugin: 'native' };

    // In flight: the optimistic preference owns the value.
    const save = deferred();
    const writingStore = createConfigStore(
      {
        savePreferences: () => save.promise,
        readPreferences: async () => authoritative,
      },
      false,
      false,
    );
    const writing = writingStore.setTheme('light');
    writingStore.applyPreferences(islandSnapshot);
    assert.equal(writingStore.preferences.theme, 'light', 'in-flight write discards the island snapshot');
    save.resolve();
    await writing;
    assert.equal(writingStore.preferences.theme, 'light', 'discarded snapshot never reappears on commit');

    // Uncertain fence: a native snapshot cannot override the optimistic value either.
    const fencedStore = createConfigStore(
      {
        savePreferences: async () => {
          throw { code: 'configuration_failed', message: 'write failed', outcome: { disposition: 'unknown' } };
        },
        readPreferences: async () => authoritative,
      },
      false,
      false,
    );
    await fencedStore.setTheme('dark');
    assert.equal(fencedStore.preferencesBlocked, true);
    fencedStore.applyPreferences({ ...islandSnapshot, theme: 'light' });
    assert.equal(fencedStore.preferences.theme, 'dark', 'an uncertain fence discards the island snapshot');
  });
});

test('applyPreferences invalidates an aggregate refresh that started before it', async () => {
  await withServer(async (vite) => {
    const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');
    const stateRead = deferred();
    const aggregatePreferences = { theme: 'dark', locale: 'en', defaultPlugin: 'native' };
    const islandSnapshot = { theme: 'light', locale: 'zh', defaultPlugin: 'slim' };
    const store = createConfigStore(
      {
        loadAppState: () => stateRead.promise,
        readPreferences: async () => aggregatePreferences,
      },
      false,
      false,
    );

    const refresh = store.refresh();
    store.applyPreferences(islandSnapshot);
    assert.deepEqual(store.preferences, islandSnapshot, 'a snapshot with no pending write is applied immediately');

    stateRead.resolve({ ...state('aggregate'), preferences: aggregatePreferences });
    await refresh;
    assert.deepEqual(store.preferences, islandSnapshot, 'the older aggregate refresh cannot revert the snapshot');
  });
});

test('an ordinary refresh apply and a settled applyPreferences both take effect', async () => {
  await withServer(async (vite) => {
    const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');
    const aggregatePreferences = { theme: 'dark', locale: 'en', defaultPlugin: 'native' };
    const islandSnapshot = { theme: 'light', locale: 'zh', defaultPlugin: 'slim' };
    const store = createConfigStore(
      {
        loadAppState: () => Promise.resolve({ ...state('initial'), preferences: aggregatePreferences }),
        readPreferences: async () => aggregatePreferences,
      },
      false,
      false,
    );

    await store.refresh();
    assert.deepEqual(store.preferences, aggregatePreferences, 'a normal refresh still applies its snapshot');

    store.applyPreferences(islandSnapshot);
    assert.deepEqual(store.preferences, islandSnapshot, 'a snapshot with no pending write still applies');
  });
});
