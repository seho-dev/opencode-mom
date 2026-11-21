import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { beforeEach, expect, test, vi } from 'vitest';
import type { CommandAdapter } from '$src/config/adapter.js';
import { type ConfigStore, createConfigStore } from '$src/config/store.svelte.js';
import { en } from '$src/i18n/dictionaries/en.js';
import { toast } from '$src/shell/toast.svelte.js';
import Harness from '$src/test-utils/harness.svelte';
import Settings from '../+page.svelte';

const native = vi.hoisted(() => ({ isTauri: vi.fn(() => true) }));

vi.mock('@tauri-apps/api/core', () => ({ isTauri: native.isTauri }));

beforeEach(() => native.isTauri.mockReturnValue(true));

async function findAlertContaining(text: string): Promise<HTMLElement> {
  const alerts = await screen.findAllByRole('alert');
  const match = alerts.find((item) => item.textContent?.includes(text));
  expect(match, `alert containing "${text}"`).toBeTruthy();
  return match as HTMLElement;
}

vi.mock('$src/shell/toast.svelte.js', () => ({ toast: vi.fn() }));

function mount(overrides: Record<string, unknown> = {}) {
  const config = {
    preferences: { locale: 'en', theme: 'dark' },
    getAutostart: vi.fn().mockResolvedValue(false),
    setAutostart: vi.fn().mockResolvedValue(true),
    getLidProtection: vi.fn().mockResolvedValue({ enabled: false, phase: 'disabled' }),
    getLoggingState: vi
      .fn()
      .mockResolvedValue({ enabled: false, recording: false, directory: '/logs', error: null, droppedRecords: 0 }),
    setLoggingEnabled: vi.fn(),
    setLidProtection: vi.fn().mockResolvedValue({ enabled: true, phase: 'idle' }),
    getAppInfo: vi.fn().mockResolvedValue({ version: '0.1.0', platform: 'other' }),
    getIslandState: vi.fn().mockResolvedValue({ supported: false }),
    checkForUpdates: vi.fn(),
    openProjectPage: vi.fn(),
    getMomHttpSettings: vi.fn().mockResolvedValue({ port: 18765, allowLan: false }),
    getMcpProxySettings: vi.fn().mockResolvedValue({
      enabled: false,
      idleTimeout: 300,
      maxUnits: 16,
      revision: 1,
    }),
    getMcpProxyState: vi.fn().mockResolvedValue({ actualState: 'stopped', boundAddr: null, securityErrors: [] }),
    setDefaultPlugin: vi.fn().mockImplementation(async (plugin) => {
      config.preferences = { ...config.preferences, defaultPlugin: plugin };
    }),
    ...overrides,
  } as unknown as { -readonly [K in keyof ConfigStore]: ConfigStore[K] };

  render(Settings, {}, { wrapper: Harness, wrapperProps: { config } });

  return config;
}

test('reads OS status before enabling interaction and updates only after readback; lid state is independent', async () => {
  let read: (value: boolean) => void = () => {};
  let save: (value: boolean) => void = () => {};
  const getAutostart = vi.fn().mockImplementationOnce(
    () =>
      new Promise<boolean>((done) => {
        read = done;
      }),
  );
  const setAutostart = vi.fn().mockImplementationOnce(
    () =>
      new Promise<boolean>((done) => {
        save = done;
      }),
  );
  const config = mount({ getAutostart, setAutostart });
  const autostart = screen.getByRole('checkbox', { name: 'Launch at login' }) as HTMLInputElement;
  const lid = screen.getByRole('checkbox', { name: 'Stay awake with lid closed' }) as HTMLInputElement;

  expect(autostart.disabled).toBe(true);
  expect(lid.disabled).toBe(true);
  expect(lid.checked).toBe(false);
  await waitFor(() => expect(getAutostart).toHaveBeenCalledOnce());
  expect(setAutostart).not.toHaveBeenCalled();
  read(false);
  await waitFor(() => expect(autostart.disabled).toBe(false));
  await fireEvent.click(autostart);
  expect(setAutostart).toHaveBeenCalledExactlyOnceWith(true);
  expect(autostart.checked).toBe(false);
  expect(autostart.disabled).toBe(true);
  save(true);
  await waitFor(() => expect(autostart.checked).toBe(true));
  expect(vi.mocked(toast)).toHaveBeenCalledWith({
    variant: 'success',
    description: 'Launch at login updated.',
  });
  expect(lid.checked).toBe(false);
  expect(lid.disabled).toBe(false);
  expect(config.getLidProtection).toHaveBeenCalledOnce();
  expect(config.setLidProtection).not.toHaveBeenCalled();
  expect(setAutostart).toHaveBeenCalledOnce();
});

test('failed save preserves confirmed OS status and allows retry without a startup enable call', async () => {
  const setAutostart = vi.fn().mockRejectedValueOnce(new Error('permission denied')).mockResolvedValueOnce(false);
  const config = mount({ getAutostart: vi.fn().mockResolvedValue(true), setAutostart });
  const autostart = screen.getByRole('checkbox', { name: 'Launch at login' }) as HTMLInputElement;

  await waitFor(() => expect(autostart.checked).toBe(true));
  expect(setAutostart).not.toHaveBeenCalled();
  await fireEvent.click(autostart);

  const alert = await findAlertContaining('permission denied');
  expect(alert.textContent).toContain('permission denied');
  expect(autostart.checked).toBe(true);
  expect(autostart.disabled).toBe(false);
  await fireEvent.click(autostart);
  await waitFor(() => expect(autostart.checked).toBe(false));
  expect(setAutostart).toHaveBeenNthCalledWith(2, false);
  expect(config.getAutostart).toHaveBeenCalledOnce();
});

test('native unavailable is an honest disabled error state with read retry', async () => {
  const getAutostart = vi
    .fn()
    .mockRejectedValueOnce(new Error('Desktop application required'))
    .mockResolvedValueOnce(false);
  const config = mount({ getAutostart });
  const alert = await findAlertContaining('Desktop application required');
  const autostart = screen.getByRole('checkbox', { name: 'Launch at login' }) as HTMLInputElement;

  expect(alert.textContent).toContain('Desktop application required');
  expect(autostart.disabled).toBe(true);
  expect(config.setAutostart).not.toHaveBeenCalled();
  await fireEvent.click(within(alert).getByRole('button', { name: 'Retry' }));
  await waitFor(() => expect(autostart.disabled).toBe(false));
  expect(getAutostart).toHaveBeenCalledTimes(2);
});

test('uses OS readback instead of requested value and refresh only reads status', async () => {
  const getAutostart = vi.fn().mockResolvedValueOnce(false).mockResolvedValueOnce(true);
  const setAutostart = vi.fn().mockResolvedValue(false);

  mount({ getAutostart, setAutostart });

  const autostart = screen.getByRole('checkbox', { name: 'Launch at login' }) as HTMLInputElement;

  await waitFor(() => expect(autostart.disabled).toBe(false));
  await fireEvent.click(autostart);
  await waitFor(() => expect(autostart.disabled).toBe(false));
  expect(setAutostart).toHaveBeenCalledExactlyOnceWith(true);
  expect(autostart.checked).toBe(false);
  await fireEvent.click(screen.getByRole('button', { name: 'Refresh' }));
  await waitFor(() => expect(autostart.checked).toBe(true));
  expect(getAutostart).toHaveBeenCalledTimes(2);
  expect(setAutostart).toHaveBeenCalledOnce();
});

test('unavailable autostart does not block the independent lid preference', async () => {
  const getAutostart = vi.fn().mockRejectedValue(new Error('Login unavailable'));
  const config = mount({ getAutostart });
  const lid = screen.getByRole('checkbox', { name: 'Stay awake with lid closed' }) as HTMLInputElement;

  await waitFor(() => expect(lid.disabled).toBe(false));
  await fireEvent.click(lid);
  await waitFor(() => expect(lid.checked).toBe(true));
  expect(config.setLidProtection).toHaveBeenCalledExactlyOnceWith(true);
  expect(screen.queryByRole('button', { name: 'Refresh status' })).toBeNull();
  expect(config.getLidProtection).toHaveBeenCalledOnce();
  expect(getAutostart).toHaveBeenCalledOnce();
  expect(config.setAutostart).not.toHaveBeenCalled();
});

test('mount and system refresh read local app details without checking updates', async () => {
  const config = mount();

  await screen.findByText('Installed version: 0.1.0');
  expect(config.getAppInfo).toHaveBeenCalled();
  expect(config.checkForUpdates).not.toHaveBeenCalled();
  await waitFor(() =>
    expect((screen.getByRole('button', { name: 'Refresh' }) as HTMLButtonElement).disabled).toBe(false),
  );
  await fireEvent.click(screen.getByRole('button', { name: 'Refresh' }));
  expect(config.checkForUpdates).not.toHaveBeenCalled();
});

test('failed default plugin persistence restores confirmed selection and allows retrying the same option', async () => {
  vi.mocked(toast).mockClear();

  const savePreferences = vi
    .fn()
    .mockRejectedValueOnce(new Error('disk is read-only'))
    .mockResolvedValueOnce(undefined);
  const config = createConfigStore(
    {
      savePreferences,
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

  render(Settings, {}, { wrapper: Harness, wrapperProps: { config } });

  const native = screen.getByRole('button', { name: 'Native' }) as HTMLButtonElement;
  const slim = screen.getByRole('button', { name: 'Slim' }) as HTMLButtonElement;

  expect(native.getAttribute('aria-pressed')).toBe('true');
  expect(slim.getAttribute('aria-pressed')).toBe('false');
  await fireEvent.click(native);
  expect(savePreferences).not.toHaveBeenCalled();

  await fireEvent.click(slim);
  await waitFor(() =>
    expect(vi.mocked(toast)).toHaveBeenCalledExactlyOnceWith({
      variant: 'error',
      description: 'disk is read-only',
    }),
  );
  expect(config.preferences.defaultPlugin).toBe('native');
  expect(native.getAttribute('aria-pressed')).toBe('true');
  expect(slim.getAttribute('aria-pressed')).toBe('false');
  expect(slim.disabled).toBe(false);
  expect(savePreferences).toHaveBeenCalledExactlyOnceWith({ theme: 'dark', locale: 'en', defaultPlugin: 'slim' });

  await fireEvent.click(slim);
  await waitFor(() => expect(savePreferences).toHaveBeenCalledTimes(2));
  expect(savePreferences).toHaveBeenNthCalledWith(2, { theme: 'dark', locale: 'en', defaultPlugin: 'slim' });
  expect(config.preferences.defaultPlugin).toBe('slim');
  expect(vi.mocked(toast)).toHaveBeenCalledTimes(2);
  expect(vi.mocked(toast)).toHaveBeenNthCalledWith(2, {
    variant: 'success',
    description: 'Default plugin preference updated.',
  });
  expect(slim.getAttribute('aria-pressed')).toBe('true');
  expect(native.getAttribute('aria-pressed')).toBe('false');
  await fireEvent.click(slim);
  expect(savePreferences).toHaveBeenCalledTimes(2);
});

test('browser disables native controls and performs no native reads or writes', async () => {
  native.isTauri.mockReturnValue(false);
  const config = mount();

  const autostart = screen.getByRole('checkbox', { name: 'Launch at login' }) as HTMLInputElement;
  const lid = screen.getByRole('checkbox', { name: 'Stay awake with lid closed' }) as HTMLInputElement;
  expect(autostart.disabled).toBe(true);
  expect(lid.disabled).toBe(true);
  await fireEvent.click(autostart);
  await fireEvent.click(lid);
  expect(config.getAutostart).not.toHaveBeenCalled();
  expect(config.setAutostart).not.toHaveBeenCalled();
  expect(config.getLidProtection).not.toHaveBeenCalled();
  expect(config.setLidProtection).not.toHaveBeenCalled();
  expect(screen.getAllByText(en['settings.nativeOnlyReason']).length).toBeGreaterThan(0);
});

test('an uncertain default-plugin save blocks all plugin controls without a manual read affordance in settings', async () => {
  vi.mocked(toast).mockClear();
  let failSave = true;
  const savePreferences = vi.fn().mockImplementation(async () => {
    if (failSave) {
      throw { code: 'configuration_failed', message: 'disk state unknown', outcome: { disposition: 'unknown' } };
    }
  });
  const config = createConfigStore(
    {
      savePreferences,
      readPreferences: async () => ({ theme: 'dark', locale: 'en', defaultPlugin: 'native' }),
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

  render(Settings, {}, { wrapper: Harness, wrapperProps: { config } });

  const native = screen.getByRole('button', { name: 'Native' }) as HTMLButtonElement;
  const slim = screen.getByRole('button', { name: 'Slim' }) as HTMLButtonElement;
  const omo = screen.getByRole('button', { name: 'OMO' }) as HTMLButtonElement;
  expect(native.disabled).toBe(false);
  expect(slim.disabled).toBe(false);

  await fireEvent.click(slim);
  await waitFor(() => expect(config.preferencesUncertain).toBe(true));
  expect(config.preferencesBlocked).toBe(true);
  expect(savePreferences).toHaveBeenCalledTimes(1);
  await waitFor(() => expect(native.disabled).toBe(true));
  expect(slim.disabled).toBe(true);
  expect(omo.disabled).toBe(true);

  await fireEvent.click(omo);
  await fireEvent.click(native);
  expect(savePreferences).toHaveBeenCalledTimes(1);

  failSave = false;
  await config.refreshPreferences();
  await waitFor(() => expect(savePreferences).toHaveBeenCalledTimes(1));
  // A fresh read does not itself clear uncertainty: only an acknowledged
  // mutation or a new owner may do that. Controls stay disabled.
  expect(config.preferencesUncertain).toBe(true);
  expect(config.preferencesBlocked).toBe(true);
  expect(native.disabled).toBe(true);
});

test('a pending default-plugin write disables every plugin control without marking preferences uncertain', async () => {
  vi.mocked(toast).mockClear();
  let finish: () => void = () => {};
  const savePreferences = vi.fn(
    () =>
      new Promise<void>((resolve) => {
        finish = resolve;
      }),
  );
  const config = createConfigStore(
    {
      savePreferences,
      readPreferences: async () => ({ theme: 'dark', locale: 'en', defaultPlugin: 'native' }),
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

  render(Settings, {}, { wrapper: Harness, wrapperProps: { config } });

  const native = screen.getByRole('button', { name: 'Native' }) as HTMLButtonElement;
  const slim = screen.getByRole('button', { name: 'Slim' }) as HTMLButtonElement;
  const omo = screen.getByRole('button', { name: 'OMO' }) as HTMLButtonElement;
  await fireEvent.click(slim);
  await waitFor(() => expect(savePreferences).toHaveBeenCalledTimes(1));
  await waitFor(() => expect(native.disabled).toBe(true));
  expect(slim.disabled).toBe(true);
  expect(omo.disabled).toBe(true);
  expect(config.preferencesUncertain).toBe(false);

  await fireEvent.click(omo);
  expect(savePreferences).toHaveBeenCalledTimes(1);
  finish();
  await waitFor(() => expect(native.disabled).toBe(false));
  expect(config.preferencesUncertain).toBe(false);
});
