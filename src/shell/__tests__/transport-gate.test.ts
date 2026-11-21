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
  ready: vi.fn(),
  pair: vi.fn(),
  onUnauthorized: vi.fn((_callback: () => void) => () => {}),
}));

const storeFactory = vi.hoisted(() => ({ created: 0 }));

vi.mock('$src/config/store.svelte.js', () => ({
  createConfigStore: () => ({ id: ++storeFactory.created, reloadKeepingDraft: vi.fn().mockResolvedValue(undefined) }),
}));
vi.mock('$src/config/transport.js', () => ({ createTransportBootstrap: () => transport }));
vi.mock('../ReadyConsole.svelte', () => import('./transport-gate-ready-stub.svelte'));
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
  transport.onUnauthorized.mockReset();
  transport.onUnauthorized.mockReturnValue(() => {});
  transport.ready.mockResolvedValue({ read: true, notifications: true, island: false });
  transport.pair.mockResolvedValue({ read: true, notifications: true, island: false });
});

test('initial ready failure is treated as pairing, not as an expiry', async () => {
  transport.ready.mockRejectedValue(failure);
  mount();
  expect(await screen.findByTestId('pairing-panel')).toBeTruthy();
  expect(screen.getByTestId('pairing-panel').dataset['error']).toBe('true');
  expect(screen.queryByTestId('ready-console')).toBeNull();
});

test('an unauthenticated initial error opens pairing without an error banner', async () => {
  transport.ready.mockRejectedValue(unauthorized);
  mount();
  await screen.findByTestId('pairing-panel');
  expect(screen.getByTestId('pairing-panel').dataset['error']).toBe('false');
  expect(transport.onUnauthorized).toHaveBeenCalledOnce();
});

test('pairing success shows the ready console and a later 401 reopens pairing', async () => {
  let fireUnauthorized = () => {};
  transport.onUnauthorized.mockImplementation((callback) => {
    fireUnauthorized = callback;
    return () => {};
  });
  transport.ready.mockRejectedValueOnce(unauthorized);
  mount();
  await screen.findByTestId('pairing-panel');

  await fireEvent.click(screen.getByTestId('pair'));
  const ready = await screen.findByTestId('ready-console');
  expect(ready.dataset['hasAdapter']).toBe('true');
  expect(JSON.parse(ready.dataset['capabilities'] ?? '{}')).toEqual({
    read: true,
    notifications: true,
    island: false,
  });
  expect(transport.pair).toHaveBeenCalledExactlyOnceWith('CODE');

  fireUnauthorized();
  await waitFor(() => expect(screen.getByTestId('pairing-panel')).toBeTruthy());
  expect(screen.getByTestId('pairing-panel').dataset['error']).toBe('false');
  expect(screen.queryByTestId('ready-console')).toBeNull();
});

test('a failed pair leaves the gate on pairing so the user can retry', async () => {
  transport.ready.mockRejectedValueOnce(unauthorized);
  mount();
  await screen.findByTestId('pairing-panel');
  transport.pair.mockRejectedValueOnce(unauthorized);

  await fireEvent.click(screen.getByTestId('pair'));
  await waitFor(() => expect(transport.pair).toHaveBeenCalledOnce());
  expect(screen.getByTestId('pairing-panel')).toBeTruthy();

  transport.pair.mockResolvedValueOnce({ read: true });
  await fireEvent.click(screen.getByTestId('pair'));
  expect(await screen.findByTestId('ready-console')).toBeTruthy();
});

test('retry after a failed ready runs a second bootstrap attempt', async () => {
  const attempt = deferred();
  transport.ready.mockReturnValueOnce(attempt.promise).mockResolvedValueOnce({ read: true });
  mount();
  expect(screen.getByRole('status')).toBeTruthy();

  attempt.reject(failure);
  await screen.findByTestId('pairing-panel');
  await fireEvent.click(screen.getByTestId('retry'));
  expect(await screen.findByTestId('ready-console')).toBeTruthy();
  expect(transport.ready).toHaveBeenCalledTimes(2);
});

test('late ready result after teardown is ignored', async () => {
  const attempt = deferred();
  transport.ready.mockReturnValue(attempt.promise);
  const view = mount();
  view.unmount();

  attempt.resolve({ read: true });
  await Promise.resolve();
  expect(screen.queryByTestId('ready-console')).toBeNull();
  expect(screen.queryByTestId('pairing-panel')).toBeNull();
});

test('ready capabilities are forwarded to the ready console', async () => {
  transport.ready.mockResolvedValueOnce({ notifications: false, island: true });
  mount();
  const ready = await screen.findByTestId('ready-console');
  expect(JSON.parse(ready.dataset['capabilities'] ?? '{}')).toEqual({ notifications: false, island: true });
});

test('no store is created while pairing; ready creates one store reused after a 401 and re-pair', async () => {
  let fireUnauthorized = () => {};
  transport.onUnauthorized.mockImplementation((callback) => {
    fireUnauthorized = callback;
    return () => {};
  });
  transport.ready.mockRejectedValueOnce(unauthorized);
  mount();
  await screen.findByTestId('pairing-panel');
  expect(storeFactory.created).toBe(0);

  await fireEvent.click(screen.getByTestId('pair'));
  const first = await screen.findByTestId('ready-console');
  expect(storeFactory.created).toBe(1);
  const firstStoreId = first.dataset['storeId'];
  expect(firstStoreId).toBe('1');

  fireUnauthorized();
  await waitFor(() => expect(screen.getByTestId('pairing-panel')).toBeTruthy());
  expect(storeFactory.created).toBe(1);

  await fireEvent.click(screen.getByTestId('pair'));
  const second = await screen.findByTestId('ready-console');
  // Re-pairing reuses the same store, never rebuilds it.
  expect(storeFactory.created).toBe(1);
  expect(second.dataset['storeId']).toBe(firstStoreId);
});

test('failed ready and retry pair still create exactly one store on first authentication', async () => {
  const attempt = deferred();
  transport.ready.mockReturnValueOnce(attempt.promise).mockResolvedValueOnce({ read: true });
  mount();
  expect(storeFactory.created).toBe(0);

  attempt.reject(failure);
  await screen.findByTestId('pairing-panel');
  // A failed ready never creates a store.
  expect(storeFactory.created).toBe(0);

  await fireEvent.click(screen.getByTestId('retry'));
  const ready = await screen.findByTestId('ready-console');
  expect(storeFactory.created).toBe(1);
  expect(ready.dataset['storeId']).toBe('1');
});

test('a fresh gate mount builds its own store; store identity does not leak across mounts', async () => {
  const first = mount();
  expect((await screen.findByTestId('ready-console')).dataset['storeId']).toBe('1');
  first.unmount();

  mount();
  expect((await screen.findByTestId('ready-console')).dataset['storeId']).toBe('2');
  expect(storeFactory.created).toBe(2);
});
