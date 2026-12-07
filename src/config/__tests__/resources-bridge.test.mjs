import assert from 'node:assert/strict';
import test from 'node:test';
import { deferred, withServer } from './vite-harness.mjs';

// Maps a CommandAdapter method to its legacy IPC command name and argument shape.
// Test adapters are plain objects; calls are recorded in the shape assertions expect.
const METHODS = {
  loadAppState: ['load_app_state', () => undefined],
  opencodeListModels: ['opencode_list_models', (provider) => ({ provider })],
  opencodeTokenUsageRecords: ['opencode_token_usage_records', () => undefined],
  getAppInfo: ['get_app_info', () => undefined],
  checkForUpdates: ['check_for_updates', () => undefined],
  getOpenCodeInstallation: ['opencode_get_installation', () => undefined],
  checkOpenCodeUpdate: ['opencode_check_update', () => undefined],
  upgradeOpenCode: ['opencode_upgrade', (a, b, c) => ({ expectedBinaryPath: a, expectedVersion: b, targetVersion: c })],
  getOpenCodeServiceStatus: ['opencode_get_service_status', () => undefined],
  setOpenCodeServiceTarget: [
    'opencode_set_service_target',
    (url, password) => ({ url, ...(password === undefined ? {} : { password }) }),
  ],
  listAgents: ['list_agents', (projectId) => (projectId == null ? undefined : { projectId })],
  getAgent: ['get_agent', (id, projectId) => ({ id, ...(projectId == null ? {} : { projectId }) })],
  createAgent: ['create_agent', (agent, projectId) => ({ agent, ...(projectId == null ? {} : { projectId }) })],
  updateAgent: ['update_agent', (agent, projectId) => ({ agent, ...(projectId == null ? {} : { projectId }) })],
  deleteAgent: [
    'delete_agent',
    (id, storage, projectId) => ({ id, storage, ...(projectId == null ? {} : { projectId }) }),
  ],
  listMcps: ['list_mcps', (projectId) => (projectId == null ? undefined : { projectId })],
  getMcp: ['get_mcp', (name, projectId) => ({ name, ...(projectId == null ? {} : { projectId }) })],
  createMcp: ['create_mcp', (draft, projectId) => ({ draft, ...(projectId == null ? {} : { projectId }) })],
  updateMcp: ['update_mcp', (draft, projectId) => ({ draft, ...(projectId == null ? {} : { projectId }) })],
  deleteMcp: ['delete_mcp', (name, projectId) => ({ name, ...(projectId == null ? {} : { projectId }) })],
  listSkills: ['list_skills', (projectId) => (projectId == null ? undefined : { projectId })],
  getSkill: ['get_skill', (id, projectId) => ({ id, ...(projectId == null ? {} : { projectId }) })],
  createSkill: ['create_skill', (draft, projectId) => ({ draft, ...(projectId == null ? {} : { projectId }) })],
  updateSkill: ['update_skill', (draft, projectId) => ({ draft, ...(projectId == null ? {} : { projectId }) })],
  saveGroup: ['save_group', (group) => ({ group })],
  getAutostart: ['get_autostart', () => undefined],
  setAutostart: ['set_autostart', (enabled) => ({ enabled })],
  getLidProtection: ['get_lid_protection', () => undefined],
  setLidProtection: ['set_lid_protection', (enabled) => ({ enabled })],
  getProviderEditor: ['get_provider_editor', (id) => ({ id })],
  getModelEditor: ['get_model_editor', (ref) => ({ modelRef: ref })],
  createProviderFields: ['create_provider_fields', (value) => value],
  updateProviderFields: ['update_provider_fields', (value) => value],
  createModelFields: ['create_model_fields', (value) => value],
  updateModelFields: ['update_model_fields', ({ ref, ...value }) => ({ modelRef: ref, ...value })],
  deleteProvider: ['delete_provider', (id) => ({ id })],
  deleteModel: ['delete_model', (modelRef) => ({ modelRef })],
  addProject: ['add_project', (path) => ({ path })],
  removeProject: ['remove_project', (id) => ({ id })],
  selectProject: ['select_project', (id) => ({ id })],
  pickProjectFolder: ['pick_project_folder', () => undefined],
  openProjectPage: ['open_project_page', (page) => ({ page })],
};
const commandAdapter = (invoke) =>
  Object.fromEntries(
    Object.entries(METHODS).map(([method, [command, args]]) => [
      method,
      async (...values) => invoke(command, args(...values)),
    ]),
  );

test('resource facades stay lazy and MCP deletion does not refresh the global catalog', async () => {
  await withServer(async (vite) => {
    const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');
    const calls = [];
    let failure;
    const list = { data: [], diagnostics: ['one unavailable source'] };
    const lid = { enabled: false, phase: 'disabled' };
    const adapter = commandAdapter(async (command, args) => {
      calls.push([command, args]);
      if (command === 'load_app_state')
        return { providers: [], agents: [], groups: [], preferences: { theme: 'dark', locale: 'en' } };
      if (command === 'opencode_list_models') return [];
      if (failure) throw failure;
      if (command === 'get_lid_protection' || command === 'set_lid_protection') return lid;
      if (command === 'get_autostart' || command === 'set_autostart') return false;
      return list;
    });
    const store = createConfigStore(adapter);
    await new Promise(setImmediate);
    assert.deepEqual(
      calls.map(([command]) => command),
      ['opencode_list_models', 'load_app_state'],
    );
    calls.length = 0;
    assert.strictEqual(await store.listMcps(), list);
    assert.strictEqual(await store.getMcp('test'), list);
    assert.strictEqual(await store.listSkills(), list);
    assert.strictEqual(await store.getSkill('Test'), list);
    assert.equal(await store.getAutostart(), false);
    assert.equal(await store.setAutostart(true), false);
    assert.strictEqual(await store.getLidProtection(), lid);
    assert.strictEqual(await store.setLidProtection(true), lid);
    assert.strictEqual(await store.setLidProtection(false), lid);
    assert.equal(store.notice, null);
    await store.deleteMcp('test');
    assert.equal(store.notice, 'deleteMcp');
    assert.equal(store.saving, false);
    assert.deepEqual(
      calls.map(([command]) => command),
      [
        'list_mcps',
        'get_mcp',
        'list_skills',
        'get_skill',
        'get_autostart',
        'set_autostart',
        'get_lid_protection',
        'set_lid_protection',
        'set_lid_protection',
        'delete_mcp',
      ],
    );
    failure = { code: 'configuration_failed', message: 'OS registration unavailable' };
    store.clearNotice();
    await assert.rejects(store.setAutostart(true), failure);
    await assert.rejects(store.getLidProtection(), failure);
    await assert.rejects(store.setLidProtection(false), failure);
    await assert.rejects(store.listSkills(), failure);
    assert.equal(store.error, null);
    assert.equal(store.draftRecovery, null);
    assert.equal(store.notice, null);
    await assert.rejects(store.deleteMcp('test'), failure);
    assert.equal(store.error?.message, failure.message);
    assert.deepEqual(store.draftRecovery?.payload, { name: 'test' });
  });
});

test('resource writes return saved entries without refresh and never retain secret drafts in recovery', async () => {
  await withServer(async (vite) => {
    const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');
    const calls = [];
    let failure;
    const saved = { id: 'Saved', kind: 'local', content: 'saved content' };
    const store = createConfigStore(
      commandAdapter(async (command, args) => {
        calls.push([command, args]);
        if (command === 'load_app_state')
          return { providers: [], agents: [], groups: [], preferences: { theme: 'dark', locale: 'en' } };
        if (command === 'opencode_list_models') return [];
        if (failure) throw failure;
        return saved;
      }),
    );
    await new Promise(setImmediate);
    calls.length = 0;
    const mcpDraft = {
      name: 'test',
      config: { type: 'local', command: ['run'], environment: { TOKEN: 'real-secret' } },
    };
    const mcpUpdate = { ...mcpDraft, expectedConfig: mcpDraft.config, expectedSourcePath: '/managed/config' };
    const skillDraft = { id: 'Saved', content: 'secret full Markdown' };
    const skillUpdate = { ...skillDraft, expectedContent: 'secret old Markdown', expectedPath: '/managed/SKILL.md' };
    for (const [method, draft] of [
      ['createMcp', mcpDraft],
      ['updateMcp', mcpUpdate],
      ['createSkill', skillDraft],
      ['updateSkill', skillUpdate],
    ]) {
      assert.strictEqual(await store[method](draft), saved);
      assert.equal(store.notice, method);
      assert.equal(store.saving, false);
    }
    assert.deepEqual(calls, [
      ['create_mcp', { draft: mcpDraft }],
      ['update_mcp', { draft: mcpUpdate }],
      ['create_skill', { draft: skillDraft }],
      ['update_skill', { draft: skillUpdate }],
    ]);
    failure = { code: 'configuration_failed', message: 'real-secret secret full Markdown', detail: mcpDraft };
    for (const [method, draft] of [
      ['createMcp', mcpDraft],
      ['updateMcp', mcpUpdate],
      ['createSkill', skillDraft],
      ['updateSkill', skillUpdate],
    ]) {
      await assert.rejects(store[method](draft), {
        code: 'configuration_failed',
        message: 'Configuration operation failed. Review the draft in the original form and retry.',
      });
      assert.equal(store.draftRecovery?.payload, null);
      assert.equal(store.error?.detail, undefined);
      assert.ok(!JSON.stringify(store.draftRecovery).includes('secret'));
      assert.equal(store.saving, false);
    }
  });
});

test('provider and model writes keep credentials out of recovery, errors, and local drafts', async () => {
  await withServer(async (vite) => {
    const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');
    let failure;
    const saved = { name: 'Saved', models: {} };
    const store = createConfigStore(
      commandAdapter(async (command) => {
        if (command === 'load_app_state')
          return { providers: [], agents: [], groups: [], preferences: { theme: 'dark', locale: 'en' } };
        if (command === 'opencode_list_models') return [];
        if (failure) throw failure;
        return saved;
      }),
    );
    await new Promise(setImmediate);
    const providerCanary = 'canary-provider-secret';
    const modelCanary = 'canary-model-secret';
    const provider = {
      name: 'canary-provider',
      settings: { apiKey: providerCanary },
      headers: { Authorization: `Bearer ${providerCanary}` },
      models: {},
    };
    const model = {
      id: 'canary-model',
      name: 'canary',
      headers: { Authorization: `Bearer ${modelCanary}` },
      settings: { token: modelCanary },
    };
    // Field editors are the only write path; drafts stay unchanged because the store never mutates them.
    const providerFields = {
      package: { op: 'replace', value: 'canary-provider' },
      headers: { op: 'replace', value: structuredClone(provider.headers) },
    };
    const providerFieldsSnapshot = structuredClone(providerFields);
    const modelFields = {
      headers: { op: 'replace', value: structuredClone(model.headers) },
      settings: { op: 'replace', value: structuredClone(model.settings) },
    };
    const modelFieldsSnapshot = structuredClone(modelFields);
    failure = {
      code: 'configuration_failed',
      message: `failed with ${providerCanary} and ${modelCanary}`,
      detail: { provider, model },
      outcome: { disposition: 'unknown' },
    };
    for (const [method, args, draft, original] of [
      ['createProvider', [{ name: 'canary-provider', fields: providerFields }], providerFields, providerFieldsSnapshot],
      [
        'updateProvider',
        [{ id: 'canary-provider', expectedRevision: 'rev-1', fields: providerFields }],
        providerFields,
        providerFieldsSnapshot,
      ],
      [
        'createModel',
        [{ providerId: 'canary-provider', id: 'canary-model', fields: modelFields }],
        modelFields,
        modelFieldsSnapshot,
      ],
      [
        'updateModel',
        [{ ref: 'canary-provider/canary-model', expectedRevision: 'rev-1', fields: modelFields }],
        modelFields,
        modelFieldsSnapshot,
      ],
    ]) {
      await assert.rejects(store[method](...args), {
        code: 'configuration_failed',
        message: 'Configuration operation failed. Review the draft in the original form and retry.',
        outcome: { disposition: 'unknown' },
      });
      assert.equal(store.draftRecovery?.operation, method);
      assert.equal(store.draftRecovery?.payload, null);
      assert.equal(store.error?.detail, undefined);
      assert.deepEqual(store.error?.outcome, { disposition: 'unknown' });
      const exposed = JSON.stringify([store.error, store.draftRecovery]);
      assert.ok(!exposed.includes(providerCanary));
      assert.ok(!exposed.includes(modelCanary));
      assert.deepEqual(draft, original);
      assert.equal(store.saving, false);
    }
  });
});

test('manual update and project facades stay lazy and do not touch config loading, refresh, or recovery', async () => {
  await withServer(async (vite) => {
    const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');
    const calls = [];
    const info = { version: '0.1.0', platform: 'windows' };
    const update = { currentVersion: '0.1.0', latestVersion: null, updateAvailable: false };
    let failure;
    const store = createConfigStore(
      commandAdapter(async (...args) => {
        calls.push(args);
        if (args[0] === 'load_app_state')
          return { providers: [], agents: [], groups: [], preferences: { theme: 'dark', locale: 'en' } };
        if (args[0] === 'opencode_list_models') return [];
        if (failure) throw failure;
        if (args[0] === 'get_app_info') return info;
        if (args[0] === 'check_for_updates') return update;
      }),
    );
    await new Promise(setImmediate);
    assert.deepEqual(calls, [
      ['opencode_list_models', { provider: undefined }],
      ['load_app_state', undefined],
    ]);
    calls.length = 0;
    assert.strictEqual(await store.getAppInfo(), info);
    assert.strictEqual(await store.checkForUpdates(), update);
    assert.equal(await store.openProjectPage('repository'), undefined);
    assert.equal(await store.openProjectPage('releases'), undefined);
    assert.deepEqual(calls, [
      ['get_app_info', undefined],
      ['check_for_updates', undefined],
      ['open_project_page', { page: 'repository' }],
      ['open_project_page', { page: 'releases' }],
    ]);
    failure = { code: 'configuration_failed', message: 'Update check unavailable' };
    await assert.rejects(store.getAppInfo(), failure);
    await assert.rejects(store.checkForUpdates(), failure);
    await assert.rejects(store.openProjectPage('releases'), failure);
    assert.equal(calls.length, 7);
    assert.equal(store.loading, false);
    assert.equal(store.saving, false);
    assert.equal(store.error, null);
    assert.equal(store.notice, null);
    assert.equal(store.draftRecovery, null);
  });
});

test('OpenCode installation/update facades stay lazy and never use global mutations or refresh', async () => {
  await withServer(async (vite) => {
    const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');
    const calls = [];
    const installation = {
      binaryPath: '/exact/bin/opencode',
      version: '2.0.0',
      method: 'npm',
      canUpgrade: true,
      upgradeReason: null,
      manualCommand: null,
    };
    const update = { installation, latestVersion: '2.1.0', updateAvailable: true };
    let failure;
    const store = createConfigStore(
      commandAdapter(async (...args) => {
        calls.push(args);
        if (failure) throw failure;
        return args[0] === 'opencode_check_update' ? update : installation;
      }),
      false,
      false,
    );
    assert.deepEqual(calls, []);
    assert.strictEqual(await store.getOpenCodeInstallation(), installation);
    assert.strictEqual(await store.checkOpenCodeUpdate(), update);
    assert.strictEqual(await store.upgradeOpenCode('/exact/bin/opencode', '2.0.0', '2.1.0'), installation);
    assert.deepEqual(calls, [
      ['opencode_get_installation', undefined],
      ['opencode_check_update', undefined],
      [
        'opencode_upgrade',
        { expectedBinaryPath: '/exact/bin/opencode', expectedVersion: '2.0.0', targetVersion: '2.1.0' },
      ],
    ]);
    failure = { code: 'configuration_failed', message: 'Upgrade unavailable' };
    await assert.rejects(store.getOpenCodeInstallation(), failure);
    await assert.rejects(store.checkOpenCodeUpdate(), failure);
    await assert.rejects(store.upgradeOpenCode('/exact/bin/opencode', '2.0.0', '2.1.0'), failure);
    assert.equal(store.loading, false);
    assert.equal(store.saving, false);
    assert.equal(store.error, null);
    assert.equal(store.notice, null);
    assert.equal(store.draftRecovery, null);
    assert.equal(calls.length, 6);
  });
});

test('service facades stay lazy; failed writes retain no secrets and successful saves invalidate only target data', async () => {
  await withServer(async (vite) => {
    const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');
    const calls = [];
    const status = {
      target: { mode: 'explicit', url: 'http://127.0.0.1:4096', hasPassword: true },
      connected: false,
      url: null,
      pid: null,
      version: null,
      error: null,
    };
    const catalog = [{ ref: 'provider/old-target' }];
    let failure;
    const store = createConfigStore(
      commandAdapter(async (...args) => {
        calls.push(args);
        if (failure) throw failure;
        return args[0] === 'opencode_list_models' ? catalog : status;
      }),
      false,
      false,
    );
    assert.deepEqual(calls, []);
    assert.strictEqual(await store.getOpenCodeServiceStatus(), status);
    await store.loadCatalog();
    const resetVersion = store.formResetVersion;
    assert.equal(store.serviceTargetVersion, 0);
    assert.equal(Object.getOwnPropertyDescriptor(store, 'serviceTargetVersion').set, undefined);
    const preferences = store.preferences;
    failure = { code: 'configuration_failed', message: 'local-secret', detail: { password: 'local-secret' } };
    await assert.rejects(store.setOpenCodeServiceTarget(status.target.url, 'local-secret'), failure);
    assert.equal(store.serviceTargetVersion, 0);
    assert.deepEqual(store.catalog, catalog);
    for (const key of ['error', 'draftRecovery', 'notice']) assert.equal(store[key], null);
    assert.equal(store.saving, false);
    failure = undefined;
    assert.strictEqual(await store.setOpenCodeServiceTarget(status.target.url, 'local-secret'), status);
    assert.equal(store.serviceTargetVersion, 1);
    assert.deepEqual(store.catalog, []);
    assert.equal(store.catalogError, null);
    assert.equal(store.catalogLoading, false);
    assert.equal(store.formResetVersion, resetVersion);
    assert.strictEqual(store.preferences, preferences);
    assert.deepEqual(
      calls.map(([command]) => command),
      [
        'opencode_get_service_status',
        'opencode_list_models',
        'opencode_set_service_target',
        'opencode_set_service_target',
      ],
    );
  });
});

test('catalog and usage replies from an old service target cannot succeed or repopulate caches', async () => {
  await withServer(async (vite) => {
    const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');
    const catalogRead = deferred();
    const usageRead = deferred();
    const save = deferred();
    const calls = [];
    const store = createConfigStore(
      commandAdapter(async (command) => {
        calls.push(command);
        if (command === 'opencode_list_models') return catalogRead.promise;
        if (command === 'opencode_token_usage_records') return usageRead.promise;
        if (command === 'opencode_set_service_target') return save.promise;
      }),
      false,
      false,
    );
    const catalogResult = assert.rejects(store.loadCatalog(), { code: 'conflict' });
    const usageResult = assert.rejects(store.loadTokenUsageRecords(), { code: 'conflict' });
    const targetSave = store.setOpenCodeServiceTarget('http://127.0.0.1:5096');
    assert.equal(store.serviceTargetVersion, 0);
    await assert.rejects(store.loadTokenUsageRecords(), { code: 'conflict' });
    await assert.rejects(store.loadCatalog(), { code: 'conflict' });
    save.resolve({ target: { mode: 'explicit', url: 'http://127.0.0.1:5096', hasPassword: false } });
    await targetSave;
    assert.equal(store.serviceTargetVersion, 1);
    usageRead.resolve([{ time: 1, input: 1, output: 1 }]);
    await usageResult;
    catalogRead.resolve([{ ref: 'provider/old-target' }]);
    await catalogResult;
    assert.deepEqual(store.catalog, []);
    assert.equal(store.catalogError, null);
    assert.equal(store.catalogLoading, false);
    assert.deepEqual(calls, ['opencode_list_models', 'opencode_token_usage_records', 'opencode_set_service_target']);
  });
});

test('a failed pending target save cannot poison the catalog or unrelated state and allows fresh reads afterward', async () => {
  await withServer(async (vite) => {
    const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');
    let resolveCatalog;
    let rejectSave;
    const pendingCatalog = new Promise((done) => {
      resolveCatalog = done;
    });
    const pendingSave = new Promise((_, fail) => {
      rejectSave = fail;
    });
    const catalog = [{ ref: 'provider/current-target' }];
    const state = {
      providers: [{ name: 'provider', models: {} }],
      agents: [{ id: 'agent' }],
      groups: [],
      preferences: { locale: 'zh', theme: 'light' },
    };
    const records = [{ time: 1, input: 1, output: 1 }];
    let catalogCalls = 0;
    const store = createConfigStore(
      commandAdapter(async (command) => {
        if (command === 'load_app_state') return state;
        if (command === 'opencode_list_models') return ++catalogCalls === 2 ? pendingCatalog : catalog;
        if (command === 'opencode_set_service_target') return pendingSave;
        if (command === 'opencode_token_usage_records') return records;
        if (command === 'save_group') throw { code: 'conflict', message: 'Keep the original group draft.' };
      }),
      false,
      false,
    );
    await store.refresh(true);
    await store.loadCatalog();
    await assert.rejects(store.saveGroup({ id: 'draft', type: 'native' }), { code: 'conflict' });
    const original = {
      error: store.error,
      draftRecovery: store.draftRecovery,
      preferences: store.preferences,
      formResetVersion: store.formResetVersion,
      serviceTargetVersion: store.serviceTargetVersion,
      providers: store.providers,
      agents: store.agents,
      groups: store.groups,
    };
    const readResult = assert.rejects(store.loadCatalog(), { code: 'conflict' });
    const saveResult = assert.rejects(store.setOpenCodeServiceTarget('http://localhost:5096', 'local-secret'), {
      code: 'validation_failed',
    });
    resolveCatalog([{ ref: 'provider/unconfirmed-target' }]);
    await readResult;
    assert.deepEqual(store.catalog, catalog);
    assert.equal(store.catalogError, null);
    assert.equal(store.catalogLoading, false);
    rejectSave({ code: 'validation_failed', message: 'local-secret', detail: { password: 'local-secret' } });
    await saveResult;
    for (const [key, value] of Object.entries(original)) assert.strictEqual(store[key], value);
    assert.equal(store.saving, false);
    assert.ok(!JSON.stringify(store.draftRecovery).includes('local-secret'));
    assert.deepEqual(await store.loadCatalog(), catalog);
    assert.deepEqual(await store.loadTokenUsageRecords(), records);
  });
});

for (const completion of ['resolve', 'reject']) {
  test(`pending target saves block new reads and unconfirmed replies before save ${completion}`, async () => {
    await withServer(async (vite) => {
      const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');
      const catalog = [{ ref: 'provider/confirmed' }];
      const records = [{ time: 1, input: 1, output: 1 }];
      const catalogRead = deferred();
      const usageRead = deferred();
      const save = deferred();
      const calls = [];
      let pending = false;
      const store = createConfigStore(
        {
          opencodeListModels: () => {
            calls.push('catalog');
            return pending ? catalogRead.promise : Promise.resolve(catalog);
          },
          opencodeTokenUsageRecords: () => {
            calls.push('usage');
            return pending ? usageRead.promise : Promise.resolve(records);
          },
          setOpenCodeServiceTarget: () => save.promise,
        },
        false,
        false,
      );
      await store.loadCatalog();
      pending = true;
      const oldCatalog = assert.rejects(store.loadCatalog(), { code: 'conflict' });
      const oldUsage = assert.rejects(store.loadTokenUsageRecords(), { code: 'conflict' });
      const targetSave = store.setOpenCodeServiceTarget('http://127.0.0.1:5096');
      const saveResult =
        completion === 'resolve' ? targetSave : assert.rejects(targetSave, { code: 'validation_failed' });
      assert.equal(store.serviceTargetVersion, 0);
      // Native commit/probe may precede the save reply; unchanged frontend version is not proof of freshness.
      catalogRead.resolve([{ ref: 'provider/unconfirmed' }]);
      usageRead.resolve([{ time: 2, input: 999, output: 999 }]);
      await Promise.all([oldCatalog, oldUsage]);
      await assert.rejects(store.loadCatalog(), { code: 'conflict' });
      await assert.rejects(store.loadTokenUsageRecords(), { code: 'conflict' });
      assert.deepEqual(calls, ['catalog', 'catalog', 'usage']);
      assert.deepEqual(store.catalog, catalog);
      assert.equal(store.catalogLoading, false);
      assert.equal(store.catalogError, null);
      assert.equal(store.serviceTargetVersion, 0);
      if (completion === 'resolve') save.resolve({ connected: false });
      else save.reject({ code: 'validation_failed', message: 'private-save-failure' });
      await saveResult;
      assert.equal(store.serviceTargetVersion, completion === 'resolve' ? 1 : 0);
      assert.deepEqual(store.catalog, completion === 'resolve' ? [] : catalog);
      pending = false;
      assert.deepEqual(await store.loadCatalog(), catalog);
      assert.deepEqual(await store.loadTokenUsageRecords(), records);
      for (const key of ['error', 'notice', 'draftRecovery', 'catalogError']) assert.equal(store[key], null);
    });
  });
}

test('reads spanning a failed save remain valid when they finish after the failure', async () => {
  await withServer(async (vite) => {
    const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');
    const catalogRead = deferred();
    const usageRead = deferred();
    const save = deferred();
    const catalog = [{ ref: 'provider/still-current' }];
    const records = [{ time: 1, input: 1, output: 1 }];
    const store = createConfigStore(
      {
        opencodeListModels: () => catalogRead.promise,
        opencodeTokenUsageRecords: () => usageRead.promise,
        setOpenCodeServiceTarget: () => save.promise,
      },
      false,
      false,
    );
    const loadingCatalog = store.loadCatalog();
    const loadingUsage = store.loadTokenUsageRecords();
    const failedSave = assert.rejects(store.setOpenCodeServiceTarget(null), { code: 'busy' });
    save.reject({ code: 'busy', message: 'private-save-failure' });
    await failedSave;
    catalogRead.resolve(catalog);
    usageRead.resolve(records);
    assert.deepEqual(await loadingCatalog, catalog);
    assert.deepEqual(await loadingUsage, records);
    assert.equal(store.serviceTargetVersion, 0);
    assert.deepEqual(store.catalog, catalog);
    assert.equal(store.catalogError, null);
    assert.equal(store.catalogLoading, false);
  });
});

test('reads launched during pending target saves never dispatch IPC, including after an earlier save succeeds', async () => {
  await withServer(async (vite) => {
    const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');
    const firstSave = deferred();
    const secondSave = deferred();
    const catalog = [{ ref: 'provider/new-target' }];
    const records = [{ time: 2, input: 2, output: 2 }];
    const calls = [];
    let saves = 0;
    const store = createConfigStore(
      {
        opencodeListModels: async () => {
          calls.push('catalog');
          return catalog;
        },
        opencodeTokenUsageRecords: async () => {
          calls.push('usage');
          return records;
        },
        setOpenCodeServiceTarget: () => (++saves === 1 ? firstSave.promise : secondSave.promise),
      },
      false,
      false,
    );
    const savingFirst = store.setOpenCodeServiceTarget('http://127.0.0.1:5096');
    const savingSecond = assert.rejects(store.setOpenCodeServiceTarget(null), { code: 'busy' });
    await assert.rejects(store.loadCatalog(), { code: 'conflict' });
    await assert.rejects(store.loadTokenUsageRecords(), { code: 'conflict' });
    assert.deepEqual(calls, []);
    assert.equal(store.catalogLoading, false);
    firstSave.resolve({ connected: false });
    await savingFirst;
    assert.equal(store.serviceTargetVersion, 1);
    await assert.rejects(store.loadCatalog(), { code: 'conflict' });
    await assert.rejects(store.loadTokenUsageRecords(), { code: 'conflict' });
    assert.deepEqual(calls, []);
    secondSave.reject({ code: 'busy', message: 'private-save-failure' });
    await savingSecond;
    assert.equal(store.serviceTargetVersion, 1);
    assert.deepEqual(await store.loadCatalog(), catalog);
    assert.deepEqual(await store.loadTokenUsageRecords(), records);
    assert.deepEqual(calls, ['catalog', 'usage']);
    assert.equal(store.catalogError, null);
  });
});

for (const completion of ['resolve', 'reject']) {
  test(`old-target ${completion} cannot overwrite the newest target catalog, loading or errors`, async () => {
    await withServer(async (vite) => {
      const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');
      const catalogs = [deferred(), deferred(), deferred()];
      const usages = [deferred(), deferred(), deferred()];
      let catalogCalls = 0;
      let usageCalls = 0;
      const store = createConfigStore(
        {
          opencodeListModels: () => catalogs[catalogCalls++].promise,
          opencodeTokenUsageRecords: () => usages[usageCalls++].promise,
          setOpenCodeServiceTarget: async () => ({ connected: false }),
        },
        false,
        false,
      );
      const oldestCatalog = assert.rejects(store.loadCatalog());
      const oldestUsage = assert.rejects(store.loadTokenUsageRecords());
      await store.setOpenCodeServiceTarget('http://127.0.0.1:5096');
      const middleCatalog = assert.rejects(store.loadCatalog());
      const middleUsage = assert.rejects(store.loadTokenUsageRecords());
      await store.setOpenCodeServiceTarget(null);
      const latestCatalog = store.loadCatalog();
      const latestUsage = store.loadTokenUsageRecords();
      assert.equal(store.catalogLoading, true);
      if (completion === 'resolve') {
        catalogs[0].resolve([{ ref: 'provider/oldest' }]);
        usages[0].resolve([{ time: 0, input: 999, output: 999 }]);
      } else {
        catalogs[0].reject(new Error('Oldest target failed'));
        usages[0].reject(new Error('Oldest target failed'));
      }
      await Promise.all([oldestCatalog, oldestUsage]);
      assert.equal(store.catalogLoading, true);
      assert.equal(store.catalogError, null);
      const catalog = [{ ref: 'provider/latest' }];
      const records = [{ time: 2, input: 2, output: 2 }];
      catalogs[2].resolve(catalog);
      usages[2].resolve(records);
      assert.deepEqual(await latestCatalog, catalog);
      assert.deepEqual(await latestUsage, records);
      if (completion === 'resolve') {
        catalogs[1].resolve([{ ref: 'provider/middle' }]);
        usages[1].resolve([{ time: 1, input: 999, output: 999 }]);
      } else {
        catalogs[1].reject(new Error('Middle target failed'));
        usages[1].reject(new Error('Middle target failed'));
      }
      await Promise.all([middleCatalog, middleUsage]);
      assert.equal(store.serviceTargetVersion, 2);
      assert.deepEqual(store.catalog, catalog);
      assert.equal(store.catalogLoading, false);
      for (const key of ['error', 'notice', 'draftRecovery', 'catalogError']) assert.equal(store[key], null);
    });
  });
}
