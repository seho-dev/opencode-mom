import { listen } from '@tauri-apps/api/event';
import { render, waitFor } from '@testing-library/svelte';
import { createRawSnippet } from 'svelte';
import { beforeEach, expect, test, vi } from 'vitest';
import { goto } from '$app/navigation';
import { page } from '$app/state';
import type { ConfigStore } from '$src/config/store.svelte.js';
import ReadyConsole from '../ReadyConsole.svelte';

type Handler = (event: { payload: unknown }) => void;

const native = vi.hoisted(() => ({
  isTauri: vi.fn(() => true),
  listen: vi.fn(),
  listeners: new Map<string, Handler>(),
  unlisten: vi.fn(),
}));

vi.mock('@tauri-apps/api/core', () => ({ isTauri: native.isTauri }));
vi.mock('@tauri-apps/api/event', () => ({ listen: native.listen }));
vi.mock('$app/navigation', () => ({ goto: vi.fn().mockResolvedValue(undefined) }));
vi.mock('$app/state', () => ({ page: { url: new URL('http://localhost/tray') } }));
vi.mock('../AppShell.svelte', () => ({ default: () => {} }));
vi.mock('../SplashScreen.svelte', () => ({ default: () => {} }));

const store = () =>
  ({
    preferences: { locale: 'en' },
    splashLoading: false,
    reloadKeepingDraft: vi.fn().mockResolvedValue(undefined),
  }) as unknown as ConfigStore;

const capabilities = { read: true } as never;
const child = createRawSnippet(() => ({ render: () => '<span>child</span>' }));

beforeEach(() => {
  vi.restoreAllMocks();
  vi.mocked(goto).mockClear();
  native.isTauri.mockReturnValue(true);
  native.listen.mockReset();
  native.listeners.clear();
  native.unlisten.mockClear();
  page.url.href = 'http://localhost/tray';
  native.listen.mockImplementation(async (name: string, handler: Handler) => {
    native.listeners.set(name, handler);
    return () => {
      native.unlisten(name);
      native.listeners.delete(name);
    };
  });
});

test('main registers tray navigation and config listeners, not preference updates', async () => {
  page.url.href = 'http://localhost/';
  const config = store();
  const view = render(ReadyConsole, { children: child, store: config, capabilities });

  await waitFor(() => expect(native.listeners.size).toBe(2));
  expect(listen).toHaveBeenCalledWith('tray:navigate', expect.any(Function), { target: 'main' });
  expect(listen).toHaveBeenCalledWith('tray:config-changed', expect.any(Function), { target: 'main' });
  expect(native.listeners.has('app:preferences-changed')).toBe(false);

  native.listeners.get('tray:navigate')?.({ payload: '/settings' });
  await waitFor(() => expect(goto).toHaveBeenCalledExactlyOnceWith('/settings'));
  native.listeners.get('tray:config-changed')?.({ payload: null });
  await waitFor(() => expect(config.reloadKeepingDraft).toHaveBeenCalledOnce());

  view.unmount();
  expect(native.unlisten.mock.calls.map(([name]) => name).sort()).toEqual(['tray:config-changed', 'tray:navigate']);
});

test('tray registers only the preference listener and reloads on change', async () => {
  const config = store();
  const view = render(ReadyConsole, { children: child, store: config, capabilities });

  await waitFor(() => expect(listen).toHaveBeenCalledTimes(1));
  expect(listen).toHaveBeenCalledExactlyOnceWith('app:preferences-changed', expect.any(Function), { target: 'tray' });
  await waitFor(() => expect(config.reloadKeepingDraft).toHaveBeenCalledOnce());

  vi.mocked(config.reloadKeepingDraft).mockClear();
  native.listeners.get('app:preferences-changed')?.({ payload: null });
  await waitFor(() => expect(config.reloadKeepingDraft).toHaveBeenCalledOnce());

  view.unmount();
  expect(native.unlisten).toHaveBeenCalledExactlyOnceWith('app:preferences-changed');
});
