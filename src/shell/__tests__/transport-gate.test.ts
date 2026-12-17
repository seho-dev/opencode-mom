import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { createRawSnippet } from 'svelte';
import { beforeEach, expect, test, vi } from 'vitest';
import { en } from '$src/i18n/dictionaries/en.js';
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
  mode: 'browser' as string,
  adapter: { marker: 'adapter' },
  ready: vi.fn(),
  onUnauthorized: vi.fn((_callback: () => void) => () => {}),
}));

const storeFactory = vi.hoisted(() => ({ created: 0 }));

vi.mock('$src/config/store.svelte.js', () => ({
  createConfigStore: () => ({ id: ++storeFactory.created, reloadKeepingDraft: vi.fn().mockResolvedValue(undefined) }),
}));
vi.mock('$src/config/transport.js', () => ({ createTransportBootstrap: () => transport }));
vi.mock('../ReadyConsole.svelte', () => import('./transport-gate-ready-stub.svelte'));

const failure = { code: 'service_unavailable', message: 'down' };
const capabilities = { read: true, notifications: true, island: false };
const child = createRawSnippet(() => ({ render: () => '<span>gate child</span>' }));

function mount() {
  return render(TransportGate, { children: child });
}

beforeEach(() => {
  storeFactory.created = 0;
  transport.mode = 'browser';
  transport.ready.mockReset();
  transport.onUnauthorized.mockReset();
  transport.onUnauthorized.mockReturnValue(() => {});
  transport.ready.mockResolvedValue(capabilities);
});

test('a browser probe failure shows a generic failure with a retry and no pairing', async () => {
  transport.ready.mockRejectedValueOnce(failure);
  mount();

  const alert = await screen.findByRole('alert');
  expect(alert.textContent).toBe(en['dashboard.configFailed']);
  expect(screen.queryByTestId('ready-console')).toBeNull();
  expect(screen.queryByTestId('pairing-panel')).toBeNull();

  // The retry re-probes the local management listener.
  transport.ready.mockResolvedValueOnce(capabilities);
  await fireEvent.click(screen.getByRole('button', { name: en['configuration.retry'] }));
  expect(await screen.findByTestId('ready-console')).toBeTruthy();
  expect(transport.ready).toHaveBeenCalledTimes(2);
  expect(screen.queryByRole('alert')).toBeNull();
});

test('the browser gate never subscribes to an unauthorized callback and never pairs', async () => {
  mount();
  expect(await screen.findByTestId('ready-console')).toBeTruthy();
  expect(transport.onUnauthorized).not.toHaveBeenCalled();
  expect('pair' in transport).toBe(false);
  expect('logout' in transport).toBe(false);
});

test('a failed browser probe creates no store and a successful retry creates exactly one', async () => {
  transport.ready.mockRejectedValueOnce(failure);
  mount();

  await screen.findByRole('alert');
  expect(storeFactory.created).toBe(0);

  transport.ready.mockResolvedValueOnce(capabilities);
  await fireEvent.click(screen.getByRole('button', { name: en['configuration.retry'] }));
  const ready = await screen.findByTestId('ready-console');
  expect(storeFactory.created).toBe(1);
  expect(ready.dataset['storeId']).toBe('1');
});

test('ready capabilities are forwarded to the ready console', async () => {
  transport.ready.mockResolvedValueOnce({ notifications: false, island: true });
  mount();
  const ready = await screen.findByTestId('ready-console');
  expect(JSON.parse(ready.dataset['capabilities'] ?? '{}')).toEqual({ notifications: false, island: true });
});

test('a native probe failure stays silent and recovers through the timed auto-retry', async () => {
  transport.mode = 'native';
  transport.ready.mockRejectedValueOnce(failure).mockResolvedValueOnce(capabilities);
  mount();

  await waitFor(() => expect(screen.getByRole('status')).toBeTruthy());
  expect(screen.queryByRole('alert')).toBeNull();
  expect(screen.queryByRole('button', { name: /retry/i })).toBeNull();

  await waitFor(() => expect(transport.ready).toHaveBeenCalledTimes(2), { timeout: 3000 });
  await waitFor(() => expect(screen.getByTestId('ready-console')).toBeTruthy(), { timeout: 3000 });
});

test('a later native 401 keeps the mounted page and retries in the background', async () => {
  transport.mode = 'native';
  let fireUnauthorized = () => {};
  transport.onUnauthorized.mockImplementation((callback) => {
    fireUnauthorized = callback;
    return () => {};
  });
  mount();
  expect(await screen.findByTestId('ready-console')).toBeTruthy();
  const storeId = screen.getByTestId('ready-console').dataset['storeId'];

  fireUnauthorized();

  // The page stays mounted: a replaced window token is not a lost session.
  expect(screen.getByTestId('ready-console')).toBeTruthy();
  expect(screen.getByTestId('ready-console').dataset['storeId']).toBe(storeId);
  expect(storeFactory.created).toBe(1);
  expect(screen.queryByRole('alert')).toBeNull();

  await waitFor(() => expect(transport.ready).toHaveBeenCalledTimes(2), { timeout: 3000 });
  expect(screen.getByTestId('ready-console')).toBeTruthy();
});

test('late ready result after teardown is ignored', async () => {
  const attempt = deferred<typeof capabilities>();
  transport.ready.mockReturnValue(attempt.promise);
  const view = mount();
  view.unmount();

  attempt.resolve(capabilities);
  await Promise.resolve();
  expect(screen.queryByTestId('ready-console')).toBeNull();
  expect(screen.queryByRole('alert')).toBeNull();
});

test('a fresh gate mount builds its own store; store identity does not leak across mounts', async () => {
  const first = mount();
  expect((await screen.findByTestId('ready-console')).dataset['storeId']).toBe('1');
  first.unmount();

  mount();
  expect((await screen.findByTestId('ready-console')).dataset['storeId']).toBe('2');
  expect(storeFactory.created).toBe(2);
});
