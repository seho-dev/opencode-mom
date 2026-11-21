import { render } from '@testing-library/svelte';
import { createRawSnippet } from 'svelte';
import { beforeEach, expect, test, vi } from 'vitest';
import Layout from '../../+layout.svelte';

const native = vi.hoisted(() => ({ invoke: vi.fn(), isTauri: vi.fn(() => true), listen: vi.fn() }));
const transport = vi.hoisted(() => ({
  ready: vi.fn(),
  pair: vi.fn(),
  onUnauthorized: vi.fn((_callback: () => void) => () => {}),
}));

vi.mock('@tauri-apps/api/core', () => ({ invoke: native.invoke, isTauri: native.isTauri }));
vi.mock('@tauri-apps/api/event', () => ({ listen: native.listen }));
vi.mock('$app/navigation', () => ({ goto: vi.fn() }));
vi.mock('$app/state', () => ({ page: { url: new URL('http://localhost/island') } }));
vi.mock('$src/config/transport.js', async () => {
  const { createTauriAdapter } = await import('$src/config/adapter.js');

  return {
    createTransportBootstrap: () => ({
      adapter: createTauriAdapter(native.invoke),
      ready: transport.ready,
      pair: transport.pair,
      onUnauthorized: transport.onUnauthorized,
    }),
  };
});

beforeEach(() => {
  transport.ready.mockReset().mockResolvedValue({ read: true });
  transport.pair.mockReset().mockResolvedValue({ read: true });
  transport.onUnauthorized.mockReset().mockReturnValue(() => {});
  native.invoke.mockReset();
  native.listen.mockReset();
});

test('island layout renders independently without AppShell, splash, config/catalog preload, or main/tray listeners', async () => {
  const view = render(Layout, {
    children: createRawSnippet(() => ({ render: () => '<span>Island child</span>' })),
  });

  // Wait for the async authenticated gate to resolve before asserting the ready Island tree.
  expect(await view.findByText('Island child')).toBeTruthy();
  expect(native.invoke).not.toHaveBeenCalled();
  expect(native.listen).not.toHaveBeenCalled();
  expect(view.container.querySelector('.app-shell')).toBeNull();
  expect(view.container.querySelector('[role="status"]')).toBeNull();
  expect(document.documentElement.classList.contains('island-window')).toBe(true);
  view.unmount();
  expect(document.documentElement.classList.contains('island-window')).toBe(false);
});
