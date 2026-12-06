import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { tick } from 'svelte';
import { expect, test, vi } from 'vitest';
import type { CommandAdapter } from '$src/config/adapter.js';
import { type ConfigStore, createConfigStore } from '$src/config/store.svelte.js';
import type { BrowserCapabilities } from '$src/config/transport.js';
import { en } from '$src/i18n/dictionaries/en.js';
import Harness from '$src/test-utils/harness.svelte';
import type { IslandState } from '$src/types/island.js';
import MiniIsland from '../MiniIsland.svelte';

const initial: IslandState = {
  supported: true,
  enabled: false,
  connection: 'disabled',
  connectionGeneration: 0,
  completionSequence: 0,
  sessions: [],
  permissions: [],
  questions: [],
  preferences: { theme: 'dark', locale: 'en' },
  notchWidth: 180,
  topInset: 32,
};

function mount(overrides: Record<string, unknown> = {}, active = true, capabilities?: BrowserCapabilities) {
  const config = {
    preferences: { theme: 'dark', locale: 'en' },
    getAppInfo: vi.fn().mockResolvedValue({ version: '2.0.0', platform: 'macos' }),
    getIslandState: vi.fn().mockResolvedValue(initial),
    setIslandEnabled: vi.fn().mockResolvedValue({ ...initial, enabled: true, connection: 'connecting' }),
    ...overrides,
  };
  const view = render(
    MiniIsland,
    { active },
    {
      wrapper: Harness,
      wrapperProps: { config: config as unknown as ConfigStore, capabilities: capabilities ?? { island: true } },
    },
  );

  return { ...view, config };
}

function mountTarget(overrides: Record<string, unknown> = {}) {
  const adapter = {
    getAppInfo: vi.fn().mockResolvedValue({ version: '2.0.0', platform: 'macos' }),
    getIslandState: vi.fn().mockResolvedValue(initial),
    setIslandEnabled: vi.fn().mockResolvedValue(initial),
    refreshIsland: vi.fn(),
    setOpenCodeServiceTarget: vi.fn().mockResolvedValue({ connected: false }),
    ...overrides,
  };
  const config = createConfigStore(adapter as unknown as CommandAdapter, false, false);
  const view = render(
    MiniIsland,
    {},
    {
      wrapper: Harness,
      wrapperProps: { config, capabilities: { island: true } },
    },
  );

  return { ...view, config, adapter };
}

test('inactive mount defers native reads; a late result after going inactive is ignored until re-entry', async () => {
  let finishState!: (value: IslandState) => void;
  const getIslandState = vi.fn().mockReturnValue(
    new Promise<IslandState>((resolve) => {
      finishState = resolve;
    }),
  );
  const view = mount({ getIslandState }, false);

  await tick();
  expect(getIslandState).not.toHaveBeenCalled();
  expect(view.config.getAppInfo).not.toHaveBeenCalled();
  await view.rerender({ active: true });
  expect(getIslandState).toHaveBeenCalledOnce();
  await view.rerender({ active: false });
  finishState({ ...initial, enabled: true });
  await tick();
  await view.rerender({ active: true });

  // Re-entry reads again; the response resolved while inactive is not applied.
  await waitFor(() => expect(getIslandState).toHaveBeenCalledTimes(2));
  await waitFor(() => expect((screen.getByRole('checkbox') as HTMLInputElement).disabled).toBe(false));
  expect(view.config.setIslandEnabled).not.toHaveBeenCalled();
});

test('a read failure retries only on re-entry, and teardown prevents late readback', async () => {
  const getIslandState = vi.fn().mockRejectedValueOnce(new Error('Read failed')).mockResolvedValueOnce(initial);
  const view = mount({ getIslandState });

  await tick();
  await tick();
  expect(getIslandState).toHaveBeenCalledOnce();
  expect((await screen.findByRole('alert')).textContent).toContain('Read failed');
  await view.rerender({ active: false });
  await view.rerender({ active: true });
  await waitFor(() => expect(getIslandState).toHaveBeenCalledTimes(2));
  view.unmount();

  let finish!: (value: IslandState) => void;
  const pending = mount({
    getIslandState: vi.fn().mockReturnValue(
      new Promise<IslandState>((resolve) => {
        finish = resolve;
      }),
    ),
  });

  pending.unmount();
  finish({ ...initial, enabled: true });
  await tick();
  expect(pending.config.setIslandEnabled).not.toHaveBeenCalled();
});

test('macOS switch reads independently, defaults off, guards pending and uses native readback immediately', async () => {
  let finish!: (value: IslandState) => void;
  const setIslandEnabled = vi.fn().mockImplementationOnce(
    () =>
      new Promise<IslandState>((resolve) => {
        finish = resolve;
      }),
  );
  const view = mount({ setIslandEnabled });
  const control = (await screen.findByRole('checkbox', { name: 'OpenCode mini island' })) as HTMLInputElement;

  await waitFor(() => expect(control.checked).toBe(false));
  await waitFor(() => expect(control.hasAttribute('disabled')).toBe(false));
  const hint = screen.getByText(/Shows local OpenCode V2 sessions/).textContent;
  expect(hint).toContain('Off by default.');
  expect(hint).toContain('enabling may start Shared Service');
  await fireEvent.click(control);
  await fireEvent.click(control);
  expect(setIslandEnabled).toHaveBeenCalledExactlyOnceWith(true);
  expect(control.hasAttribute('disabled')).toBe(true);
  finish({ ...initial, enabled: false });
  await waitFor(() => expect(control.hasAttribute('disabled')).toBe(false));
  expect(control.checked).toBe(false);
  expect(view.config.getIslandState).toHaveBeenCalledOnce();
});

test.each(['windows', 'linux', 'other'])(
  'capability true on %s shows a disabled switch with platform-unavailable hint',
  async (platform) => {
    const view = mount({ getAppInfo: vi.fn().mockResolvedValue({ version: '2.0.0', platform }) });

    const control = (await screen.findByRole('checkbox')) as HTMLInputElement;
    await waitFor(() => expect(control.disabled).toBe(true));
    expect(screen.getByText(en['island.desktopOnly'])).toBeTruthy();
    // Capability is true, so the native readback runs; the platform hint comes
    // from getAppInfo, not from a failed capability check.
    expect(view.config.getIslandState).toHaveBeenCalledOnce();
  },
);

test('capability false shows unsupported with no native reads or writes', async () => {
  const browser = mount({}, true, { island: false });

  const control = (await screen.findByRole('checkbox')) as HTMLInputElement;
  expect(control.disabled).toBe(true);
  expect(control.checked).toBe(false);
  expect(screen.getByText(en['settings.islandOwnerUnsupported'])).toBeTruthy();
  await fireEvent.click(control);
  expect(browser.config.getAppInfo).not.toHaveBeenCalled();
  expect(browser.config.getIslandState).not.toHaveBeenCalled();
  expect(browser.config.setIslandEnabled).not.toHaveBeenCalled();
  browser.unmount();

  const unsupported = mount({ getIslandState: vi.fn().mockResolvedValue({ ...initial, supported: false }) });

  await waitFor(() => expect(unsupported.config.getIslandState).toHaveBeenCalledOnce());
  await waitFor(() => expect(screen.getByText(en['island.desktopOnly'])).toBeTruthy());
  const nativeControl = screen.getByRole('checkbox') as HTMLInputElement;
  expect(nativeControl.disabled).toBe(true);
});

test('disabling only writes the Island setting, never replies to pending requests or interrupts work', async () => {
  const islandReplyPermission = vi.fn();
  const islandReplyQuestion = vi.fn();
  const islandCancelQuestion = vi.fn();
  const islandInterrupt = vi.fn();
  const setIslandEnabled = vi.fn().mockResolvedValue(initial);
  const view = mount({
    getIslandState: vi.fn().mockResolvedValue({ ...initial, enabled: true, connection: 'connected' }),
    setIslandEnabled,
    islandReplyPermission,
    islandReplyQuestion,
    islandCancelQuestion,
    islandInterrupt,
  });
  const control = (await screen.findByRole('checkbox', { name: 'OpenCode mini island' })) as HTMLInputElement;

  await waitFor(() => expect(control.checked).toBe(true));
  await fireEvent.click(control);
  expect(setIslandEnabled).toHaveBeenCalledExactlyOnceWith(false);
  await waitFor(() => expect(control.disabled).toBe(false));
  expect(control.checked).toBe(false);
  view.unmount();

  for (const operation of [islandReplyPermission, islandReplyQuestion, islandCancelQuestion, islandInterrupt])
    expect(operation).not.toHaveBeenCalled();
});

test('read/save errors preserve confirmed state and retry only reads; teardown guards late result', async () => {
  const getIslandState = vi.fn().mockRejectedValueOnce(new Error('Read failed')).mockResolvedValueOnce(initial);
  const setIslandEnabled = vi.fn().mockRejectedValueOnce(new Error('Write failed'));
  const view = mount({ getIslandState, setIslandEnabled });

  expect((await screen.findByRole('alert')).textContent).toContain('Read failed');
  expect(screen.getByRole('checkbox').hasAttribute('disabled')).toBe(true);
  await fireEvent.click(screen.getByRole('button', { name: 'Refresh status' }));
  await waitFor(() => expect(screen.getByRole('checkbox').hasAttribute('disabled')).toBe(false));
  await fireEvent.click(screen.getByRole('checkbox'));
  expect((await screen.findByRole('alert')).textContent).toContain('Write failed');
  expect((screen.getByRole('checkbox') as HTMLInputElement).checked).toBe(false);
  expect(setIslandEnabled).toHaveBeenCalledOnce();
  view.unmount();

  let finish!: (value: IslandState) => void;
  const pending = mount({
    getIslandState: vi.fn().mockImplementation(
      () =>
        new Promise<IslandState>((resolve) => {
          finish = resolve;
        }),
    ),
  });

  await waitFor(() => expect(pending.config.getIslandState).toHaveBeenCalledOnce());
  pending.unmount();
  mount();
  finish({ ...initial, enabled: true });
  await waitFor(() => expect(screen.getByRole('checkbox').hasAttribute('disabled')).toBe(false));
  expect((screen.getByRole('checkbox') as HTMLInputElement).checked).toBe(false);
});

test.each([false, true])(
  'successful target saves reread without changing Island enabled=%s; failed saves do nothing',
  async (enabled) => {
    const value = { ...initial, enabled, connection: enabled ? ('connected' as const) : ('disabled' as const) };
    const view = mountTarget({ getIslandState: vi.fn().mockResolvedValue(value) });
    const control = (await screen.findByRole('checkbox')) as HTMLInputElement;

    await waitFor(() => expect(control.disabled).toBe(false));
    expect(control.checked).toBe(enabled);
    await view.config.setOpenCodeServiceTarget('http://127.0.0.1:5096');
    await waitFor(() => expect(view.adapter.getIslandState).toHaveBeenCalledTimes(2));
    expect(screen.getByRole('checkbox')).toBe(control);
    expect(control.checked).toBe(enabled);
    view.adapter.setOpenCodeServiceTarget.mockRejectedValueOnce(new Error('Save failed'));
    await expect(view.config.setOpenCodeServiceTarget(null)).rejects.toThrow('Save failed');
    await tick();
    expect(view.config.serviceTargetVersion).toBe(1);
    expect(view.adapter.getIslandState).toHaveBeenCalledTimes(2);
    expect(view.adapter.setIslandEnabled).not.toHaveBeenCalled();
    expect(view.adapter.refreshIsland).not.toHaveBeenCalled();
  },
);

test('target changes during loading reject old readback and coalesce one latest read', async () => {
  let finish!: (value: IslandState) => void;
  let finishLatest!: (value: IslandState) => void;
  const getIslandState = vi
    .fn()
    .mockImplementationOnce(
      () =>
        new Promise<IslandState>((resolve) => {
          finish = resolve;
        }),
    )
    .mockImplementationOnce(
      () =>
        new Promise<IslandState>((resolve) => {
          finishLatest = resolve;
        }),
    );
  const view = mountTarget({ getIslandState });

  await waitFor(() => expect(getIslandState).toHaveBeenCalledOnce());
  await view.config.setOpenCodeServiceTarget('http://127.0.0.1:5096');
  await tick();
  await view.config.setOpenCodeServiceTarget(null);
  await tick();
  expect(getIslandState).toHaveBeenCalledOnce();
  finish({ ...initial, enabled: true, error: 'Old target' });
  await waitFor(() => expect(getIslandState).toHaveBeenCalledTimes(2));

  const control = screen.getByRole('checkbox') as HTMLInputElement;

  expect(control.checked).toBe(false);
  expect(screen.queryByText(/Old target/)).toBeNull();
  finishLatest(initial);
  await waitFor(() => expect(control.disabled).toBe(false));
  expect(control.checked).toBe(false);
  expect(view.adapter.setIslandEnabled).not.toHaveBeenCalled();
  expect(view.adapter.refreshIsland).not.toHaveBeenCalled();
});

test('target change during a preference save defers readback, ignores the old save result and never retries the write', async () => {
  let finish!: (value: IslandState) => void;
  const setIslandEnabled = vi.fn().mockImplementationOnce(
    () =>
      new Promise<IslandState>((resolve) => {
        finish = resolve;
      }),
  );
  const view = mountTarget({ setIslandEnabled });
  const control = (await screen.findByRole('checkbox')) as HTMLInputElement;

  await waitFor(() => expect(control.disabled).toBe(false));
  await fireEvent.click(control);
  await view.config.setOpenCodeServiceTarget(null);
  await tick();
  expect(view.adapter.getIslandState).toHaveBeenCalledOnce();
  finish({ ...initial, enabled: true, error: 'Old save result' });
  await waitFor(() => expect(view.adapter.getIslandState).toHaveBeenCalledTimes(2));
  await waitFor(() => expect(control.disabled).toBe(false));
  expect(control.checked).toBe(false);
  expect(screen.queryByText(/Old save result/)).toBeNull();
  expect(setIslandEnabled).toHaveBeenCalledExactlyOnceWith(true);
  expect(view.adapter.refreshIsland).not.toHaveBeenCalled();
});

test('capability true with a read failure shows the read error, never unsupported', async () => {
  const view = mount({
    getIslandState: vi.fn().mockRejectedValue(new Error('Read failed')),
    getAppInfo: vi.fn().mockResolvedValue({ version: '2.0.0', platform: 'macos' }),
  });

  expect((await screen.findByRole('alert')).textContent).toContain('Read failed');
  expect(screen.queryByText(en['settings.islandOwnerUnsupported'])).toBeNull();
  expect(screen.queryByText(en['island.desktopOnly'])).toBeNull();
  expect((screen.getByRole('checkbox') as HTMLInputElement).disabled).toBe(true);
  expect(view.config.getIslandState).toHaveBeenCalled();
});

test('missing capability context fails closed: unsupported, no native reads or writes', async () => {
  const config = {
    preferences: { theme: 'dark', locale: 'en' },
    getAppInfo: vi.fn().mockResolvedValue({ version: '2.0.0', platform: 'macos' }),
    getIslandState: vi.fn().mockResolvedValue(initial),
    setIslandEnabled: vi.fn().mockResolvedValue(initial),
  };
  const view = render(
    MiniIsland,
    {},
    {
      wrapper: Harness,
      wrapperProps: { config: config as unknown as ConfigStore },
    },
  );

  const control = (await screen.findByRole('checkbox')) as HTMLInputElement;
  expect(control.disabled).toBe(true);
  expect(screen.getByText(en['settings.islandOwnerUnsupported'])).toBeTruthy();
  await tick();
  expect(config.getIslandState).not.toHaveBeenCalled();
  expect(config.getAppInfo).not.toHaveBeenCalled();
  expect(config.setIslandEnabled).not.toHaveBeenCalled();
  view.unmount();
});
