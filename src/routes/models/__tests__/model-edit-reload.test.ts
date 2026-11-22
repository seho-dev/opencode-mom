import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterAll, beforeAll, expect, test, vi } from 'vitest';
import type { ConfigStore } from '$src/config/store.svelte.js';
import { en } from '$src/i18n/dictionaries/en.js';
import Harness from '$src/test-utils/harness.svelte';
import type { ModelEditor, ModelRef } from '$src/types/models.js';
import EditPage from '../[id]/edit/+page.svelte';

const { goto } = vi.hoisted(() => ({ goto: vi.fn().mockResolvedValue(undefined) }));

vi.mock('$app/navigation', () => ({ goto }));
vi.mock('$app/state', () => ({
  page: { params: { id: 'example/my-model' }, url: new URL('http://localhost/models/example%2Fmy-model/edit') },
}));
vi.mock('$src/shell/toast.svelte.js', () => ({ toast: vi.fn() }));

const originalScrollIntoView = Object.getOwnPropertyDescriptor(HTMLElement.prototype, 'scrollIntoView');

beforeAll(() => {
  Object.defineProperty(HTMLElement.prototype, 'scrollIntoView', { configurable: true, value: vi.fn() });
});
afterAll(() => {
  if (originalScrollIntoView) {
    Object.defineProperty(HTMLElement.prototype, 'scrollIntoView', originalScrollIntoView);
  } else {
    Reflect.deleteProperty(HTMLElement.prototype, 'scrollIntoView');
  }
});

const baseEditor: ModelEditor = {
  summary: {
    id: 'my-model',
    name: 'My Model',
    family: null,
    disabled: null,
    capabilities: null,
    cost: null,
    limit: null,
    has_settings: false,
    has_headers: false,
    has_variants: false,
    variants: [],
  },
  revision: 'rev-1',
};

function makeConfig(overrides: Record<string, unknown> = {}): ConfigStore {
  return {
    preferences: { locale: 'en' },
    providers: [{ name: 'example', models: {} }],
    saving: false,
    loading: false,
    switching: false,
    reloading: false,
    splashLoading: false,
    catalogLoading: false,
    models: () => [],
    catalogModels: () => [],
    getModelEditor: vi.fn().mockResolvedValue(structuredClone(baseEditor)),
    getModelSection: vi.fn(),
    updateModel: vi.fn().mockResolvedValue({ ...structuredClone(baseEditor), reloadRecommended: false }),
    reloadOpencode: vi.fn().mockResolvedValue(undefined),
    error: null,
    ...overrides,
  } as unknown as ConfigStore;
}

async function mountAndSave(configOverrides: Record<string, unknown> = {}) {
  const config = makeConfig(configOverrides);
  render(EditPage, {}, { wrapper: Harness, wrapperProps: { config } });

  // Wait for the editor to load
  await waitFor(() => expect(screen.queryByRole('status')).toBeNull());

  // Trigger a save (Family field change is enough to dirty the form)
  await fireEvent.input(screen.getByRole('textbox', { name: 'Family' }), { target: { value: 'updated' } });
  await fireEvent.click(screen.getByRole('button', { name: en['modelForm.saveChanges'] }));

  return config;
}

// ── reloadRecommended=true: dialog shown ──────────────────────────────────────

test('shows reload dialog when updateModel returns reloadRecommended=true', async () => {
  await mountAndSave({
    updateModel: vi.fn().mockResolvedValue({ ...structuredClone(baseEditor), reloadRecommended: true }),
  });

  await waitFor(() => expect(screen.getByRole('dialog', { name: en['models.reloadTitle'] })).toBeTruthy());
  expect(goto).not.toHaveBeenCalled();
});

// ── Reload → success: calls reloadOpencode then navigates ─────────────────────

test('Reload Now calls reloadOpencode and navigates to /models on success', async () => {
  const reloadOpencode = vi.fn().mockResolvedValue(undefined);
  await mountAndSave({
    updateModel: vi.fn().mockResolvedValue({ ...structuredClone(baseEditor), reloadRecommended: true }),
    reloadOpencode,
  });

  await waitFor(() => expect(screen.getByRole('dialog', { name: en['models.reloadTitle'] })).toBeTruthy());

  await fireEvent.click(screen.getByRole('button', { name: en['groups.reloadNow'] }));

  await waitFor(() => expect(reloadOpencode).toHaveBeenCalledOnce());
  await waitFor(() => expect(goto).toHaveBeenCalledWith('/models'));
});

// ── Reload → failure: dialog stays open, error alert shown ───────────────────

test('Reload Now failure keeps dialog open and shows an error alert', async () => {
  const reloadError: { outcome: { disposition: 'unknown' } } = { outcome: { disposition: 'unknown' } };
  const reloadOpencode = vi.fn().mockRejectedValue(reloadError);

  await mountAndSave({
    updateModel: vi.fn().mockResolvedValue({ ...structuredClone(baseEditor), reloadRecommended: true }),
    reloadOpencode,
    get error() {
      return reloadError;
    },
  });

  await waitFor(() => expect(screen.getByRole('dialog', { name: en['models.reloadTitle'] })).toBeTruthy());
  await fireEvent.click(screen.getByRole('button', { name: en['groups.reloadNow'] }));

  await waitFor(() => expect(reloadOpencode).toHaveBeenCalledOnce());

  // Dialog must stay open
  expect(screen.getByRole('dialog', { name: en['models.reloadTitle'] })).toBeTruthy();

  // Error text visible and Reload button disabled
  const alerts = screen.getAllByRole('alert');
  expect(alerts.some((el) => el.textContent?.includes(en['feedback.mutationUnknown'].slice(0, 30)))).toBe(true);
  expect(screen.getByRole('button', { name: en['groups.reloadNow'] }).getAttribute('disabled')).not.toBeNull();

  // Did not navigate
  expect(goto).not.toHaveBeenCalled();
});

// ── Later: navigates without reloading ───────────────────────────────────────

test('Later navigates to /models without calling reloadOpencode', async () => {
  const reloadOpencode = vi.fn();
  await mountAndSave({
    updateModel: vi.fn().mockResolvedValue({ ...structuredClone(baseEditor), reloadRecommended: true }),
    reloadOpencode,
  });

  await waitFor(() => expect(screen.getByRole('dialog', { name: en['models.reloadTitle'] })).toBeTruthy());
  await fireEvent.click(screen.getByRole('button', { name: en['groups.reloadLater'] }));

  await waitFor(() => expect(goto).toHaveBeenCalledWith('/models'));
  expect(reloadOpencode).not.toHaveBeenCalled();
});

// ── reloadRecommended=false/undefined: regular navigation ────────────────────

test('navigates directly to /models when reloadRecommended is false', async () => {
  await mountAndSave({
    updateModel: vi.fn().mockResolvedValue({ ...structuredClone(baseEditor), reloadRecommended: false }),
  });

  await waitFor(() => expect(goto).toHaveBeenCalledWith('/models'));
  expect(screen.queryByRole('dialog', { name: en['models.reloadTitle'] })).toBeNull();
});

test('navigates directly to /models when reloadRecommended is absent', async () => {
  await mountAndSave({
    updateModel: vi.fn().mockResolvedValue(structuredClone(baseEditor)),
  });

  await waitFor(() => expect(goto).toHaveBeenCalledWith('/models'));
  expect(screen.queryByRole('dialog', { name: en['models.reloadTitle'] })).toBeNull();
});
