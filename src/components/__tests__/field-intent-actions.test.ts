import { fireEvent, render, screen } from '@testing-library/svelte';
import { expect, test, vi } from 'vitest';
import type { ConfigStore } from '$src/config/store.svelte.js';
import Harness from '$src/test-utils/harness.svelte';
import FieldIntentActions from '../FieldIntentActions.svelte';

const config = { preferences: { locale: 'en' } } as unknown as ConfigStore;

function mount(overrides: Partial<Parameters<typeof FieldIntentActions>[1]> = {}) {
  const onClear = vi.fn();
  const onReset = vi.fn();
  const onLoad = vi.fn();

  const view = render(
    FieldIntentActions,
    {
      mode: 'edit',
      label: 'Options',
      intent: 'preserve',
      busy: false,
      onClear,
      onReset,
      ...overrides,
    },
    { wrapper: Harness, wrapperProps: { config } },
  );

  return { ...view, onClear, onReset, onLoad };
}

test('renders nothing in new mode even with status, load, or error props', () => {
  const { container } = mount({
    mode: 'new',
    intent: 'clear',
    showStatus: true,
    present: true,
    canLoad: true,
    onLoad: vi.fn(),
    sectionError: true,
  });

  expect(container.querySelectorAll('button')).toHaveLength(0);
  expect(screen.queryByRole('alert')).toBeNull();
  expect(container.textContent?.trim()).toBe('');
});

test('renders Clear {field} and Keep existing in edit mode and invokes callbacks', async () => {
  const { onClear, onReset } = mount({ mode: 'edit', label: 'Headers', intent: 'replace', showStatus: true });

  expect(screen.getByText('Will replace on save')).toBeTruthy();

  const clearButton = screen.getByRole('button', { name: 'Clear Headers' }) as HTMLButtonElement;
  const resetButton = screen.getByRole('button', { name: 'Keep existing' }) as HTMLButtonElement;

  expect(screen.queryByRole('button', { name: 'Discard changes' })).toBeNull();
  expect(clearButton.disabled).toBe(false);
  expect(resetButton.disabled).toBe(false);

  await fireEvent.click(clearButton);
  await fireEvent.click(resetButton);
  expect(onClear).toHaveBeenCalledOnce();
  expect(onReset).toHaveBeenCalledOnce();
});

test('renders Clear {field} and Discard changes in copy mode and invokes callbacks', async () => {
  const { onClear, onReset } = mount({
    mode: 'copy',
    label: 'Variants',
    intent: 'preserve',
    showStatus: true,
    present: true,
  });

  expect(screen.getByText('Existing value kept')).toBeTruthy();

  const clearButton = screen.getByRole('button', { name: 'Clear Variants' }) as HTMLButtonElement;
  const discardButton = screen.getByRole('button', { name: 'Discard changes' }) as HTMLButtonElement;

  expect(screen.queryByRole('button', { name: 'Keep existing' })).toBeNull();

  await fireEvent.click(clearButton);
  await fireEvent.click(discardButton);
  expect(onClear).toHaveBeenCalledOnce();
  expect(onReset).toHaveBeenCalledOnce();
});

test('handles clear intent status, optional load trigger, busy state, and section error alert', async () => {
  const onLoad = vi.fn();
  const view = mount({
    mode: 'edit',
    label: 'Options',
    intent: 'clear',
    canLoad: true,
    onLoad,
    sectionError: true,
  });

  expect(screen.getByText('Will remove on save')).toBeTruthy();
  expect((screen.getByRole('button', { name: 'Clear Options' }) as HTMLButtonElement).disabled).toBe(true);
  expect(screen.getByRole('alert').textContent).toContain('Could not load the saved value');

  const loadButton = screen.getByRole('button', { name: 'Load existing Options' }) as HTMLButtonElement;
  await fireEvent.click(loadButton);
  expect(onLoad).toHaveBeenCalledOnce();

  view.unmount();

  mount({
    mode: 'edit',
    label: 'Options',
    intent: 'preserve',
    busy: true,
    showStatus: true,
    present: false,
    canLoad: true,
    onLoad,
  });

  expect(screen.getByText('Not set')).toBeTruthy();
  expect((screen.getByRole('button', { name: 'Load existing Options' }) as HTMLButtonElement).disabled).toBe(true);
  expect((screen.getByRole('button', { name: 'Clear Options' }) as HTMLButtonElement).disabled).toBe(true);
  expect((screen.getByRole('button', { name: 'Keep existing' }) as HTMLButtonElement).disabled).toBe(true);
});
