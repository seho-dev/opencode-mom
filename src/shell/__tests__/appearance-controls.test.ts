import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { expect, test, vi } from 'vitest';
import type { CommandAdapter } from '$src/config/adapter.js';
import { type ConfigStore, createConfigStore } from '$src/config/store.svelte.js';
import { en } from '$src/i18n/dictionaries/en.js';
import { zh } from '$src/i18n/dictionaries/zh.js';
import Harness from '$src/test-utils/harness.svelte';
import type { CommandError } from '$src/types/app.js';
import AppearanceControls from '../AppearanceControls.svelte';

type Disposition = NonNullable<CommandError['outcome']>['disposition'];

function mount(overrides: Record<string, unknown> = {}) {
  const config = {
    preferences: { theme: 'dark', locale: 'zh' },
    loading: false,
    saving: false,
    splashLoading: false,
    switching: false,
    reloading: false,
    refreshAll: vi.fn().mockResolvedValue(undefined),
    setTheme: vi.fn(),
    setLocale: vi.fn(),
    preferencesBlocked: false,
    preferencesUncertain: false,
    preferencesCanResolve: false,
    refreshPreferences: vi.fn().mockResolvedValue(undefined),
    reloadOpencode: vi.fn().mockResolvedValue(undefined),
    ...overrides,
  } as unknown as ConfigStore;

  return { config, ...render(AppearanceControls, {}, { wrapper: Harness, wrapperProps: { config } }) };
}

function restartButton() {
  const group = screen.getByRole('group', { name: zh['appearance.group'] });

  return within(group).getAllByRole('button')[0] as HTMLButtonElement;
}

async function openConfirmation() {
  await fireEvent.click(restartButton());

  return await screen.findByRole('dialog', { name: zh['header.reloadTitle'] });
}

test('provides config and translated labels to a child', () => {
  const { config } = mount({ preferences: { theme: 'dark', locale: 'zh' } });

  expect(screen.getByRole('group', { name: '页眉控件' })).toBeTruthy();
  expect(screen.getByRole('button', { name: '主题：深色。切换到浅色。' })).toBeTruthy();
  expect(config.reloadOpencode).not.toHaveBeenCalled();
});

test('restart asks for confirmation and only reloads after the confirm button', async () => {
  const reloadOpencode = vi.fn().mockResolvedValue(undefined);
  const { config } = mount({ reloadOpencode });
  const restart = restartButton();

  expect(restart.getAttribute('aria-busy')).toBe('false');
  expect(reloadOpencode).not.toHaveBeenCalled();

  const dialog = await openConfirmation();

  expect(within(dialog).getByText(zh['header.reloadDescription'])).toBeTruthy();
  expect(reloadOpencode).not.toHaveBeenCalled();
  await fireEvent.click(within(dialog).getByRole('button', { name: zh['header.reloadOpencode'] }));
  await waitFor(() => expect(reloadOpencode).toHaveBeenCalledExactlyOnceWith());
  expect(config.reloadOpencode).toHaveBeenCalledOnce();
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
});

test('canceling the confirmation through its button or Escape leaves OpenCode untouched', async () => {
  const reloadOpencode = vi.fn().mockResolvedValue(undefined);
  mount({ reloadOpencode });

  let dialog = await openConfirmation();

  await fireEvent.click(within(dialog).getByRole('button', { name: zh['common.cancel'] }));
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
  expect(reloadOpencode).not.toHaveBeenCalled();

  dialog = await openConfirmation();
  await fireEvent.keyDown(dialog, { key: 'Escape' });
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
  expect(reloadOpencode).not.toHaveBeenCalled();
});

test('restart stays disabled and cannot confirm while any busy state is active', async () => {
  for (const busy of ['reloading', 'switching', 'loading', 'saving', 'splashLoading'] as const) {
    const reloadOpencode = vi.fn().mockResolvedValue(undefined);
    const view = mount({ [busy]: true, reloadOpencode });
    const restart = restartButton();

    expect(restart.disabled).toBe(true);
    await fireEvent.click(restart);
    expect(reloadOpencode).not.toHaveBeenCalled();
    expect(screen.queryByRole('dialog')).toBeNull();
    view.unmount();
  }
});

async function confirmReload(dialog: HTMLElement, reloadOpencode: ReturnType<typeof vi.fn>) {
  await fireEvent.click(within(dialog).getByRole('button', { name: zh['header.reloadOpencode'] }));
  await waitFor(() => expect(reloadOpencode).toHaveBeenCalledOnce());
}

test('an uncertain/partial/applied reload blocks further submit until the dialog is closed and reopened', async () => {
  for (const disposition of ['unknown', 'partial', 'applied'] as Disposition[]) {
    let failure: { code: string; message: string; outcome: { disposition: Disposition } } | null = null;
    const reloadOpencode = vi.fn().mockImplementation(() => {
      throw failure;
    });
    const config = {
      preferences: { theme: 'dark', locale: 'zh' },
      loading: false,
      saving: false,
      splashLoading: false,
      switching: false,
      reloading: false,
      refreshAll: vi.fn().mockResolvedValue(undefined),
      setTheme: vi.fn(),
      setLocale: vi.fn(),
      reloadOpencode,
      get error() {
        return failure;
      },
    } as unknown as ConfigStore;
    const view = render(AppearanceControls, {}, { wrapper: Harness, wrapperProps: { config } });

    failure = {
      code: 'configuration_failed',
      message: 'Outcome',
      outcome: { disposition },
    };
    const dialog = await openConfirmation();
    await confirmReload(dialog, reloadOpencode);

    const alert = within(dialog).getByRole('alert');
    expect(alert.textContent).toContain(zh['header.reloadInspectBeforeRetry']);
    const confirm = within(dialog).getByRole('button', { name: zh['header.reloadOpencode'] });
    expect(confirm.hasAttribute('disabled')).toBe(true);
    confirm.dispatchEvent(new MouseEvent('click', { bubbles: true }));
    expect(reloadOpencode).toHaveBeenCalledOnce();

    view.unmount();
    expect(reloadOpencode).toHaveBeenCalledOnce();
  }
});

test('reopening the reload dialog clears the block and permits a fresh explicit submit', async () => {
  let failure: { code: string; message: string; outcome: { disposition: Disposition } } | null = null;
  const reloadOpencode = vi.fn().mockImplementation(() => {
    throw failure;
  });
  const config = {
    preferences: { theme: 'dark', locale: 'zh' },
    loading: false,
    saving: false,
    splashLoading: false,
    switching: false,
    reloading: false,
    refreshAll: vi.fn().mockResolvedValue(undefined),
    setTheme: vi.fn(),
    setLocale: vi.fn(),
    reloadOpencode,
    get error() {
      return failure;
    },
  } as unknown as ConfigStore;
  render(AppearanceControls, {}, { wrapper: Harness, wrapperProps: { config } });

  failure = { code: 'configuration_failed', message: 'Unknown', outcome: { disposition: 'unknown' } };
  let dialog = await openConfirmation();
  await confirmReload(dialog, reloadOpencode);
  await waitFor(() =>
    expect(within(dialog).getByRole('button', { name: zh['header.reloadOpencode'] }).hasAttribute('disabled')).toBe(
      true,
    ),
  );

  await fireEvent.click(within(dialog).getByRole('button', { name: zh['common.cancel'] }));
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());

  failure = null;
  reloadOpencode.mockResolvedValue(undefined);
  dialog = await openConfirmation();
  expect(screen.queryByRole('alert')).toBeNull();
  const confirm = within(dialog).getByRole('button', { name: zh['header.reloadOpencode'] });
  expect(confirm.hasAttribute('disabled')).toBe(false);
  await fireEvent.click(confirm);
  await waitFor(() => expect(reloadOpencode).toHaveBeenCalledTimes(2));
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
});

test('a not_dispatched reload remains manually retryable in the same dialog', async () => {
  const reloadOpencode = vi
    .fn()
    .mockRejectedValueOnce({
      code: 'validation_failed',
      message: 'Not dispatched',
      outcome: { disposition: 'not_dispatched' },
    })
    .mockResolvedValue(undefined);
  mount({ reloadOpencode, error: null });

  const dialog = await openConfirmation();
  await confirmReload(dialog, reloadOpencode);
  expect(screen.queryByRole('alert')).toBeNull();
  const confirm = within(dialog).getByRole('button', { name: zh['header.reloadOpencode'] });
  expect(confirm.hasAttribute('disabled')).toBe(false);
  await fireEvent.click(confirm);
  await waitFor(() => expect(reloadOpencode).toHaveBeenCalledTimes(2));
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
});

test('confirming twice while the restart is pending reloads only once', async () => {
  let finish: () => void = () => {};
  const reloadOpencode = vi.fn(
    () =>
      new Promise<void>((resolve) => {
        finish = resolve;
      }),
  );
  mount({ reloadOpencode });

  const dialog = await openConfirmation();
  const confirm = within(dialog).getByRole('button', { name: zh['header.reloadOpencode'] });

  confirm.dispatchEvent(new MouseEvent('click', { bubbles: true }));
  confirm.dispatchEvent(new MouseEvent('click', { bubbles: true }));
  await waitFor(() => expect(reloadOpencode).toHaveBeenCalledOnce());
  expect(within(dialog).getByRole('status').textContent).toBe(zh['header.reloading']);
  await fireEvent.keyDown(dialog, { key: 'Escape' });
  expect(screen.getByRole('dialog', { name: zh['header.reloadTitle'] })).toBeTruthy();
  finish();
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
  expect(reloadOpencode).toHaveBeenCalledOnce();
});

test('uncertain preferences disable theme and language, offer read-saved, and stay disabled on read failure', async () => {
  const refreshPreferences = vi.fn().mockRejectedValueOnce(new Error('read failed')).mockResolvedValue(undefined);
  const setTheme = vi.fn();
  const setLocale = vi.fn();
  const { config } = mount({
    preferencesBlocked: true,
    preferencesUncertain: true,
    refreshPreferences,
    setTheme,
    setLocale,
  });

  const theme = screen.getByRole('button', { name: zh['appearance.switchToLight'] }) as HTMLButtonElement;
  const english = screen.getByRole('button', { name: zh['appearance.switchToEnglish'] }) as HTMLButtonElement;
  const chinese = screen.getByRole('button', { name: zh['appearance.switchToChinese'] }) as HTMLButtonElement;
  expect(theme.disabled).toBe(true);
  expect(english.disabled).toBe(true);
  expect(chinese.disabled).toBe(true);
  await fireEvent.click(theme);
  expect(setTheme).not.toHaveBeenCalled();
  expect(setLocale).not.toHaveBeenCalled();

  const read = screen.getByRole('button', { name: zh['feedback.refreshPreferencesInspect'] }) as HTMLButtonElement;
  expect(read.hasAttribute('aria-busy')).toBe(true);
  await fireEvent.click(read);
  await waitFor(() => expect(refreshPreferences).toHaveBeenCalledOnce());
  expect(screen.getByRole('alert').textContent).toBe(zh['feedback.preferencesReadFailed']);
  expect(theme.disabled).toBe(true);
  expect(english.disabled).toBe(true);

  await fireEvent.click(read);
  await waitFor(() => expect(refreshPreferences).toHaveBeenCalledTimes(2));
  await waitFor(() => expect(screen.queryByRole('alert')).toBeNull());
  expect(config.preferencesUncertain).toBe(true);
});

test('a pending preference write disables controls without showing the uncertain read-saved affordance', async () => {
  const setTheme = vi.fn();
  const { config } = mount({ preferencesBlocked: true, preferencesUncertain: false, setTheme });

  const theme = screen.getByRole('button', { name: zh['appearance.switchToLight'] }) as HTMLButtonElement;
  expect(theme.disabled).toBe(true);
  await fireEvent.click(theme);
  expect(setTheme).not.toHaveBeenCalled();
  expect(screen.queryByRole('button', { name: zh['feedback.refreshPreferences'] })).toBeNull();
  expect(screen.queryByRole('alert')).toBeNull();
  expect(config.preferencesUncertain).toBe(false);
});

test('the permanent readback control works without a toast: failure stays retryable and success unlocks', async () => {
  // No Toaster is mounted, so any toast has no bearing on recovery. An
  // `applied` failure marks preferences uncertain and allows a later read to
  // resolve it; only this persistent affordance can perform that read.
  const savePreferences = vi.fn().mockRejectedValueOnce({
    code: 'configuration_failed',
    message: 'follow-up failed',
    outcome: { disposition: 'applied' },
  });
  const readPreferences = vi
    .fn()
    .mockRejectedValueOnce(new Error('read failed'))
    .mockResolvedValue({ theme: 'dark', locale: 'zh', defaultPlugin: 'native' });
  const config = createConfigStore(
    {
      savePreferences,
      readPreferences,
      getAutostart: async () => false,
      getLidProtection: async () => ({ enabled: false, phase: 'disabled' }),
      getLoggingState: async () => ({
        enabled: false,
        recording: false,
        directory: '/logs',
        error: null,
        droppedRecords: 0,
      }),
      getAppInfo: async () => ({ version: '0.1.0', platform: 'other' }),
      getMomHttpSettings: async () => ({ port: 18765, allowLan: false }),
      getMcpProxySettings: async () => ({ enabled: false, idleTimeout: 300, maxUnits: 16, revision: 1 }),
      getMcpProxyState: async () => ({ actualState: 'stopped', boundAddr: null, securityErrors: [] }),
    } as unknown as CommandAdapter,
    false,
    false,
  );

  await config.setTheme('light');
  await waitFor(() => expect(config.preferencesUncertain).toBe(true));
  expect(config.preferencesBlocked).toBe(true);

  render(AppearanceControls, {}, { wrapper: Harness, wrapperProps: { config: config as unknown as ConfigStore } });

  // The control exists on its own, independent of any toast, and remains
  // available after the error toast's lifetime.
  const buttons = () => within(screen.getAllByRole('group')[0] as HTMLElement).getAllByRole('button');
  const readback = () => buttons()[4] as HTMLButtonElement;
  const theme = () => buttons()[1] as HTMLButtonElement;
  expect(readback()).toBeTruthy();
  expect(theme().disabled).toBe(true);

  await fireEvent.click(readback());
  await waitFor(() => expect(readPreferences).toHaveBeenCalledTimes(1));
  await waitFor(() => expect(screen.getByRole('alert')).toBeTruthy());
  expect(config.preferencesBlocked).toBe(true);
  expect(theme().disabled).toBe(true);
  expect(readback()).toBeTruthy();

  await fireEvent.click(readback());
  await waitFor(() => expect(readPreferences).toHaveBeenCalledTimes(2));
  await waitFor(() => expect(config.preferencesUncertain).toBe(false));
  expect(config.preferencesBlocked).toBe(false);
  expect(screen.queryByRole('alert')).toBeNull();
  expect(buttons().length).toBe(4);
  expect(theme().disabled).toBe(false);

  await fireEvent.click(theme());
  await waitFor(() => expect(savePreferences).toHaveBeenCalledTimes(2));
});

test('an uncertain or partial preference change stays locked after a successful readback', async () => {
  // A read only observes saved state; it cannot prove a lost write finished.
  // Only an `applied` outcome permits resolution — unknown/partial never do.
  for (const disposition of ['unknown', 'partial'] as const) {
    const savePreferences = vi.fn().mockRejectedValueOnce({
      code: 'configuration_failed',
      message: 'write outcome unknown',
      outcome: { disposition },
    });
    const readPreferences = vi.fn().mockResolvedValue({ theme: 'dark', locale: 'en', defaultPlugin: 'native' });
    const config = createConfigStore(
      {
        savePreferences,
        readPreferences,
        getAutostart: async () => false,
        getLidProtection: async () => ({ enabled: false, phase: 'disabled' }),
        getLoggingState: async () => ({
          enabled: false,
          recording: false,
          directory: '/logs',
          error: null,
          droppedRecords: 0,
        }),
        getAppInfo: async () => ({ version: '0.1.0', platform: 'other' }),
        getMomHttpSettings: async () => ({ port: 18765, allowLan: false }),
        getMcpProxySettings: async () => ({ enabled: false, idleTimeout: 300, maxUnits: 16, revision: 1 }),
        getMcpProxyState: async () => ({ actualState: 'stopped', boundAddr: null, securityErrors: [] }),
      } as unknown as CommandAdapter,
      false,
      false,
    );

    await config.setTheme('light');
    await waitFor(() => expect(config.preferencesUncertain).toBe(true));

    const view = render(
      AppearanceControls,
      {},
      { wrapper: Harness, wrapperProps: { config: config as unknown as ConfigStore } },
    );
    const buttons = () =>
      within(view.container.querySelectorAll('[role="group"]')[0] as HTMLElement).getAllByRole('button');
    const readback = () => buttons()[4] as HTMLButtonElement;
    const theme = () => buttons()[1] as HTMLButtonElement;
    expect(readback()).toBeTruthy();
    expect(theme().disabled).toBe(true);

    // The persistent hint tells the user to restart the owner; it does not
    // claim a successful read proves the final state.
    const hint = screen.getByRole('status');
    expect(hint.textContent).toContain(en['feedback.preferencesUncertainHint']);

    await fireEvent.click(readback());
    await waitFor(() => expect(readPreferences).toHaveBeenCalledTimes(1));
    expect(config.preferencesUncertain).toBe(true);
    expect(config.preferencesBlocked).toBe(true);
    expect(theme().disabled).toBe(true);
    expect(readback()).toBeTruthy();
    expect(screen.queryByRole('alert')).toBeNull();

    view.unmount();
  }
});

test('the persistent readback hint is localized in both English and Chinese', async () => {
  // The long-lived entry carries an owner-restart hint; verify both locales
  // show it without claiming a successful read proves the final state.
  for (const [locale, hint] of [
    ['en', en['feedback.preferencesUncertainHint']],
    ['zh', zh['feedback.preferencesUncertainHint']],
  ] as const) {
    const view = mount({
      preferences: { theme: 'dark', locale },
      preferencesUncertain: true,
      preferencesBlocked: true,
    });
    expect(screen.getByRole('status').textContent).toContain(hint);
    expect(hint).toContain(locale === 'en' ? 'restart' : '重新启动');
    view.unmount();
  }
});

test('the readback button uses inspect-only copy for unknown/partial and unlock copy for applied', () => {
  // R-016: make the button label explicit about what the read can and cannot do.
  for (const [canResolve, expectedKey] of [
    [false, 'feedback.refreshPreferencesInspect'],
    [true, 'feedback.refreshPreferences'],
  ] as const) {
    const view = mount({
      preferences: { theme: 'dark', locale: 'zh' },
      preferencesUncertain: true,
      preferencesBlocked: true,
      preferencesCanResolve: canResolve,
    });
    expect(screen.getByRole('button', { name: zh[expectedKey] })).toBeTruthy();
    view.unmount();
  }
});
