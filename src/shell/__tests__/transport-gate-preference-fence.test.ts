import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { createRawSnippet } from 'svelte';
import { beforeEach, expect, test, vi } from 'vitest';
import TransportGate from '../TransportGate.svelte';
import { captured } from './transport-gate-fence-stub.svelte';

type Deferred = { promise: Promise<void>; resolve: () => void; reject: (cause: unknown) => void };

const unauthenticated = { code: 'unauthenticated', message: 'no session' };
const group = {
  id: 'g1',
  name: 'Loaded',
  description: '',
  type: 'native',
  openCodeAgentOverrides: [],
  slimAgentOverrides: null,
  omoAgentOverrides: null,
  omoCategoryMappings: null,
  isEnabled: true,
  updatedAt: '2026-01-01T00:00:00Z',
};

// Stub transport mirrors transport.ts: on a 401, subscribers fire synchronously,
// before the JSON body (and therefore the rejection) resolves.
const transport = vi.hoisted(() => ({
  state: { groups: [] as unknown[] },
  adapter: {
    loadAppState: vi.fn(),
    opencodeListModels: vi.fn(async () => []),
    readPreferences: vi.fn(async () => ({
      theme: 'dark' as const,
      locale: 'en' as const,
      defaultPlugin: 'native' as const,
    })),
    savePreferences: vi.fn(),
    saveGroup: vi.fn(),
  },
  ready: vi.fn(),
  pair: vi.fn(),
  onUnauthorized: vi.fn((_callback: () => void) => () => {}),
}));

const harness = vi.hoisted(() => ({
  saveDeferred: null as Deferred | null,
  fireUnauthorized: null as null | (() => void),
}));

// Real store: only the transport boundary is stubbed.
vi.mock('$src/config/transport.js', () => ({ createTransportBootstrap: () => transport }));
vi.mock('../ReadyConsole.svelte', () => import('./transport-gate-fence-stub.svelte'));
vi.mock('../PairingPanel.svelte', () => import('./transport-gate-pairing-stub.svelte'));

const child = createRawSnippet(() => ({ render: () => '<span>gate child</span>' }));

beforeEach(() => {
  transport.state.groups = [];
  transport.ready.mockReset();
  transport.pair.mockReset();
  transport.onUnauthorized.mockReset();
  transport.adapter.loadAppState.mockReset();
  transport.adapter.opencodeListModels.mockClear();
  transport.adapter.readPreferences.mockClear();
  transport.adapter.savePreferences.mockReset();
  transport.adapter.saveGroup.mockReset();
  transport.ready.mockResolvedValue({ read: true });
  transport.pair.mockResolvedValue({ read: true });
  transport.adapter.loadAppState.mockImplementation(async () => ({
    providers: [],
    agents: [],
    groups: transport.state.groups,
    selectedGroupId: null,
    preferences: { theme: 'dark' as const, locale: 'en' as const, defaultPlugin: 'native' as const },
  }));
  transport.adapter.saveGroup.mockResolvedValue(undefined);
  transport.onUnauthorized.mockImplementation((callback: () => void) => {
    harness.fireUnauthorized = callback;
    return () => {};
  });
  transport.adapter.savePreferences.mockImplementation(() => {
    let resolve!: () => void;
    let reject!: (cause: unknown) => void;
    const promise = new Promise<void>((res, rej) => {
      resolve = res;
      reject = rej;
    });
    harness.saveDeferred = { promise, resolve, reject };
    // transport.ts notifies subscribers on a 401 before response.json() resolves.
    harness.fireUnauthorized?.();
    return promise;
  });
  harness.saveDeferred = null;
  harness.fireUnauthorized = null;
  captured.current = null;
});

test('401 during a save; re-pair before the old response completes keeps the fence and blocks new writes', async () => {
  render(TransportGate, { children: child });
  expect((await screen.findByTestId('ready-console')).dataset['blocked']).toBe('false');
  const originalStore = captured.current;
  expect(originalStore).toBeTruthy();

  // 401 arrives: stub notifies onUnauthorized synchronously and leaves the save unresolved.
  await fireEvent.click(screen.getByTestId('save-theme'));
  await waitFor(() => expect(screen.getByTestId('pairing-panel')).toBeTruthy());
  expect(transport.adapter.savePreferences).toHaveBeenCalledTimes(1);
  expect(harness.saveDeferred).not.toBeNull();
  expect(screen.queryByTestId('ready-console')).toBeNull();

  // Re-pair before the old response finishes: same store, still busy from the in-flight save.
  await fireEvent.click(screen.getByTestId('pair'));
  const repaired = await screen.findByTestId('ready-console');
  expect(captured.current).toBe(originalStore);
  expect(repaired.dataset['blocked']).toBe('true');
  expect(repaired.dataset['uncertain']).toBe('false');

  // New preference write is refused while the old save is unresolved, with no adapter dispatch.
  await fireEvent.click(screen.getByTestId('write-omo'));
  await waitFor(() => expect(screen.getByTestId('write-result').textContent).toBe('busy:not_dispatched'));
  expect(transport.adapter.savePreferences).toHaveBeenCalledTimes(1);

  // Old response completes late with an uncertain (mutation) outcome.
  const pending = harness.saveDeferred;
  if (!pending) throw new Error('save request was not dispatched');
  pending.reject({ code: 'unauthenticated', message: 'no session', outcome: { disposition: 'unknown' } });
  await waitFor(() => expect(screen.getByTestId('ready-console').dataset['uncertain']).toBe('true'));
  expect(screen.getByTestId('ready-console').dataset['blocked']).toBe('true');
  expect(screen.getByTestId('ready-console').dataset['errorDisposition']).toBe('unknown');

  // A readback does not clear the fence: disposition is not `applied`.
  await fireEvent.click(screen.getByTestId('refresh-prefs'));
  await waitFor(() => expect(screen.getByTestId('refresh-result').textContent).toBe('done'));
  expect(screen.getByTestId('ready-console').dataset['uncertain']).toBe('true');

  // New preference writes remain blocked and never reach the adapter.
  await fireEvent.click(screen.getByTestId('write-slim'));
  await waitFor(() => expect(screen.getByTestId('write-result').textContent).toBe('busy:not_dispatched'));
  expect(transport.adapter.savePreferences).toHaveBeenCalledTimes(1);
});

test('first authentication initializes once; each re-pair reloads exactly once', async () => {
  render(TransportGate, { children: child });
  await screen.findByTestId('ready-console');
  await waitFor(() => expect(transport.adapter.loadAppState).toHaveBeenCalledTimes(1));

  harness.fireUnauthorized?.();
  await screen.findByTestId('pairing-panel');
  await fireEvent.click(screen.getByTestId('pair'));
  await screen.findByTestId('ready-console');
  await waitFor(() => expect(transport.adapter.loadAppState).toHaveBeenCalledTimes(2));

  harness.fireUnauthorized?.();
  await screen.findByTestId('pairing-panel');
  await fireEvent.click(screen.getByTestId('pair'));
  await screen.findByTestId('ready-console');
  await waitFor(() => expect(transport.adapter.loadAppState).toHaveBeenCalledTimes(3));
});

test('re-pair reload preserves the preference fence and the recovering draft', async () => {
  render(TransportGate, { children: child });
  await screen.findByTestId('ready-console');
  await waitFor(() => expect(transport.adapter.loadAppState).toHaveBeenCalledTimes(1));

  transport.adapter.saveGroup.mockRejectedValueOnce({ code: 'validation_failed', message: 'bad draft' });
  await fireEvent.click(screen.getByTestId('seed-draft'));
  await waitFor(() => expect(screen.getByTestId('ready-console').dataset['draft']).toBe('saveGroup'));

  // 401 on a preference save unmounts the console; the old response rejects after the fence.
  await fireEvent.click(screen.getByTestId('save-theme'));
  await screen.findByTestId('pairing-panel');
  const pending = harness.saveDeferred;
  if (!pending) throw new Error('save request was not dispatched');
  pending.reject({ code: 'unauthenticated', message: 'no session', outcome: { disposition: 'unknown' } });
  const store = captured.current;
  if (!store) throw new Error('store was not created');
  await waitFor(() => expect(store.preferencesUncertain).toBe(true));

  // Re-pair triggers reloadKeepingDraft(): the fence and draft must survive.
  await fireEvent.click(screen.getByTestId('pair'));
  const repaired = await screen.findByTestId('ready-console');
  await waitFor(() => expect(transport.adapter.loadAppState).toHaveBeenCalledTimes(2));
  expect(repaired.dataset['uncertain']).toBe('true');
  expect(repaired.dataset['blocked']).toBe('true');
  expect(repaired.dataset['errorDisposition']).toBe('unknown');
  expect(repaired.dataset['draft']).toBe('saveGroup');
});

test('startup 401 then re-pair loads fresh state, never an empty or stale console', async () => {
  transport.state.groups = [group];
  transport.ready.mockImplementationOnce(async () => {
    harness.fireUnauthorized?.();
    throw unauthenticated;
  });

  render(TransportGate, { children: child });
  const pairing = await screen.findByTestId('pairing-panel');
  expect(pairing.dataset['error']).toBe('false');
  expect(captured.current).toBeNull();

  await fireEvent.click(screen.getByTestId('pair'));
  const readyConsole = await screen.findByTestId('ready-console');
  await waitFor(() => expect(readyConsole.dataset['groupsCount']).toBe('1'));
  expect(transport.adapter.loadAppState).toHaveBeenCalledTimes(1);
});
