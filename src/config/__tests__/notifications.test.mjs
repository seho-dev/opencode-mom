import assert from 'node:assert/strict';
import test from 'node:test';
import { withServer } from './vite-harness.mjs';

const settings = { enabled: false, agentCompleted: true, approvalRequired: true, agentError: true };

// Notification read/write facades are lazy HTTP pass-throughs; the adapter no longer
// owns notification IPC, and the store must not mutate or retain any payload.
test('notification facade is a lazy pass-through with no global refresh or state retention', async () => {
  await withServer(async (vite) => {
    const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');
    const calls = [];
    const adapter = {
      getNotificationSettings: async () => {
        calls.push(['getNotificationSettings']);
        return settings;
      },
      setNotificationSettings: async (value) => {
        calls.push(['setNotificationSettings', value]);
        return value;
      },
      openNotificationSettings: async () => {
        calls.push(['openNotificationSettings']);
      },
    };
    const store = createConfigStore(adapter, false, false);
    const before = JSON.stringify(store);
    assert.deepEqual(await store.getNotificationSettings(), settings);
    assert.deepEqual(calls.at(-1), ['getNotificationSettings']);
    assert.equal(JSON.stringify(store), before);
    await store.setNotificationSettings({ ...settings, enabled: false });
    assert.deepEqual(calls.at(-1), ['setNotificationSettings', { ...settings, enabled: false }]);
    assert.equal(JSON.stringify(store), before);
    await store.openNotificationSettings();
    assert.deepEqual(calls.at(-1), ['openNotificationSettings']);
    assert.equal(JSON.stringify(store), before);
  });
});

// Permission reads are query-only, writes are explicit; neither touches settings/preferences.
test('permission facades are no-argument lazy calls that never mutate preferences', async () => {
  await withServer(async (vite) => {
    const { createConfigStore } = await vite.ssrLoadModule('/src/config/store.svelte.ts');
    const states = ['prompt', 'granted', 'denied', 'unavailable', 'unsupported'];
    const calls = [];
    let failure;
    let index = 0;
    const adapter = {
      getNotificationPermission: async () => {
        calls.push(['getNotificationPermission']);
        if (failure) throw failure;
        return states[index++];
      },
      requestNotificationPermission: async () => {
        calls.push(['requestNotificationPermission']);
        if (failure) throw failure;
        return 'granted';
      },
      openNotificationSettings: async () => {
        calls.push(['openNotificationSettings']);
        if (failure) throw failure;
      },
    };
    const store = createConfigStore(adapter, false, false);
    const before = JSON.stringify(store);

    for (const state of states) {
      assert.equal(await store.getNotificationPermission(), state);
      assert.deepEqual(calls.at(-1), ['getNotificationPermission']);
    }
    assert.ok(!calls.some(([call]) => call === 'requestNotificationPermission'));
    assert.equal(await store.requestNotificationPermission(), 'granted');
    assert.deepEqual(calls.at(-1), ['requestNotificationPermission']);
    await store.openNotificationSettings();
    assert.deepEqual(calls.at(-1), ['openNotificationSettings']);
    assert.equal(JSON.stringify(store), before);

    failure = { code: 'configuration_failed', message: 'permission request failed' };
    const count = calls.length;
    await assert.rejects(store.requestNotificationPermission(), (cause) => cause === failure);
    assert.equal(calls.length, count + 1);
    await assert.rejects(store.getNotificationPermission(), (cause) => cause === failure);
    assert.equal(calls.length, count + 2);
    assert.equal(JSON.stringify(store), before);
  });
});

