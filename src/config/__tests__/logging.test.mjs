import assert from 'node:assert/strict';
import test from 'node:test';
import { withServer } from './vite-harness.mjs';

test('logging types expose the canonical set', async () => {
  await withServer(async (vite) => {
    const { LOG_TYPES } = await vite.ssrLoadModule('/src/types/logging.ts');
    assert.deepEqual(LOG_TYPES, [
      'app',
      'config',
      'group',
      'resource',
      'opencode',
      'http',
      'mcp_proxy',
      'power',
      'island',
      'logging',
    ]);
  });
});

test('logging facades stay lazy and never retain payloads, results, or private failures in shared state', async () => {
  await withServer(async (vite) => {
    const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');
    const calls = [];
    const state = { enabled: false, recording: false, directory: '/private/logs', error: null, droppedRecords: 0 };
    const page = {
      records: [
        {
          schemaVersion: 1,
          timestamp: '2026-11-01T00:00:00Z',
          sessionId: 'private-session',
          sequence: 1,
          operationId: 'private-operation',
          type: 'config',
          status: 'success',
          event: 'config_saved',
          message: 'Configuration saved',
          durationMs: null,
          errorCode: null,
          context: { step: 'write', count: 1, targetWritten: true },
        },
      ],
      nextCursor: null,
      invalidLines: 0,
    };
    let failure;
    let finish;
    const pending = new Promise((resolve) => {
      finish = resolve;
    });
    const adapter = {
      getLoggingState: async () => {
        calls.push(['get_logging_state']);
        if (failure) throw failure;
        await pending;
        return state;
      },
      setLoggingEnabled: async (enabled) => {
        calls.push(['set_logging_enabled', { enabled }]);
        if (failure) throw failure;
        await pending;
        return state;
      },
      queryLogs: async (query) => {
        calls.push(['query_logs', { query }]);
        if (failure) throw failure;
        await pending;
        return page;
      },
      openLogsDirectory: async () => {
        calls.push(['open_logs_directory']);
        if (failure) throw failure;
        await pending;
      },
      clearLogs: async () => {
        calls.push(['clear_logs']);
        if (failure) throw failure;
        await pending;
        return state;
      },
    };
    const store = createConfigStore(adapter, false, false);
    const before = JSON.stringify(store);
    assert.deepEqual(calls, []);
    const query = { operationId: 'private-operation', cursor: 'private-cursor', limit: 10 };
    const cases = [
      ['getLoggingState', [], ['get_logging_state'], state],
      ['setLoggingEnabled', [false], ['set_logging_enabled', { enabled: false }], state],
      ['queryLogs', [query], ['query_logs', { query }], page],
      ['openLogsDirectory', [], ['open_logs_directory'], undefined],
      ['clearLogs', [], ['clear_logs'], state],
    ];
    const requests = cases.map(([method, args, expected]) => {
      const request = store[method](...args);
      assert.deepEqual(calls.at(-1), expected);
      assert.equal(JSON.stringify(store), before);
      return request;
    });
    finish(undefined);
    const results = await Promise.all(requests);
    for (const [index, result] of results.entries()) assert.equal(result, cases[index][3]);
    assert.equal(JSON.stringify(store), before);
    failure = { code: 'conflict', message: 'private failure', detail: { path: '/private/logs' } };
    for (const [method, args, expected] of cases) {
      const count = calls.length;
      await assert.rejects(store[method](...args), (cause) => cause === failure);
      assert.equal(calls.length, count + 1);
      assert.deepEqual(calls.at(-1), expected);
      assert.equal(JSON.stringify(store), before);
    }
  });
});

test('global initialization and refresh never prefetch logging or add logging preferences', async () => {
  await withServer(async (vite) => {
    const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');
    const calls = [];
    const preferences = { theme: 'dark', locale: 'en', defaultPlugin: 'native' };
    const adapter = {
      loadAppState: async () => {
        calls.push(['load_app_state', undefined]);
        return { providers: [], agents: [], groups: [], preferences };
      },
      opencodeListModels: async (provider) => {
        calls.push(['opencode_list_models', { provider }]);
        return [];
      },
    };
    const store = createConfigStore(adapter);
    await store.refresh();
    assert.deepEqual(calls, [
      ['opencode_list_models', { provider: undefined }],
      ['load_app_state', undefined],
      ['opencode_list_models', { provider: undefined }],
      ['load_app_state', undefined],
    ]);
    assert.deepEqual(store.preferences, preferences);
    assert.equal(store.loading, false);
  });
});
