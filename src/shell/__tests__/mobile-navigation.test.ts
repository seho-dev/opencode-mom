import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, expect, test, vi } from 'vitest';
import type { ConfigStore } from '$src/config/store.svelte.js';
import Harness from '$src/test-utils/harness.svelte';
import MobileNavigation from '../MobileNavigation.svelte';

vi.mock('$app/state', () => ({ page: { url: new URL('http://localhost/settings') } }));
vi.mock('$app/navigation', () => ({ goto: vi.fn().mockResolvedValue(undefined) }));

type MediaListener = (event: MediaQueryListEvent) => void;

function stubCompactMedia(initialMatches: boolean) {
  let matches = initialMatches;
  const listeners = new Set<MediaListener>();
  const media = {
    get matches() {
      return matches;
    },
    media: '(max-width: 1024px)',
    addEventListener: vi.fn((type: string, listener: MediaListener) => {
      if (type === 'change') listeners.add(listener);
    }),
    removeEventListener: vi.fn((type: string, listener: MediaListener) => {
      if (type === 'change') listeners.delete(listener);
    }),
  };
  const matchMedia = vi.fn((query: string) => {
    media.media = query;
    return media as unknown as MediaQueryList;
  });
  vi.stubGlobal('matchMedia', matchMedia);
  return {
    matchMedia,
    media,
    emitChange(nextMatches: boolean) {
      matches = nextMatches;
      for (const listener of [...listeners]) {
        listener({ matches, media: media.media } as MediaQueryListEvent);
      }
    },
    listenerCount: () => listeners.size,
  };
}

function mount() {
  const config = {
    preferences: { locale: 'en', theme: 'dark' },
  };
  const view = render(
    MobileNavigation,
    {},
    {
      wrapper: Harness,
      wrapperProps: { config: config as unknown as ConfigStore },
    },
  );
  return { config, view };
}

function installSidebarCurrentPage() {
  const sidebar = document.createElement('aside');
  sidebar.className = 'sidebar';
  sidebar.innerHTML = '<nav class="nav"><a href="/settings" aria-current="page">Settings</a></nav>';
  document.body.appendChild(sidebar);
  const current = sidebar.querySelector<HTMLAnchorElement>('a[aria-current="page"]');
  if (!current) throw new Error('sidebar fixture missing current-page link');
  return { sidebar, current };
}

function menuButton() {
  return screen.getByRole('button', { name: 'Open navigation menu' }) as HTMLButtonElement;
}

function closeButton() {
  return screen.getByRole('button', { name: 'Close navigation menu' }) as HTMLButtonElement;
}

async function openDrawer() {
  await fireEvent.click(menuButton());
  await waitFor(() => expect(document.activeElement).toBe(closeButton()));
  return screen.getByRole('dialog', { name: 'Mobile navigation' });
}

afterEach(() => {
  vi.unstubAllGlobals();
});

test('registers the 1024px compact breakpoint and removes its change listener on unmount', () => {
  const media = stubCompactMedia(true);
  const { view } = mount();

  expect(media.matchMedia).toHaveBeenCalledWith('(max-width: 1024px)');
  expect(media.media.addEventListener).toHaveBeenCalledWith('change', expect.any(Function));

  const handler = media.media.addEventListener.mock.calls[0]?.[1];

  view.unmount();

  expect(media.media.removeEventListener).toHaveBeenCalledWith('change', handler);
  expect(media.listenerCount()).toBe(0);
  expect(() => media.emitChange(false)).not.toThrow();
});

test('widening past the compact breakpoint closes the open drawer', async () => {
  const media = stubCompactMedia(true);
  mount();

  await openDrawer();
  expect(screen.getByRole('dialog', { name: 'Mobile navigation' })).toBeTruthy();

  media.emitChange(false);

  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
});

test('compact change events keep an open drawer open', async () => {
  const media = stubCompactMedia(true);
  mount();

  await openDrawer();
  media.emitChange(true);

  expect(screen.getByRole('dialog', { name: 'Mobile navigation' })).toBeTruthy();
});

test('change events with the drawer closed are a no-op', () => {
  const media = stubCompactMedia(true);
  mount();

  expect(() => media.emitChange(false)).not.toThrow();
  expect(screen.queryByRole('dialog')).toBeNull();
});

test('resize to desktop restores focus to the sidebar current-page link when focus is inside the drawer', async () => {
  const media = stubCompactMedia(true);
  const { sidebar, current } = installSidebarCurrentPage();
  try {
    mount();
    await openDrawer();

    media.emitChange(false);

    expect(document.activeElement).toBe(current);
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
  } finally {
    sidebar.remove();
  }
});

test('resize to desktop leaves focus untouched when it is outside the drawer', async () => {
  const media = stubCompactMedia(true);
  const { sidebar, current } = installSidebarCurrentPage();
  try {
    mount();
    await openDrawer();
    menuButton().focus();

    media.emitChange(false);

    expect(document.activeElement).toBe(menuButton());
    expect(document.activeElement).not.toBe(current);
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
  } finally {
    sidebar.remove();
  }
});

test('resize to desktop with no sidebar current-page link still closes the drawer without errors', async () => {
  const media = stubCompactMedia(true);
  mount();
  await openDrawer();

  expect(() => media.emitChange(false)).not.toThrow();
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
});

test('Escape closes the drawer and returns focus to the menu button', async () => {
  stubCompactMedia(true);
  mount();

  const dialog = await openDrawer();
  await fireEvent.keyDown(dialog, { key: 'Escape' });

  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
  await waitFor(() => expect(document.activeElement).toBe(menuButton()));
});

test('the close button closes the drawer and returns focus to the menu button', async () => {
  stubCompactMedia(true);
  mount();

  await openDrawer();
  await fireEvent.click(closeButton());

  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
  await waitFor(() => expect(document.activeElement).toBe(menuButton()));
});

test('Tab traps focus inside the drawer and wraps in both directions', async () => {
  stubCompactMedia(true);
  mount();

  const dialog = await openDrawer();
  const links = within(dialog).getAllByRole('link');
  expect(links.length).toBeGreaterThan(1);

  await fireEvent.keyDown(dialog, { key: 'Tab' });
  expect(document.activeElement).toBe(links[0]);

  links.at(-1)?.focus();
  await fireEvent.keyDown(dialog, { key: 'Tab' });
  expect(document.activeElement).toBe(closeButton());

  await fireEvent.keyDown(dialog, { key: 'Tab', shiftKey: true });
  expect(document.activeElement).toBe(links[links.length - 1]);

  links.at(1)?.focus();
  await fireEvent.keyDown(dialog, { key: 'Tab', shiftKey: true });
  expect(document.activeElement).toBe(links[0]);

  await fireEvent.keyDown(dialog, { key: 'ArrowDown' });
  expect(document.activeElement).toBe(links[0]);
});
