import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { tick } from 'svelte';
import { beforeEach, expect, test, vi } from 'vitest';
import type { ConfigStore } from '$src/config/store.svelte.js';
import { en } from '$src/i18n/dictionaries/en.js';
import { zh } from '$src/i18n/dictionaries/zh.js';
import Harness from '$src/test-utils/harness.svelte';
import AppHeader from '../AppHeader.svelte';
import { toast } from '../toast.svelte.js';

vi.mock('$app/state', () => ({ page: { url: new URL('http://localhost/settings') } }));
vi.mock('$app/navigation', () => ({ goto: vi.fn().mockResolvedValue(undefined) }));
vi.mock('../toast.svelte.js', () => ({ toast: vi.fn() }));

beforeEach(() => vi.mocked(toast).mockClear());

function mount(
  overrides: Record<string, unknown> = {},
  props: { macos?: boolean; onLogout?: () => Promise<void>; logoutError?: boolean } = {},
) {
  const config = {
    preferences: { locale: 'en', theme: 'dark' },
    loading: false,
    splashLoading: false,
    openProjectPage: vi.fn().mockResolvedValue(undefined),
    saving: false,
    switching: false,
    reloading: false,
    reloadOpencode: vi.fn().mockResolvedValue(undefined),
    ...overrides,
  };
  const view = render(AppHeader, props, {
    wrapper: Harness,
    wrapperProps: { config: config as unknown as ConfigStore },
  });
  return { config, ...view };
}

test('translated GitHub icon has a title, opens through config and guards repeated pending clicks', async () => {
  let finish: () => void = () => {};
  const openProjectPage = vi.fn().mockImplementationOnce(
    () =>
      new Promise<void>((resolve) => {
        finish = resolve;
      }),
  );

  mount({ preferences: { locale: 'zh', theme: 'dark' }, openProjectPage });

  const button = screen.getByRole('button', { name: '在默认浏览器中打开 GitHub 项目' }) as HTMLButtonElement;

  expect(button.title).toBe('在默认浏览器中打开 GitHub 项目');
  expect(screen.getByRole('group', { name: '页眉控件' })).toBeTruthy();
  expect(button.querySelector('svg')?.getAttribute('aria-hidden')).toBe('true');
  expect(openProjectPage).not.toHaveBeenCalled();
  await fireEvent.click(button);
  expect(openProjectPage).toHaveBeenCalledExactlyOnceWith('repository');
  expect(button.disabled).toBe(true);
  expect(button.getAttribute('aria-busy')).toBe('true');
  await fireEvent.click(button);
  expect(openProjectPage).toHaveBeenCalledOnce();
  finish();
  await waitFor(() => expect(button.disabled).toBe(false));
  expect(toast).not.toHaveBeenCalled();
});

test('opener failure gives translated error feedback and leaves the GitHub icon usable for retry', async () => {
  const openProjectPage = vi
    .fn()
    .mockRejectedValueOnce(new Error('No default browser'))
    .mockResolvedValueOnce(undefined);

  mount({ openProjectPage });

  const button = screen.getByRole('button', {
    name: 'Open project on GitHub in your default browser',
  }) as HTMLButtonElement;

  await fireEvent.click(button);
  await waitFor(() =>
    expect(toast).toHaveBeenCalledExactlyOnceWith({
      variant: 'error',
      description: 'Could not open GitHub in your default browser: No default browser',
    }),
  );
  expect(button.disabled).toBe(false);
  await fireEvent.click(button);
  await waitFor(() => expect(button.disabled).toBe(false));
  expect(openProjectPage).toHaveBeenCalledTimes(2);
});

test('late opener failure after header teardown does not create a stale toast', async () => {
  let reject: (cause: Error) => void = () => {};
  const openProjectPage = vi.fn().mockImplementationOnce(
    () =>
      new Promise<void>((_resolve, fail) => {
        reject = fail;
      }),
  );
  const view = mount({ openProjectPage });

  await fireEvent.click(screen.getByRole('button', { name: 'Open project on GitHub in your default browser' }));
  view.unmount();
  reject(new Error('Late browser error'));
  await tick();
  expect(toast).not.toHaveBeenCalled();
});

test('logout button appears only when a handler is supplied and guards repeated pending clicks', async () => {
  let finish: () => void = () => {};
  const onLogout = vi.fn().mockImplementationOnce(
    () =>
      new Promise<void>((resolve) => {
        finish = resolve;
      }),
  );

  mount({}, { onLogout });

  const button = screen.getByRole('button', { name: 'Sign out browser' }) as HTMLButtonElement;
  expect(button.disabled).toBe(false);
  expect(button.getAttribute('aria-busy')).toBe('false');
  await fireEvent.click(button);
  expect(onLogout).toHaveBeenCalledExactlyOnceWith();
  expect(button.disabled).toBe(true);
  expect(button.getAttribute('aria-busy')).toBe('true');
  expect(screen.getByRole('button', { name: 'Signing out…' })).toBe(button);

  await fireEvent.click(button);
  expect(onLogout).toHaveBeenCalledOnce();

  finish();
  await waitFor(() => expect(button.disabled).toBe(false));
  expect(screen.getByRole('button', { name: 'Sign out browser' })).toBe(button);
  expect(toast).not.toHaveBeenCalled();
});

test('logout is translated and hidden when no native-safe handler is wired', () => {
  mount({ preferences: { locale: 'zh', theme: 'dark' } }, { onLogout: vi.fn() });
  expect(screen.getByRole('button', { name: '退出浏览器会话' })).toBeTruthy();

  const view = mount();
  expect(screen.queryByRole('button', { name: 'Sign out browser' })).toBeNull();
  view.unmount();
});

test('a lost logout response reports an unknown result in both locales without claiming the user is still signed in', () => {
  for (const [locale, message] of [
    ['en', en['transport.logoutUnconfirmed']],
    ['zh', zh['transport.logoutUnconfirmed']],
  ] as const) {
    expect(message).not.toMatch(/(still|仍然|已)?\s*(signed in|logged in|已登录|仍在登录)/i);
    expect(message).toMatch(/(confirm|retry|确认|重试)/i);

    const view = mount({ preferences: { locale, theme: 'dark' } }, { onLogout: vi.fn(), logoutError: true });
    const alert = screen.getByRole('alert');
    expect(alert.textContent).toBe(message);
    expect(alert.textContent).not.toContain('unauthenticated');
    expect(
      (
        screen.getByRole('button', {
          name: locale === 'en' ? 'Sign out browser' : '退出浏览器会话',
        }) as HTMLButtonElement
      ).disabled,
    ).toBe(false);
    view.unmount();
  }
});

test('app header applies data-tauri-drag-region on macOS and keeps interactive buttons out of drag regions', () => {
  const { container } = mount({}, { macos: true });
  const header = container.querySelector('header');
  expect(header?.hasAttribute('data-tauri-drag-region')).toBe(true);

  const headerMain = container.querySelector('.header-main');
  expect(headerMain?.hasAttribute('data-tauri-drag-region')).toBe(true);

  const buttons = screen.getAllByRole('button');
  expect(buttons.length).toBeGreaterThan(0);
  for (const button of buttons) {
    expect(button.hasAttribute('data-tauri-drag-region')).toBe(false);
  }
});

test('app header strips data-tauri-drag-region when macos is false', () => {
  const { container } = mount({}, { macos: false });
  const header = container.querySelector('header');
  expect(header?.hasAttribute('data-tauri-drag-region')).toBe(false);

  const headerMain = container.querySelector('.header-main');
  expect(headerMain?.hasAttribute('data-tauri-drag-region')).toBe(false);
});
