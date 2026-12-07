import assert from 'node:assert/strict';
import test from 'node:test';
import { deferred, withServer } from './vite-harness.mjs';

const METHODS = {
  loadAppState: ['load_app_state', () => undefined],
  opencodeListModels: ['opencode_list_models', (provider) => ({ provider })],
  listPluginRuntime: ['list_plugin_runtime', () => undefined],
  updatePluginPackage: ['update_plugin_package', (target) => ({ target })],
  preparePluginRemoval: ['prepare_plugin_removal', (target) => ({ target })],
  removePluginDeclaration: ['remove_plugin_declaration', (plan) => ({ plan })],
  listSlashCommands: ['list_slash_commands', (projectId) => (projectId == null ? undefined : { projectId })],
  getSlashCommand: ['get_slash_command', (id, projectId) => ({ id, ...(projectId == null ? {} : { projectId }) })],
  createSlashCommand: [
    'create_slash_command',
    (draft, projectId) => ({ draft, ...(projectId == null ? {} : { projectId }) }),
  ],
  updateSlashCommand: [
    'update_slash_command',
    (draft, projectId) => ({ draft, ...(projectId == null ? {} : { projectId }) }),
  ],
  deleteSlashCommand: [
    'delete_slash_command',
    (draft, projectId) => ({ draft, ...(projectId == null ? {} : { projectId }) }),
  ],
  getGlobalBehavior: ['get_global_behavior', () => undefined],
  saveGlobalBehavior: ['save_global_behavior', (draft) => ({ draft })],
};
const commandAdapter = (invoke) =>
  Object.fromEntries(
    Object.entries(METHODS).map(([method, [command, args]]) => [
      method,
      async (...values) => invoke(command, args(...values)),
    ]),
  );

const projectId = '11111111-1111-4111-8111-111111111111';
const secret = 'private-plugin-command-instructions';
const options = { token: secret, nested: { enabled: true } };
const runtime = {
  directory: '/project',
  data: [
    {
      source: { type: 'package', target: 'trusted-plugin' },
      canUpdate: true,
      canRemove: true,
      features: {},
      state: { status: 'active' },
    },
    {
      source: { type: 'package', target: 'other-plugin' },
      canUpdate: false,
      canRemove: false,
      features: {},
      state: { status: 'active' },
    },
  ],
};
const removalTarget = Object.freeze({ type: 'package', target: 'trusted-plugin' });
const removalPlan = Object.freeze({
  target: removalTarget,
  sources: Object.freeze([
    Object.freeze({ path: '/config/opencode.jsonc', expectedPath: '/resolved/opencode.jsonc', expectedHash: secret }),
    Object.freeze({ path: '/config/extra.jsonc', expectedPath: '/resolved/extra.jsonc', expectedHash: `${secret}-2` }),
  ]),
  serviceKey: `${secret}-service`,
});
const pluginResults = {
  list_plugin_runtime: runtime,
  prepare_plugin_removal: removalPlan,
};
const commandSnapshot = `---\r\ndescription: ${secret}\r\nagent: build\r\n---\r\n\r\nReview $ARGUMENTS.\r\n`;
const command = { name: 'review', content: secret };
const commandUpdate = {
  id: 'review',
  content: secret,
  expectedPath: '/config/commands/review.md',
  expectedContent: commandSnapshot,
};
const commandDelete = {
  id: commandUpdate.id,
  expectedPath: commandUpdate.expectedPath,
  expectedContent: commandSnapshot,
};
const behavior = {
  content: secret,
  expectedPath: '/config/AGENTS.md',
  expectedContent: `# Instructions\n\n${secret}\n\n- Preserve all Markdown.\n`,
};
const pluginOperations = [
  ['listPluginRuntime', 'list_plugin_runtime', [], undefined],
  ['updatePluginPackage', 'update_plugin_package', ['trusted-plugin'], { target: 'trusted-plugin' }],
  ['preparePluginRemoval', 'prepare_plugin_removal', [removalTarget], { target: removalTarget }],
  ['removePluginDeclaration', 'remove_plugin_declaration', [removalPlan], { plan: removalPlan }],
];
const commandOperations = [
  ['listSlashCommands', 'list_slash_commands', [], undefined],
  ['getSlashCommand', 'get_slash_command', ['review'], { id: 'review' }],
  ['createSlashCommand', 'create_slash_command', [command], { draft: command }],
  ['updateSlashCommand', 'update_slash_command', [commandUpdate], { draft: commandUpdate }],
  ['deleteSlashCommand', 'delete_slash_command', [commandDelete], { draft: commandDelete }],
];
const writes = commandOperations.filter(([method]) => /^(create|update|delete)SlashCommand$/.test(method));

test('plugin facades stay Global-only with a selected project and commands retain explicit scope without global refresh', async () => {
  await withServer(async (vite) => {
    const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');
    const calls = [];
    const result = { data: [], diagnostics: [] };
    const store = createConfigStore(
      commandAdapter(async (...args) => {
        calls.push(args);
        if (args[0] === 'load_app_state')
          return {
            providers: [],
            agents: [],
            groups: [],
            projects: [{ id: projectId, path: '/project' }],
            selectedProjectId: projectId,
            preferences: { theme: 'dark', locale: 'en' },
          };
        if (args[0] === 'opencode_list_models') return [{ ref: 'provider/model' }];
        return pluginResults[args[0]] ?? result;
      }),
    );
    await new Promise(setImmediate);
    assert.deepEqual(
      calls.map(([ipc]) => ipc),
      ['opencode_list_models', 'load_app_state'],
    );
    calls.length = 0;
    const original = Object.fromEntries(
      ['providers', 'agents', 'groups', 'preferences', 'catalog', 'serviceTargetVersion', 'formResetVersion'].map(
        (key) => [key, store[key]],
      ),
    );
    assert.equal(store.selectedProjectId, projectId);
    for (const [method, ipc, args, payload] of pluginOperations) {
      for (const input of [args, [...args, undefined], [...args, null], [...args, projectId]]) {
        assert.strictEqual(await store[method](...input), pluginResults[ipc] ?? result);
        assert.deepEqual(calls.at(-1), payload ? [ipc, payload] : [ipc, undefined]);
      }
    }
    for (const [method, ipc, args, payload] of commandOperations) {
      for (const scope of [undefined, null, projectId]) {
        assert.strictEqual(await store[method](...args, scope), pluginResults[ipc] ?? result);
        assert.deepEqual(
          calls.at(-1),
          scope ? [ipc, { ...payload, projectId }] : payload ? [ipc, payload] : [ipc, undefined],
        );
      }
    }
    assert.strictEqual(await store.getGlobalBehavior(), result);
    assert.deepEqual(calls.at(-1), ['get_global_behavior', undefined]);
    assert.strictEqual(await store.saveGlobalBehavior(behavior), result);
    assert.deepEqual(calls.at(-1), ['save_global_behavior', { draft: behavior }]);
    for (const [key, value] of Object.entries(original)) assert.strictEqual(store[key], value);
    for (const key of [
      'plugins',
      'pluginRuntime',
      'getPluginConfigSources',
      'pluginConfigSources',
      'pluginConfigPreview',
      'options',
      'slashCommands',
      'behavior',
    ])
      assert.equal(key in store, false);
    assert.ok(!JSON.stringify(store).includes(secret));
    assert.equal(store.selectedProjectId, projectId);
    assert.equal(store.notice, 'saveGlobalBehavior');
    assert.equal(store.saving, false);
    assert.equal(store.loading, false);
    assert.equal(store.draftRecovery, null);
    assert.ok(calls.every(([ipc]) => !['load_app_state', 'opencode_list_models'].includes(ipc)));
  });
});

test('plugin runtime list stays lazy and Global-only, without global mutation or retry after failure', async () => {
  await withServer(async (vite) => {
    const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');
    const calls = [];
    let pending;
    const store = createConfigStore(
      commandAdapter((...args) => {
        calls.push(args);
        return pending.promise;
      }),
      false,
      false,
    );
    await new Promise(setImmediate);
    assert.deepEqual(calls, []);
    const original = Object.fromEntries(
      [
        'providers',
        'agents',
        'groups',
        'preferences',
        'catalog',
        'serviceTargetVersion',
        'formResetVersion',
        'error',
        'notice',
        'draftRecovery',
      ].map((key) => [key, store[key]]),
    );
    for (const failure of [null, { code: 'configuration_failed', message: 'Runtime refresh failed.' }]) {
      pending = deferred();
      const callCount = calls.length;
      const reading = store.listPluginRuntime(projectId);
      assert.equal(calls.length, callCount + 1);
      assert.deepEqual(calls.at(-1), ['list_plugin_runtime', undefined]);
      assert.equal(store.saving, false);
      assert.equal(store.loading, false);
      if (failure) {
        const rejected = assert.rejects(reading, failure);
        pending.reject(failure);
        await rejected;
      } else {
        pending.resolve(runtime);
        assert.strictEqual(await reading, runtime);
      }
      await new Promise(setImmediate);
      assert.equal(calls.length, callCount + 1);
      for (const [key, value] of Object.entries(original)) assert.strictEqual(store[key], value);
    }
    assert.ok(!JSON.stringify(store).includes(secret));
  });
});

test('plugin removal echoes complete package and local plans without startup work, global state, reload or retries', async () => {
  await withServer(async (vite) => {
    const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');
    const calls = [];
    let pending;
    const store = createConfigStore(
      commandAdapter((...args) => {
        calls.push(args);
        return pending.promise;
      }),
      false,
      false,
    );
    await new Promise(setImmediate);
    assert.deepEqual(calls, []);
    const original = JSON.stringify(store);
    const localTarget = Object.freeze({ type: 'local', path: '/config/plugins/local.ts' });
    const localPlan = Object.freeze({ ...removalPlan, target: localTarget });
    for (const plan of [removalPlan, localPlan]) {
      const operations = [
        ['preparePluginRemoval', 'prepare_plugin_removal', 'target', plan.target, plan],
        ['removePluginDeclaration', 'remove_plugin_declaration', 'plan', plan, undefined],
      ];
      for (const [method, ipc, field, value, result] of operations) {
        for (const failure of [null, { code: 'conflict', message: secret, detail: plan }]) {
          pending = deferred();
          const count = calls.length;
          const action = store[method](value, projectId);
          assert.equal(calls.length, count + 1);
          assert.deepEqual(calls.at(-1), [ipc, { [field]: value }]);
          assert.strictEqual(calls.at(-1)[1][field], value);
          assert.equal(store.saving, false);
          assert.equal(store.loading, false);
          if (failure) {
            const rejected = assert.rejects(action, failure);
            pending.reject(failure);
            await rejected;
          } else {
            pending.resolve(result);
            assert.strictEqual(await action, result);
          }
          await new Promise(setImmediate);
          assert.equal(calls.length, count + 1);
          assert.equal(JSON.stringify(store), original);
          assert.ok(!JSON.stringify(store).includes(secret));
        }
      }
    }
  });
});

test('every command and behavior write redacts recovery, returned errors and deleted snapshots', async () => {
  await withServer(async (vite) => {
    const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');
    let pending;
    const store = createConfigStore(
      commandAdapter(() => pending.promise),
      false,
      false,
    );
    for (const [method, , args] of [...writes, ['saveGlobalBehavior', 'save_global_behavior', [behavior]]]) {
      for (const code of ['conflict', 'busy', 'not_found', 'validation_failed', 'configuration_failed', 'ipc_error']) {
        pending = deferred();
        const writing = store[method](...args);
        assert.equal(store.saving, true);
        const rejected = assert.rejects(writing, (error) => {
          assert.deepEqual(error, {
            code,
            message: 'Configuration operation failed. Review the draft in the original form and retry.',
          });
          return true;
        });
        pending.reject({ code, message: secret, detail: { content: secret, options } });
        await rejected;
        assert.equal(store.draftRecovery.operation, method);
        assert.equal(store.draftRecovery.payload, null);
        assert.equal(store.draftRecovery.conflict, code === 'conflict');
        assert.equal(store.error.detail, undefined);
        assert.ok(!JSON.stringify([store.error, store.draftRecovery]).includes(secret));
        assert.equal(store.saving, false);
      }
    }
  });
});

test('resource reads redact private failures without creating or replacing global recovery', async () => {
  await withServer(async (vite) => {
    const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');
    const calls = [];
    let failure;
    const store = createConfigStore(
      commandAdapter(async (...args) => {
        calls.push(args);
        throw failure;
      }),
      false,
      false,
    );
    const reads = [
      ['listSlashCommands', [projectId], ['list_slash_commands', { projectId }]],
      ['getSlashCommand', ['review', projectId], ['get_slash_command', { id: 'review', projectId }]],
      ['getGlobalBehavior', [], ['get_global_behavior', undefined]],
    ];
    for (const code of [
      'not_found',
      'references_blocked',
      'validation_failed',
      'configuration_failed',
      'busy',
      'conflict',
      'ipc_error',
    ]) {
      failure = { code, message: secret, detail: { content: secret, options } };
      for (const [method, args, expectedCall] of reads) {
        const callCount = calls.length;
        await assert.rejects(store[method](...args), (error) => {
          assert.deepEqual(error, { code, message: 'Configuration could not be loaded. Refresh and retry.' });
          assert.ok(!JSON.stringify(error).includes(secret));
          return true;
        });
        assert.equal(calls.length, callCount + 1);
        assert.deepEqual(calls.at(-1), expectedCall);
        for (const key of ['error', 'notice', 'draftRecovery']) assert.equal(store[key], null);
        assert.equal(store.saving, false);
        assert.equal(store.loading, false);
      }
    }
    failure = { code: 'conflict', message: secret, detail: removalPlan };
    await assert.rejects(store.updateSlashCommand(commandUpdate), { code: 'conflict' });
    const originalError = store.error;
    const originalRecovery = store.draftRecovery;
    assert.equal(originalRecovery.payload, null);
    for (const cause of [failure, { code: secret, message: secret }, new Error(secret), secret]) {
      failure = cause;
      for (const [method, args] of reads) {
        await assert.rejects(store[method](...args), {
          code: cause.code === 'conflict' ? 'conflict' : 'ipc_error',
          message: 'Configuration could not be loaded. Refresh and retry.',
        });
        assert.strictEqual(store.error, originalError);
        assert.strictEqual(store.draftRecovery, originalRecovery);
        assert.ok(!JSON.stringify([store.error, store.draftRecovery]).includes(secret));
      }
    }
  });
});

test('plugin runtime operations reject old service replies without retries or dispatch during target saves', async () => {
  await withServer(async (vite) => {
    const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');
    const calls = [];
    let pending;
    let saving;
    const methods = [
      ['listPluginRuntime', [], false],
      ['updatePluginPackage', ['trusted-plugin'], true],
      ['preparePluginRemoval', [removalTarget], false],
      ['removePluginDeclaration', [removalPlan], true],
    ];
    const store = createConfigStore(
      {
        ...Object.fromEntries(
          methods.map(([method]) => [
            method,
            (...args) => {
              calls.push([method, args]);
              return pending.promise;
            },
          ]),
        ),
        setOpenCodeServiceTarget: () => saving.promise,
      },
      false,
      false,
    );
    for (const [method, args, committed] of methods) {
      pending = deferred();
      const dispatched = calls.length + 1;
      const reply = store[method](...args, projectId);
      saving = deferred();
      const targetSave = store.setOpenCodeServiceTarget(null);
      assert.deepEqual(calls.at(-1), [method, args]);
      assert.equal(calls.length, dispatched);
      await assert.rejects(store[method](...args, projectId), { code: 'conflict' });
      assert.equal(calls.length, dispatched);
      saving.resolve({ connected: false });
      await targetSave;
      // Committed mutations own their own target validation (removal plan serviceKey and the
      // runtime rebind), so a reply landing after a target change still resolves.
      pending.resolve({ ...runtime, directory: '/old-target' });
      if (committed) assert.deepEqual(await reply, { ...runtime, directory: '/old-target' });
      else
        await assert.rejects(reply, (error) => {
          assert.equal(error.code, 'conflict');
          assert.ok(!JSON.stringify(error).includes(secret));
          return true;
        });
      assert.equal(store.error, null);
      assert.equal(store.notice, null);
      assert.equal(store.draftRecovery, null);
      assert.equal(store.saving, false);
    }
    assert.equal(store.serviceTargetVersion, methods.length);
    assert.deepEqual(
      calls,
      methods.map(([method, args]) => [method, args]),
    );
  });
});

test('committed plugin update and removal relay the ACK without a follow-up read', async () => {
  await withServer(async (vite) => {
    const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');
    const calls = [];
    let pending;
    let failure;
    const methods = [
      ['updatePluginPackage', ['trusted-plugin']],
      ['removePluginDeclaration', [removalPlan]],
    ];
    const store = createConfigStore(
      {
        ...Object.fromEntries(
          methods.map(([method]) => [
            method,
            (...args) => {
              calls.push([method, args]);
              return pending.promise;
            },
          ]),
        ),
        listPluginRuntime: () => {
          calls.push(['listPluginRuntime', []]);
          return Promise.resolve(runtime);
        },
      },
      false,
      false,
    );

    for (const [method, args] of methods) {
      pending = deferred();
      failure = { code: 'configuration_failed', message: secret, outcome: { disposition: 'applied' } };
      const reply = store[method](...args);
      assert.equal(store.loading, false);
      assert.deepEqual(calls.at(-1), [method, args]);

      pending.reject(failure);
      // Plugin commands stay outside run(): the backend error and its disposition are relayed verbatim.
      await assert.rejects(reply, (error) => {
        assert.deepEqual(error, failure);
        return true;
      });
      // Plugin commands never own global error/notice/recovery/draft state.
      assert.equal(store.error, null);
      assert.equal(store.saving, false);
      assert.equal(store.notice, null);
      assert.equal(store.draftRecovery, null);
      assert.equal(store.serviceTargetVersion, 0);

      pending = deferred();
      const success = store[method](...args);
      assert.deepEqual(calls.at(-1), [method, args]);

      pending.resolve(undefined);
      assert.equal(await success, undefined);
      assert.equal(store.saving, false);
      assert.equal(store.loading, false);
      assert.equal(store.error, null);
      assert.equal(store.notice, null);
      assert.equal(store.draftRecovery, null);
      assert.equal(store.serviceTargetVersion, 0);
      // A committed ACK must not trigger an implicit runtime read, reload, or retry.
      assert.deepEqual(calls.at(-1), [method, args]);
      assert.ok(!calls.some(([ipc]) => ipc === 'listPluginRuntime'));
    }

    assert.deepEqual(
      calls,
      methods.flatMap(([method, args]) => [
        [method, args],
        [method, args],
      ]),
    );
  });
});

test('committed plugin mutations survive a completed target save and dispatch exactly once', async () => {
  await withServer(async (vite) => {
    const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');
    const calls = [];
    let pending;
    let saving;
    const methods = [
      ['updatePluginPackage', ['trusted-plugin']],
      ['removePluginDeclaration', [removalPlan]],
    ];
    const store = createConfigStore(
      {
        ...Object.fromEntries(
          methods.map(([method]) => [
            method,
            (...args) => {
              calls.push([method, args]);
              return pending.promise;
            },
          ]),
        ),
        setOpenCodeServiceTarget: () => saving.promise,
      },
      false,
      false,
    );

    for (const [method, args] of methods) {
      // A mutation dispatched while a target save is pending must never reach the adapter.
      pending = deferred();
      saving = deferred();
      const targetSave = store.setOpenCodeServiceTarget(null);
      const blocked = store[method](...args);
      assert.equal(calls.length, 0);
      await assert.rejects(blocked, { code: 'conflict' });
      saving.resolve({ connected: false });
      await targetSave;
      assert.equal(calls.length, 0);
      const version = store.serviceTargetVersion;

      // Same target generation: dispatch the mutation, finish a competing target save,
      // then resolve the mutation. updatePluginPackage and removePluginDeclaration do not
      // post-assert the target, so the confirmed result stands.
      pending = deferred();
      saving = deferred();
      const mutation = store[method](...args);
      assert.deepEqual(calls, [[method, args]]);
      const competingSave = store.setOpenCodeServiceTarget(null);
      assert.equal(calls.length, 1);
      saving.resolve({ connected: false });
      await competingSave;
      assert.equal(store.serviceTargetVersion, version + 1);
      assert.equal(calls.length, 1);

      pending.resolve({ ...runtime, directory: '/new-target' });
      assert.deepEqual(await mutation, { ...runtime, directory: '/new-target' });
      assert.deepEqual(calls, [[method, args]]);
      assert.equal(store.error, null);
      assert.equal(store.notice, null);
      assert.equal(store.draftRecovery, null);
      assert.equal(store.saving, false);

      calls.length = 0;
    }
  });
});
