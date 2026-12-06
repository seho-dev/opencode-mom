import { render, screen, waitFor } from '@testing-library/svelte';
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
])('native %s shows a silent loading status and recovers through the timed auto-retry', async (_label, error) => {
  transport.ready.mockRejectedValueOnce(error).mockResolvedValueOnce(capabilities);
  mount();

  // Failed native bootstrap: loading status, never an alert, retry button, or pairing.
  await waitFor(() => expect(screen.getByRole('status')).toBeTruthy());
  expect(screen.queryByRole('alert')).toBeNull();
  expect(screen.queryByRole('button', { name: /retry/i })).toBeNull();
  expect(screen.queryByTestId('pairing-panel')).toBeNull();
  expect(screen.queryByTestId('ready-console')).toBeNull();
  expect(transport.pair).not.toHaveBeenCalled();

  // The auto-retry fires on the 1s schedule without any user action.
  await waitFor(() => expect(transport.ready).toHaveBeenCalledTimes(2), { timeout: 3000 });
  await waitFor(() => expect(screen.getByTestId('ready-console')).toBeTruthy(), { timeout: 3000 });
});

test('a later native 401 never reopens pairing and recovers through the timed auto-retry', async () => {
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
  await waitFor(() => expect(screen.getByRole('status')).toBeTruthy());
  expect(screen.queryByRole('alert')).toBeNull();
  expect(screen.queryByTestId('pairing-panel')).toBeNull();
  expect(transport.pair).not.toHaveBeenCalled();

  await waitFor(() => expect(transport.ready).toHaveBeenCalledTimes(2), { timeout: 3000 });
  await waitFor(() => expect(screen.getByTestId('ready-console')).toBeTruthy(), { timeout: 3000 });
});

test('native auto-recovery reuses the existing store without re-pairing', async () => {
  transport.ready.mockRejectedValueOnce(unauthorized).mockResolvedValueOnce(capabilities);
  mount();

  await waitFor(() => expect(screen.getByRole('status')).toBeTruthy());
  expect(storeFactory.created).toBe(0);

  await waitFor(() => expect(transport.ready).toHaveBeenCalledTimes(2), { timeout: 3000 });
  const ready = await waitFor(() => screen.getByTestId('ready-console'), { timeout: 3000 });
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

test('native backoff grows across consecutive failures and recovers without pairing', async () => {
  transport.ready.mockRejectedValueOnce(failure).mockRejectedValueOnce(failure).mockResolvedValueOnce(capabilities);
  vi.useFakeTimers();
  try {
    mount();
    await vi.advanceTimersByTimeAsync(0);
    expect(screen.getByRole('status')).toBeTruthy();

    await vi.advanceTimersByTimeAsync(1000);
    expect(transport.ready).toHaveBeenCalledTimes(2);
    // Still failed: no alert or pairing appears while the backoff is pending.
    expect(screen.queryByRole('alert')).toBeNull();
    expect(screen.queryByTestId('pairing-panel')).toBeNull();

    await vi.advanceTimersByTimeAsync(1999);
    expect(transport.ready).toHaveBeenCalledTimes(2);
    expect(screen.queryByTestId('pairing-panel')).toBeNull();
    expect(screen.queryByRole('alert')).toBeNull();
    await vi.advanceTimersByTimeAsync(1);
    expect(transport.ready).toHaveBeenCalledTimes(3);
    expect(screen.queryByTestId('pairing-panel')).toBeNull();
    expect(screen.queryByRole('alert')).toBeNull();
    expect(screen.getByTestId('ready-console')).toBeTruthy();
  } finally {
    vi.useRealTimers();
  }
});

test('a scheduled native retry never fires after teardown', async () => {
  transport.ready.mockRejectedValueOnce(failure);
  vi.useFakeTimers();
  try {
    const view = mount();
    await vi.advanceTimersByTimeAsync(0);
    expect(screen.getByRole('status')).toBeTruthy();
    view.unmount();

    await vi.advanceTimersByTimeAsync(30_000);
    expect(transport.ready).toHaveBeenCalledTimes(1);
  } finally {
    vi.useRealTimers();
  }
});

test('repeated native 401s collapse onto one pending retry timer', async () => {
  let fireUnauthorized = () => {};
  transport.onUnauthorized.mockImplementation((callback) => {
    fireUnauthorized = callback;
    return () => {};
  });
  transport.ready.mockResolvedValue(capabilities);
  mount();
  expect(await screen.findByTestId('ready-console')).toBeTruthy();

  vi.useFakeTimers();
  try {
    fireUnauthorized();
    fireUnauthorized();
    await vi.advanceTimersByTimeAsync(999);
    expect(transport.ready).toHaveBeenCalledTimes(1);
    await vi.advanceTimersByTimeAsync(1);
    expect(transport.ready).toHaveBeenCalledTimes(2);
    expect(screen.getByTestId('ready-console')).toBeTruthy();
    expect(screen.queryByTestId('pairing-panel')).toBeNull();
  } finally {
    vi.useRealTimers();
  }
});

test('browser runtime 401 opens pairing with the session-expired banner and never auto-retries', async () => {
  transport.mode = 'browser';
  let fireUnauthorized = () => {};
  transport.onUnauthorized.mockImplementation((callback) => {
    fireUnauthorized = callback;
    return () => {};
  });
  mount();
  expect(await screen.findByTestId('ready-console')).toBeTruthy();

  fireUnauthorized();
  const pairing = await screen.findByTestId('pairing-panel');
  expect(pairing.dataset['sessionExpired']).toBe('true');
  expect(pairing.dataset['error']).toBe('false');

  vi.useFakeTimers();
  try {
    await vi.advanceTimersByTimeAsync(30_000);
    expect(transport.ready).toHaveBeenCalledTimes(1);
    expect(screen.getByTestId('pairing-panel')).toBeTruthy();
  } finally {
    vi.useRealTimers();
  }
});
