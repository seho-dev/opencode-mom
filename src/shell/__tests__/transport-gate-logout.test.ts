import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { createRawSnippet } from 'svelte';
import { beforeEach, expect, test, vi } from 'vitest';
import TransportGate from '../TransportGate.svelte';

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (cause: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

const transport = vi.hoisted(() => ({
  adapter: { marker: 'adapter' },
  mode: 'browser',
  ready: vi.fn(),
  pair: vi.fn(),
  logout: vi.fn(),
  onUnauthorized: vi.fn((_callback: () => void) => () => {}),
}));

const storeFactory = vi.hoisted(() => ({ created: 0 }));

vi.mock('$src/config/store.svelte.js', () => ({
  createConfigStore: () => ({
    id: ++storeFactory.created,
    reloadKeepingDraft: vi.fn().mockResolvedValue(undefined),
  }),
}));
vi.mock('$src/config/transport.js', () => ({ createTransportBootstrap: () => transport }));
vi.mock('@tauri-apps/api/core', () => ({ isTauri: () => false }));
vi.mock('../ReadyConsole.svelte', () => import('./transport-gate-logout-ready-stub.svelte'));
vi.mock('../PairingPanel.svelte', () => import('./transport-gate-pairing-stub.svelte'));

const unauthorized = { code: 'unauthenticated', message: 'no session' };
const failure = { code: 'service_unavailable', message: 'down' };
const child = createRawSnippet(() => ({ render: () => '<span>gate child</span>' }));

function mount() {
  return render(TransportGate, { children: child });
}

beforeEach(() => {
  storeFactory.created = 0;
  transport.ready.mockReset();
  transport.pair.mockReset();
  transport.logout.mockReset();
  transport.onUnauthorized.mockReset();
  transport.onUnauthorized.mockReturnValue(() => {});
  transport.ready.mockResolvedValue({ read: true, notifications: true, island: false });
  transport.pair.mockResolvedValue({ read: true, notifications: true, island: false });
  transport.logout.mockResolvedValue(undefined);
});

test('browser logout success returns to pairing and preserves the same store across re-ready', async () => {
  mount();
  const ready = await screen.findByTestId('ready-console');
  const storeId = ready.dataset['storeId'];
  expect(storeId).toBe('1');
  expect(screen.getByTestId('browser-logout')).toBeTruthy();

  await fireEvent.click(screen.getByTestId('browser-logout'));
  expect(transport.logout).toHaveBeenCalledOnce();

  const pairing = await screen.findByTestId('pairing-panel');
  expect(pairing.dataset['error']).toBe('false');
  expect(screen.queryByTestId('ready-console')).toBeNull();
  expect(storeFactory.created).toBe(1);

  await fireEvent.click(screen.getByTestId('retry'));
  const reloaded = await screen.findByTestId('ready-console');
  expect(reloaded.dataset['storeId']).toBe(storeId);
  expect(storeFactory.created).toBe(1);
  expect(transport.ready).toHaveBeenCalledTimes(2);
});

test('a second logout click while one is pending does not issue another request', async () => {
  const attempt = deferred<void>();
  transport.logout.mockReturnValueOnce(attempt.promise);
  mount();
  await screen.findByTestId('ready-console');

  const button = screen.getByTestId('browser-logout');
  await fireEvent.click(button);
  await fireEvent.click(button);
  expect(transport.logout).toHaveBeenCalledOnce();

  attempt.resolve(undefined);
  await screen.findByTestId('pairing-panel');
  expect(transport.logout).toHaveBeenCalledOnce();
});

test('a lost-response logout stays in the ready console with an unknown-result flag and permits another explicit attempt', async () => {
  transport.logout.mockRejectedValueOnce(failure);
  mount();
  await screen.findByTestId('ready-console');

  await fireEvent.click(screen.getByTestId('browser-logout'));
  await waitFor(() => expect(screen.getByTestId('ready-console').dataset['logoutError']).toBe('true'));
  // A lost response is not a confirmed sign-out: never drop the user into pairing as if it succeeded.
  expect(screen.queryByTestId('pairing-panel')).toBeNull();
  expect(storeFactory.created).toBe(1);

  const retry = deferred<void>();
  transport.logout.mockReturnValueOnce(retry.promise);
  await fireEvent.click(screen.getByTestId('browser-logout'));
  expect(screen.getByTestId('ready-console').dataset['logoutError']).toBe('false');
  expect(transport.logout).toHaveBeenCalledTimes(2);

  retry.resolve(undefined);
  await screen.findByTestId('pairing-panel');
  expect(storeFactory.created).toBe(1);
});

test('an unauthenticated logout opens pairing silently without an error banner', async () => {
  transport.logout.mockRejectedValueOnce(unauthorized);
  mount();
  await screen.findByTestId('ready-console');

  await fireEvent.click(screen.getByTestId('browser-logout'));
  const pairing = await screen.findByTestId('pairing-panel');
  expect(pairing.dataset['error']).toBe('false');
  expect(storeFactory.created).toBe(1);
});

test('a late logout result after teardown is ignored', async () => {
  const attempt = deferred<void>();
  transport.logout.mockReturnValueOnce(attempt.promise);
  const view = mount();
  await screen.findByTestId('ready-console');

  await fireEvent.click(screen.getByTestId('browser-logout'));
  view.unmount();
  attempt.resolve(undefined);
  await Promise.resolve();
  expect(screen.queryByTestId('pairing-panel')).toBeNull();
  expect(screen.queryByTestId('ready-console')).toBeNull();
});

test('a logout that never completes times out after 15s, keeps the ready console and allows a manual retry', async () => {
  const attempt = deferred<void>();
  transport.logout.mockReturnValueOnce(attempt.promise);
  const view = mount();
  const ready = await screen.findByTestId('ready-console');
  expect(ready.dataset['logoutError']).toBe('false');

  vi.useFakeTimers();
  try {
    await fireEvent.click(screen.getByTestId('browser-logout'));
    expect(transport.logout).toHaveBeenCalledOnce();

    await vi.advanceTimersByTimeAsync(15_000);
    await Promise.resolve();

    expect(screen.getByTestId('ready-console').dataset['logoutError']).toBe('true');
    expect(screen.queryByTestId('pairing-panel')).toBeNull();
    expect(storeFactory.created).toBe(1);
    expect(transport.logout).toHaveBeenCalledOnce();

    await fireEvent.click(screen.getByTestId('browser-logout'));
    expect(transport.logout).toHaveBeenCalledTimes(2);
  } finally {
    vi.useRealTimers();
    view.unmount();
  }
});

test('native mode hides the logout control entirely', async () => {
  transport.mode = 'native';
  mount();
  const ready = await screen.findByTestId('ready-console');
  expect(ready.dataset['hasAdapter']).toBe('true');
  expect(screen.queryByTestId('browser-logout')).toBeNull();
  expect(transport.logout).not.toHaveBeenCalled();
});
