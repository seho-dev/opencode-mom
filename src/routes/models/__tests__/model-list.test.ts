import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { describe, expect, test, vi } from 'vitest';
import type { CommandAdapter } from '$src/config/adapter.js';
import { type ConfigStore, createConfigStore } from '$src/config/store.svelte.js';
import { getToasts } from '$src/shell/toast.svelte.js';
import Harness from '$src/test-utils/harness.svelte';
import type { AppState } from '$src/types/app.js';
import type { ModelRef } from '$src/types/models.js';
import type { ProviderDef, ProviderSummary } from '$src/types/providers.js';
import ModelsPage from '../+page.svelte';

const customModel = {
  id: 'custom-gpt',
  ref: 'openai/custom-gpt',
  providerId: 'openai',
  name: 'Custom GPT',
  isCustom: true,
  limit: { context: 128000 },
};

const builtinModel = {
  id: 'official-claude',
  ref: 'anthropic/official-claude',
  providerId: 'anthropic',
  name: 'Official Claude',
  isCustom: false,
  limit: { context: 200000 },
};

function createMockConfig(overrides: Record<string, unknown> = {}) {
  const catalog = overrides['catalog']
    ? (overrides['catalog'] as unknown as (typeof customModel)[])
    : [customModel, builtinModel];
  return {
    preferences: { locale: 'en' },
    catalog,
    catalogLoading: false,
    catalogError: null,
    loading: false,
    error: null,
    saving: false,
    models: () => catalog.filter((m) => m.isCustom),
    deleteModel: vi.fn().mockResolvedValue(undefined),
    refresh: vi.fn().mockResolvedValue(undefined),
    ...overrides,
  } as unknown as ConfigStore;
}

/**
 * The app state never carries raw provider definitions: providers arrive as secret-free summaries whose
 * package is always null and whose presence is reported by has* flags. Models stay because lists read them.
 */
function projectProviders(entries: ProviderDef[]): ProviderSummary[] {
  return entries.map((entry) => ({
    name: entry.name,
    package: null,
    hasPackage: entry.package !== undefined,
    hasApiKey: entry.settings?.apiKey !== undefined,
    hasBaseUrl: entry.settings?.baseURL !== undefined,
    hasHeaders: entry.headers !== undefined,
    models: Object.fromEntries(
      Object.entries(entry.models).map(([id, model]) => [
        id,
        {
          id: model.id,
          name: model.name ?? null,
          family: model.family ?? null,
          disabled: model.disabled ?? null,
          capabilities: model.capabilities ?? null,
          cost: model.cost ?? null,
          limit: model.limit ?? null,
          has_settings: model.settings !== undefined,
          has_headers: model.headers !== undefined,
          has_variants: model.variants !== undefined,
          variants: model.variants?.map((variant) => ({ id: variant.id })) ?? [],
        },
      ]),
    ),
  }));
}

describe('/models actions and copy contract', () => {
  test('model list query trims leading and trailing whitespace', async () => {
    const mockConfig = createMockConfig({
      models: () => [customModel, { ...customModel, id: 'beta', ref: 'openai/beta', name: 'Beta Model' }],
    });
    render(ModelsPage, {}, { wrapper: Harness, wrapperProps: { config: mockConfig } });
    const table = screen.getByRole('table') as HTMLTableElement;

    expect(table.tBodies[0]?.rows.length).toBe(2);

    await fireEvent.input(screen.getByRole('textbox', { name: 'Search models' }), {
      target: { value: '   custom-gpt   ' },
    });
    expect(table.tBodies[0]?.rows.length).toBe(1);
    expect(table.tBodies[0]?.rows[0]?.cells[1]?.textContent?.trim()).toBe('Custom GPT');
  });

  test('custom model renders copy button linking to /models/new?copyFrom=<ref>', async () => {
    const mockConfig = createMockConfig();
    render(ModelsPage, {}, { wrapper: Harness, wrapperProps: { config: mockConfig } });

    const copyLink = await screen.findByRole('link', { name: 'Copy openai/custom-gpt' });
    expect(copyLink).toBeDefined();
    expect(copyLink.getAttribute('href')).toBe(`/models/new?copyFrom=${encodeURIComponent(customModel.ref)}`);
    expect(copyLink.getAttribute('title')).toBe('Copy model');
  });

  test('builtin model rows are read-only and do not render copy, edit, or delete actions', async () => {
    const mockConfig = createMockConfig();
    render(ModelsPage, {}, { wrapper: Harness, wrapperProps: { config: mockConfig } });

    // Switch to Builtin tab
    const builtinTab = screen.getByRole('tab', { name: /Builtin/ });
    await fireEvent.click(builtinTab);

    expect(screen.getByText('Official Claude')).toBeDefined();
    expect(screen.getByText(/read-only/i)).toBeDefined();
    expect(screen.queryByRole('link', { name: /Copy/ })).toBeNull();
    expect(screen.queryByRole('link', { name: /Edit/ })).toBeNull();
    expect(screen.queryByRole('button', { name: /Delete/ })).toBeNull();
  });

  test('deleting a custom model calls deleteModel and removes row upon state update', async () => {
    let providersList: ProviderDef[] = [
      {
        name: 'openai',
        package: '@opencode/ai/providers/openai',
        models: {
          'custom-gpt': {
            id: 'custom-gpt',
            name: 'Custom GPT',
            limit: { context: 128000 },
          },
        },
      },
    ];

    const state: AppState = {
      preferences: { locale: 'en', theme: 'light' },
      providers: projectProviders(providersList),
      agents: [],
      groups: [],
      selectedGroupId: null,
    };

    const adapter = {
      loadAppState: vi.fn(async () => ({ ...state, providers: projectProviders(providersList) })),
      deleteModel: vi.fn(async (ref: ModelRef) => {
        const [providerName, modelId] = ref.split('/') as [string, string];
        providersList = providersList.map((p) => {
          if (p.name !== providerName) return p;
          const nextModels = { ...p.models };
          delete nextModels[modelId];
          return { ...p, models: nextModels };
        });
      }),
      opencodeListModels: vi.fn(async () => [customModel, builtinModel]),
    };

    const config = createConfigStore(adapter as unknown as CommandAdapter, true, false);
    await config.refresh(true);

    render(ModelsPage, {}, { wrapper: Harness, wrapperProps: { config } });

    expect(screen.getByText('Custom GPT')).toBeDefined();
    expect(screen.getByRole('tab', { name: 'Custom (1)' })).toBeDefined();

    const deleteBtn = screen.getByRole('button', { name: 'Delete openai/custom-gpt' });
    await fireEvent.click(deleteBtn);

    const confirmBtn = screen.getByRole('button', { name: 'Delete' });
    await fireEvent.click(confirmBtn);

    await waitFor(() => {
      expect(screen.queryByText('Custom GPT')).toBeNull();
      expect(screen.getByRole('tab', { name: 'Custom (0)' })).toBeDefined();
    });
    expect(adapter.deleteModel).toHaveBeenCalledWith('openai/custom-gpt');
    // Stale catalog still contains the ref, but custom tab is driven by persisted config.models()
    expect(config.catalog.some((m) => m.ref === 'openai/custom-gpt')).toBe(true);
  });

  test('failed deletion retains the custom model row and does not remove it from the list', async () => {
    const deleteModel = vi.fn().mockRejectedValue(new Error('Deletion blocked by references'));
    const mockConfig = createMockConfig({
      models: () => [customModel],
      deleteModel,
    });
    render(ModelsPage, {}, { wrapper: Harness, wrapperProps: { config: mockConfig } });

    expect(screen.getByText('Custom GPT')).toBeDefined();

    const deleteBtn = screen.getByRole('button', { name: 'Delete openai/custom-gpt' });
    await fireEvent.click(deleteBtn);

    const confirmBtn = screen.getByRole('button', { name: 'Delete' });
    await fireEvent.click(confirmBtn);

    await waitFor(() => expect(deleteModel).toHaveBeenCalledExactlyOnceWith('openai/custom-gpt'));
    await waitFor(() =>
      expect(
        getToasts().some(
          (entry) => entry.variant === 'error' && entry.description === 'Deletion blocked by references',
        ),
      ).toBe(true),
    );
    expect(screen.getByText('Custom GPT')).toBeDefined();
  });

  test('custom model without a name falls back to the model id instead of an unnamed placeholder', () => {
    const unnamedModel = { ...customModel, id: 'no-name-model', ref: 'openai/no-name-model', name: undefined };
    const mockConfig = createMockConfig({
      catalog: [unnamedModel],
      models: () => [unnamedModel],
    });
    render(ModelsPage, {}, { wrapper: Harness, wrapperProps: { config: mockConfig } });

    expect(screen.getByText('no-name-model')).toBeDefined();
    expect(screen.queryByText('unnamed')).toBeNull();
  });

  test('named custom model still renders its name', () => {
    const mockConfig = createMockConfig({ models: () => [customModel] });
    render(ModelsPage, {}, { wrapper: Harness, wrapperProps: { config: mockConfig } });

    expect(screen.getByText('Custom GPT')).toBeDefined();
    expect(screen.queryByText('unnamed')).toBeNull();
  });

  test('custom tab shows persisted models even while catalog is loading', () => {
    const mockConfig = createMockConfig({
      catalogLoading: true,
      catalog: [],
      models: () => [customModel],
    });
    render(ModelsPage, {}, { wrapper: Harness, wrapperProps: { config: mockConfig } });

    expect(screen.getByRole('tab', { name: 'Custom (1)' })).toBeDefined();
    expect(screen.getByText('Custom GPT')).toBeDefined();
  });

  // Regression: non-null catalogError must surface one toast, not loop (effect_update_depth_exceeded).
  test('failed catalog load surfaces one error toast without looping', async () => {
    const { flushSync } = await import('svelte');
    const adapter = {
      loadAppState: vi.fn(async () => ({
        preferences: { locale: 'en', theme: 'light' },
        providers: [],
        agents: [],
        groups: [],
        selectedGroupId: null,
      })),
      opencodeListModels: vi.fn(async () => {
        throw new Error('catalog unavailable');
      }),
    };
    const config = createConfigStore(adapter as unknown as CommandAdapter, true, false);
    await config.refresh(true).catch(() => {});
    expect(config.catalogError?.message).toBe('catalog unavailable');

    const before = getToasts().filter((t) => t.variant === 'error').length;
    expect(() => {
      render(ModelsPage, {}, { wrapper: Harness, wrapperProps: { config } });
      flushSync();
    }).not.toThrow();

    const added = getToasts().filter((t) => t.variant === 'error').length - before;
    expect(added).toBe(1);
    expect(getToasts().at(-1)?.description).toContain('catalog unavailable');
  });

  // Regression: a still-failing retry must add exactly one toast (anti-storm), not 1001.
  test('post-mount catalog failure surfaces exactly one new toast', async () => {
    let fail = false;
    const adapter = {
      loadAppState: vi.fn(async () => ({
        preferences: { locale: 'en', theme: 'light' },
        providers: [],
        agents: [],
        groups: [],
        selectedGroupId: null,
      })),
      opencodeListModels: vi.fn(async () => {
        if (fail) throw new Error('catalog unavailable');
        return [customModel, builtinModel];
      }),
    };
    const config = createConfigStore(adapter as unknown as CommandAdapter, true, false);
    await config.refresh(true).catch(() => {});
    render(ModelsPage, {}, { wrapper: Harness, wrapperProps: { config } });

    const before = getToasts().filter((t) => t.variant === 'error').length;
    fail = true;
    await config.loadCatalog().catch(() => {});
    await new Promise((r) => setTimeout(r, 0));

    expect(getToasts().filter((t) => t.variant === 'error').length - before).toBe(1);
  });
});
