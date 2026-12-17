import { render, screen, waitFor } from '@testing-library/svelte';
import { createRawSnippet } from 'svelte';
import { beforeEach, expect, test, vi } from 'vitest';
import TransportGate from '../TransportGate.svelte';

const transport = vi.hoisted(() => ({
  mode: 'native' as string,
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
  transport.mode = 'native';
  transport.ready.mockReset();
  transport.onUnauthorized.mockReset();
  transport.onUnauthorized.mockReturnValue(() => {});
  transport.ready.mockResolvedValue(capabilities);
});

test('native auto-recovery reuses the existing store instead of rebuilding it', async () => {
  transport.ready.mockRejectedValueOnce(failure).mockResolvedValueOnce(capabilities);
  mount();

  await waitFor(() => expect(screen.getByRole('status')).toBeTruthy());
  expect(storeFactory.created).toBe(0);

  await waitFor(() => expect(transport.ready).toHaveBeenCalledTimes(2), { timeout: 3000 });
  const ready = await waitFor(() => screen.getByTestId('ready-console'), { timeout: 3000 });
  expect(ready.dataset['storeId']).toBe('1');
  expect(storeFactory.created).toBe(1);
});

test('native backoff grows across consecutive failures and recovers silently', async () => {
  transport.ready.mockRejectedValueOnce(failure).mockRejectedValueOnce(failure).mockResolvedValueOnce(capabilities);
  vi.useFakeTimers();
  try {
    mount();
    await vi.advanceTimersByTimeAsync(0);
    expect(screen.getByRole('status')).toBeTruthy();

    await vi.advanceTimersByTimeAsync(1000);
    expect(transport.ready).toHaveBeenCalledTimes(2);
    expect(screen.queryByRole('alert')).toBeNull();

    await vi.advanceTimersByTimeAsync(1999);
    expect(transport.ready).toHaveBeenCalledTimes(2);
    expect(screen.queryByRole('alert')).toBeNull();
    await vi.advanceTimersByTimeAsync(1);
    expect(transport.ready).toHaveBeenCalledTimes(3);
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
  } finally {
    vi.useRealTimers();
  }
});
