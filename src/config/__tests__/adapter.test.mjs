import assert from 'node:assert/strict';
import test from 'node:test';
import { withServer } from './vite-harness.mjs';

const group = (id, type) => ({
  id,
  name: id,
  description: '',
  type,
  openCodeAgentOverrides: [],
  slimAgentOverrides: null,
  omoAgentOverrides: null,
  omoCategoryMappings: null,
  isEnabled: false,
  updatedAt: '',
});

test('native adapter exposes only the eleven platform-only methods with exact IPC names', async () => {
  await withServer(async (vite) => {
    const { createTauriAdapter } = await vite.ssrLoadModule('/src/config/adapter.ts');
    const calls = [];
    const adapter = createTauriAdapter(async (command, args) => {
      calls.push([command, args]);
      return command.startsWith('get_') || command.startsWith('pick_') ? 'result' : undefined;
    });
    assert.deepEqual(Object.keys(adapter).sort(), [
      'getAutostart',
      'getLidProtection',
      'hideTrayWindow',
      'openLogsDirectory',
      'openMainWindow',
      'openNotificationSettings',
      'openProjectPage',
      'pickProjectFolder',
      'quitApp',
      'setAutostart',
      'setLidProtection',
    ]);
    await adapter.openProjectPage('repository');
    await adapter.pickProjectFolder();
    await adapter.openNotificationSettings();
    await adapter.openLogsDirectory();
    await adapter.getAutostart();
    await adapter.setAutostart(true);
    await adapter.getLidProtection();
    await adapter.setLidProtection(false);
    await adapter.hideTrayWindow();
    await adapter.openMainWindow('models');
    await adapter.quitApp();
    assert.deepEqual(calls, [
      ['open_project_page', { page: 'repository' }],
      ['pick_project_folder', undefined],
      ['open_notification_settings', undefined],
      ['open_logs_directory', undefined],
      ['get_autostart', undefined],
      ['set_autostart', { enabled: true }],
      ['get_lid_protection', undefined],
      ['set_lid_protection', { enabled: false }],
      ['hide_tray_window', undefined],
      ['open_main_window', { section: 'models' }],
      ['quit_app', undefined],
    ]);
  });
});

test('group wire helpers convert persisted types and reject unknown wire values', async () => {
  await withServer(async (vite) => {
    const { groupTypeToWire, groupTypeFromWire } = await vite.ssrLoadModule('/src/config/adapter.ts');
    for (const [type, wire] of [
      ['native', 'opencode'],
      ['slim', 'slim'],
      ['omo', 'oh-my-openagent'],
    ]) {
      assert.equal(groupTypeToWire(type), wire);
      assert.equal(groupTypeFromWire(wire), type);
    }
    assert.throws(() => groupTypeFromWire('unknown'), { code: 'configuration_failed' });
    // Persisted group types are normalized by the HTTP transport at read/write boundaries.
    const normalized = (g) => ({ ...g, type: groupTypeFromWire(g.type) });
    assert.equal(normalized(group('native', 'opencode')).type, 'native');
    assert.equal(groupTypeToWire(normalized(group('omo', 'oh-my-openagent')).type), 'oh-my-openagent');
  });
});

test('transport normalizes group wire types and forwards exact payloads over HTTP', async () => {
  await withServer(async (vite) => {
    const saved = { isTauri: globalThis.isTauri, window: globalThis.window, fetch: globalThis.fetch };
    globalThis.isTauri = false;
    globalThis.window = { location: { origin: 'http://localhost:5173' } };
    const calls = [];
    globalThis.fetch = async (url, init) => {
      calls.push({ url, init });
      if (url.endsWith('/state'))
        return {
          ok: true,
          status: 200,
          json: async () => ({
            ok: true,
            data: {
              providers: [],
              agents: [],
              groups: [group('native', 'opencode'), group('slim', 'slim'), group('omo', 'oh-my-openagent')],
              preferences: { theme: 'dark', locale: 'en' },
            },
          }),
        };
      if (url.endsWith('/groups/save')) {
        const sent = JSON.parse(init.body).group;
        return { ok: true, status: 200, json: async () => ({ ok: true, data: sent }) };
      }
      return { ok: true, status: 200, json: async () => ({ ok: true, data: {} }) };
    };
    try {
      const { createTransportBootstrap } = await vite.ssrLoadModule('/src/config/transport.ts');
      const { adapter } = createTransportBootstrap();
      const state = await adapter.loadAppState();
      assert.deepEqual(
        state.groups.map(({ id, type }) => [id, type]),
        [
          ['native', 'native'],
          ['slim', 'slim'],
          ['omo', 'omo'],
        ],
      );
      for (const [type, wire] of [
        ['native', 'opencode'],
        ['slim', 'slim'],
        ['omo', 'oh-my-openagent'],
      ]) {
        const input = group(type, type);
        assert.equal((await adapter.saveGroup(input)).type, type);
        assert.equal(input.type, type);
        assert.equal(JSON.parse(calls.at(-1).init.body).group.type, wire);
      }
    } finally {
      for (const key of ['isTauri', 'window', 'fetch']) {
        if (saved[key] === undefined) delete globalThis[key];
        else globalThis[key] = saved[key];
      }
    }
  });
});

test('store relays exact adapter arguments, results, and errors without retrying', async () => {
  await withServer(async (vite) => {
    const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');
    const calls = [];
    const failure = { code: 'configuration_failed', message: 'Agent source changed' };
    const store = createConfigStore(
      {
        loadAppState: async () => ({
          providers: [],
          agents: [],
          groups: [],
          preferences: { theme: 'dark', locale: 'en' },
        }),
        opencodeListModels: async () => [],
        deleteAgent: async (...args) => {
          calls.push(['deleteAgent', args]);
        },
        updateAgent: async (...args) => {
          calls.push(['updateAgent', args]);
          throw failure;
        },
      },
      false,
      false,
    );
    await store.deleteAgent('custom', 'global_markdown');
    await store.deleteAgent('inline');
    assert.deepEqual(calls.slice(0, 2), [
      ['deleteAgent', ['custom', 'global_markdown', undefined]],
      ['deleteAgent', ['inline', undefined, undefined]],
    ]);
    for (const [storage, expectedContent] of [
      [
        'inline',
        '{"description":"original","system":"body","temperature":1.0,"nested":{"float":1.0,"large":9007199254740993}}',
      ],
      ['global_markdown', '---\ndescription: original\n---\nbody'],
    ]) {
      const agent = {
        id: 'helper',
        source: storage === 'inline' ? 'inline' : 'markdown',
        storage,
        mutation: { fields: { description: 'draft' }, expectedPath: '/resolved/helper', expectedContent },
      };
      const before = calls.length;
      await assert.rejects(store.updateAgent(agent), failure);
      assert.equal(calls.length, before + 1);
      assert.deepEqual(calls.at(-1), ['updateAgent', [agent, undefined]]);
      assert.equal(calls.at(-1)[1][0].mutation.expectedContent, expectedContent);
    }
  });
});
