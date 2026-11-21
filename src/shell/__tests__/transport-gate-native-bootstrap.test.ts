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
  mode: 'native' as string,
  adapter: { marker: 'adapter' },
  ready: vi.fn(),
  pair: vi.fn(),
  logout: vi.fn(),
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
const capabilities = { read: true, notifications: true, island: false };
const child = createRawSnippet(() => ({ render: () => '<span>gate child</span>' }));

function mount() {
  return render(TransportGate, { children: child });
}

beforeEach(() => {
  transport.mode = 'native';
  storeFactory.created = 0;
  transport.ready.mockReset();
  transport.pair.mockReset();
  transport.logout.mockReset();
  transport.onUnauthorized.mockReset();
  transport.onUnauthorized.mockReturnValue(() => {});
  transport.ready.mockResolvedValue(capabilities);
  transport.pair.mockResolvedValue(capabilities);
  transport.logout.mockResolvedValue(undefined);
});

test.each([
  ['generic failure', failure],
  ['unauthenticated', unauthorized],
])('native %s never shows pairing and recovers through a ready retry', async (_label, error) => {
  transport.ready.mockRejectedValueOnce(error).mockResolvedValueOnce(capabilities);
  mount();

  await screen.findByRole('alert');
  expect(screen.queryByTestId('pairing-panel')).toBeNull();
  expect(screen.queryByTestId('ready-console')).toBeNull();
  expect(transport.pair).not.toHaveBeenCalled();

  await fireEvent.click(screen.getByRole('button', { name: /retry/i }));
  expect(await screen.findByTestId('ready-console')).toBeTruthy();
  expect(transport.ready).toHaveBeenCalledTimes(2);
});

test('a later native 401 never reopens pairing and recovers through a ready retry', async () => {
  let fireUnauthorized = () => {};
  transport.onUnauthorized.mockImplementation((callback) => {
    fireUnauthorized = callback;
    return () => {};
  });
  transport.ready.mockResolvedValue(capabilities);
  mount();
  expect(await screen.findByTestId('ready-console')).toBeTruthy();

  fireUnauthorized();
  await waitFor(() => expect(screen.queryByTestId('ready-console')).toBeNull());
  await screen.findByRole('alert');
  expect(screen.queryByTestId('pairing-panel')).toBeNull();
  expect(transport.pair).not.toHaveBeenCalled();

  await fireEvent.click(screen.getByRole('button', { name: /retry/i }));
  expect(await screen.findByTestId('ready-console')).toBeTruthy();
  expect(transport.ready).toHaveBeenCalledTimes(2);
});

test('native recovery retry reuses the existing store without re-pairing', async () => {
  transport.ready.mockRejectedValueOnce(unauthorized).mockResolvedValueOnce(capabilities);
  mount();
  await screen.findByRole('alert');
  expect(storeFactory.created).toBe(0);

  await fireEvent.click(screen.getByRole('button', { name: /retry/i }));
  const ready = await screen.findByTestId('ready-console');
  expect(ready.dataset['storeId']).toBe('1');
  expect(storeFactory.created).toBe(1);
  expect(transport.pair).not.toHaveBeenCalled();
});

test('browser bootstrap failure still opens pairing instead of a native error', async () => {
  transport.mode = 'browser';
  transport.ready.mockRejectedValueOnce(failure);
  mount();

  const pairing = await screen.findByTestId('pairing-panel');
  expect(pairing.dataset['error']).toBe('true');
  expect(screen.queryByRole('alert')).toBeNull();
  expect(screen.queryByTestId('ready-console')).toBeNull();
});

test('browser unauthenticated bootstrap still opens silent pairing', async () => {
  transport.mode = 'browser';
  transport.ready.mockRejectedValueOnce(unauthorized);
  mount();

  const pairing = await screen.findByTestId('pairing-panel');
  expect(pairing.dataset['error']).toBe('false');
  expect(screen.queryByRole('alert')).toBeNull();
});
