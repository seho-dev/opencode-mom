import assert from 'node:assert/strict';
import test from 'node:test';
import { withServer } from './vite-harness.mjs';

test('MOM HTTP and MCP proxy adapter use authenticated HTTP routes with exact payloads', async () => {
  await withServer(async (vite) => {
    const { createTransportBootstrap } = await vite.ssrLoadModule('/src/config/transport.ts');
    const saved = {
      isTauri: globalThis.isTauri,
      window: globalThis.window,
      fetch: globalThis.fetch,
    };
    globalThis.isTauri = false;
    globalThis.window = { location: { origin: 'http://localhost:5173' } };

    const state = {
      actual: true,
      desired: true,
      actualState: 'running',
      desiredState: true,
      boundAddr: '127.0.0.1:23456',
      port: 23456,
      allowLan: false,
      totalServices: 1,
      enabledServices: 1,
      activeUnits: 0,
      activeSessions: 0,
      availableUnits: 32,
      maxUnits: 32,
      securityErrors: [],
      services: [],
      revision: 1,
      generation: 1,
    };
    const settings = { enabled: true, idleTimeout: 300, maxUnits: 32, revision: 1 };
    const server = {
      id: 'srv-1',
      name: 'Test Server',
      enabled: true,
      command: ['echo', 'hello'],
      cwd: '/tmp',
      env: {},
      protocol: 'auto',
      startupTimeout: 30,
      executionTimeout: 300,
    };
    const calls = [];
    const endpointBase = 'http://localhost:5173/api/v1';
    globalThis.fetch = async (url, init) => {
      calls.push({
        path: url.replace(endpointBase, ''),
        method: init.method,
        body: init.body ? JSON.parse(init.body) : undefined,
      });
      const pick = (value) => ({ ok: true, status: 200, json: async () => ({ ok: true, data: value }) });
      if (url.endsWith('/proxy/state')) return pick(state);
      if (url.endsWith('/external-http/settings')) {
        return pick(init.method === 'PUT' ? undefined : { port: 18765, allowLan: false });
      }
      if (url.endsWith('/proxy/settings')) {
        return pick(init.method === 'PUT' ? undefined : settings);
      }
      if (url.endsWith('/external-http/key/rotate')) return pick('test-secret-token-12345');
      if (url.includes('/proxy/servers/import')) {
        return pick({ ...server, id: 'imported', name: JSON.parse(init.body).serverName });
      }
      if (url.endsWith('/proxy/servers/create') || url.endsWith('/proxy/servers/update'))
        return pick(JSON.parse(init.body).server);
      if (url.endsWith('/proxy/processes/close')) return pick(undefined);
      if (url.includes('/proxy/servers/')) return pick({ ...server, id: url.slice(url.lastIndexOf('/') + 1) });
      return pick(undefined);
    };
    try {
      const { adapter } = createTransportBootstrap();

      assert.deepEqual(await adapter.getMcpProxyState(), state);
      assert.deepEqual(calls.at(-1), { path: '/proxy/state', method: 'GET', body: undefined });

      assert.deepEqual(await adapter.getMomHttpSettings(), { port: 18765, allowLan: false });
      assert.deepEqual(calls.at(-1), { path: '/external-http/settings', method: 'GET', body: undefined });
      await adapter.setMomHttpSettings({ port: 23456, allowLan: true });
      assert.deepEqual(calls.at(-1), {
        path: '/external-http/settings',
        method: 'PUT',
        body: { port: 23456, allowLan: true },
      });

      assert.deepEqual(await adapter.getMcpProxySettings(), settings);
      assert.deepEqual(calls.at(-1), { path: '/proxy/settings', method: 'GET', body: undefined });

      await adapter.saveMcpProxySettings(settings, 1);
      assert.deepEqual(calls.at(-1), {
        path: '/proxy/settings',
        method: 'PUT',
        body: { settings, expectedRevision: 1 },
      });

      assert.equal(await adapter.rotateMomHttpKey(), 'test-secret-token-12345');
      assert.deepEqual(calls.at(-1), { path: '/external-http/key/rotate', method: 'POST', body: {} });

      assert.equal((await adapter.getMcpProxyServer('srv-1')).id, 'srv-1');
      assert.deepEqual(calls.at(-1), { path: '/proxy/servers/srv-1', method: 'GET', body: undefined });

      assert.equal((await adapter.createMcpProxyServer(server, 2)).id, 'srv-1');
      assert.deepEqual(calls.at(-1), {
        path: '/proxy/servers/create',
        method: 'POST',
        body: { server, expectedRevision: 2 },
      });

      assert.equal((await adapter.updateMcpProxyServer(server, 3)).id, 'srv-1');
      assert.deepEqual(calls.at(-1), {
        path: '/proxy/servers/update',
        method: 'POST',
        body: { server, expectedRevision: 3 },
      });

      await adapter.deleteMcpProxyServer('srv-1', 4);
      assert.deepEqual(calls.at(-1), {
        path: '/proxy/servers/delete',
        method: 'POST',
        body: { id: 'srv-1', expectedRevision: 4 },
      });

      const imported = await adapter.importMcpProxyServer({
        sourceScope: 'global',
        serverName: 'fs',
        expectedSourcePath: '/tmp/opencode.json',
      });
      assert.equal(imported.name, 'fs');
      assert.deepEqual(calls.at(-1), {
        path: '/proxy/servers/import',
        method: 'POST',
        body: { sourceScope: 'global', serverName: 'fs', expectedSourcePath: '/tmp/opencode.json' },
      });

      await adapter.closeMcpProxyUnit({ unitId: 'unit-99', expectedGeneration: 5 });
      assert.deepEqual(calls.at(-1), {
        path: '/proxy/processes/close',
        method: 'POST',
        body: { unitId: 'unit-99', expectedGeneration: 5 },
      });
    } finally {
      for (const key of ['isTauri', 'window', 'fetch']) {
        if (saved[key] === undefined) delete globalThis[key];
        else globalThis[key] = saved[key];
      }
    }
  });
});

test('ConfigStore MCP proxy facades are lazy pass-throughs and do not trigger run() or draftRecovery', async () => {
  await withServer(async (vite) => {
    const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');

    let failOnSave = false;
    const httpSettings = { port: 18765, allowLan: false };
    let savedHttpSettings;
    let failOnHttpSave = false;
    const adapter = {
      loadAppState: async () => ({
        groups: [],
        projects: [],
        selectedGroupId: null,
        selectedProjectId: null,
        preferences: { theme: 'dark', locale: 'en' },
        providers: [],
        agents: [],
      }),
      getMcpProxyState: async () => ({
        actual: false,
        desired: false,
        actualState: 'stopped',
        desiredState: false,
        boundAddr: null,
        port: 23456,
        allowLan: false,
        totalServices: 0,
        enabledServices: 0,
        activeUnits: 0,
        activeSessions: 0,
        availableUnits: 32,
        maxUnits: 32,
        securityErrors: [],
        services: [],
        revision: 1,
        generation: 1,
      }),
      getMomHttpSettings: async () => httpSettings,
      setMomHttpSettings: async (settings) => {
        if (failOnHttpSave) throw new Error('HTTP save failed');
        savedHttpSettings = settings;
      },
      getMcpProxySettings: async () => ({
        enabled: true,
        idleTimeout: 300,
        maxUnits: 32,
        revision: 1,
      }),
      saveMcpProxySettings: async () => {
        if (failOnSave) {
          const err = new Error('failed');
          err.code = 'validation_failed';
          throw err;
        }
      },
      rotateMomHttpKey: async () => 'key-abc',
      getMcpProxyServer: async (id) => ({
        id,
        name: 'Srv',
        enabled: true,
        command: ['sh'],
        cwd: '',
        env: {},
        protocol: 'auto',
        startupTimeout: 30,
        executionTimeout: 300,
      }),
      createMcpProxyServer: async (s) => s,
      updateMcpProxyServer: async (s) => s,
      deleteMcpProxyServer: async () => undefined,
      importMcpProxyServer: async (req) => ({
        id: 'imp',
        name: req.serverName,
        enabled: true,
        command: ['sh'],
        cwd: '',
        env: {},
        protocol: 'auto',
        startupTimeout: 30,
        executionTimeout: 300,
      }),
      closeMcpProxyUnit: async () => undefined,
    };

    const store = createConfigStore(adapter, false, false);

    const state = await store.getMcpProxyState();
    assert.equal(state.actualState, 'stopped');
    assert.equal(state.desiredState, false);
    assert.equal(state.boundAddr, null);

    assert.equal(await store.getMomHttpSettings(), httpSettings);
    const nextHttpSettings = { port: 23456, allowLan: true };
    await store.setMomHttpSettings(nextHttpSettings);
    assert.equal(savedHttpSettings, nextHttpSettings);
    failOnHttpSave = true;
    await assert.rejects(store.setMomHttpSettings(nextHttpSettings), /HTTP save failed/);
    assert.equal(store.draftRecovery, null);
    assert.equal(store.saving, false);

    const settings = await store.getMcpProxySettings();
    assert.equal(settings.idleTimeout, 300);

    // Save should not set store draftRecovery on failure
    failOnSave = true;
    await assert.rejects(store.saveMcpProxySettings(settings, 1));
    assert.equal(store.draftRecovery, null);

    const key = await store.rotateMomHttpKey();
    assert.equal(key, 'key-abc');
  });
});

test('MOM HTTP token rotation stays lazy, untracked and secret-local without Proxy reads or global refresh', async () => {
  await withServer(async (vite) => {
    const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');
    const calls = [];
    let finish;
    let failure;
    const pending = new Promise((resolve) => {
      finish = resolve;
    });
    const adapter = {
      rotateMomHttpKey: async () => {
        calls.push(['rotateMomHttpKey']);
        if (failure) throw failure;
        return pending;
      },
    };
    const store = createConfigStore(adapter, false, false);
    assert.deepEqual(calls, []);
    const before = JSON.stringify(store);
    const rotating = store.rotateMomHttpKey();
    assert.deepEqual(calls, [['rotateMomHttpKey']]);
    assert.equal(store.saving, false);
    assert.equal(store.loading, false);
    assert.equal(store.error, null);
    assert.equal(store.notice, null);
    assert.equal(store.draftRecovery, null);
    finish('one-time-private-http-token');
    assert.equal(await rotating, 'one-time-private-http-token');
    assert.equal(JSON.stringify(store), before);
    failure = { code: 'configuration_failed', message: 'private-rotation-failure', detail: 'private-detail' };
    await assert.rejects(store.rotateMomHttpKey(), (cause) => cause === failure);
    assert.equal(JSON.stringify(store), before);
    assert.deepEqual(calls, [['rotateMomHttpKey'], ['rotateMomHttpKey']]);
  });
});
