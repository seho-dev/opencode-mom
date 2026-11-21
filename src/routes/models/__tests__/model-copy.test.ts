import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterAll, beforeAll, describe, expect, test, vi } from 'vitest';
import type { ConfigStore } from '$src/config/store.svelte.js';
import Harness from '$src/test-utils/harness.svelte';
import type { ModelEditor, ModelFields, ModelRef } from '$src/types/models.js';
import type { ProviderDef } from '$src/types/providers.js';
import NewModelPage from '../new/+page.svelte';

const originalScrollIntoView = Object.getOwnPropertyDescriptor(HTMLElement.prototype, 'scrollIntoView');
let mockPageUrl = new URL('http://localhost/models/new');

const { goto } = vi.hoisted(() => ({ goto: vi.fn().mockResolvedValue(undefined) }));

vi.mock('$app/navigation', () => ({ goto }));

vi.mock('$app/state', () => ({
  page: {
    get url() {
      return mockPageUrl;
    },
  },
}));

beforeAll(() => {
  mockPageUrl = new URL('http://localhost/models/new');
  Object.defineProperty(HTMLElement.prototype, 'scrollIntoView', {
    configurable: true,
    value: vi.fn(),
  });
});

afterAll(() => {
  if (originalScrollIntoView) {
    Object.defineProperty(HTMLElement.prototype, 'scrollIntoView', originalScrollIntoView);
  } else {
    Reflect.deleteProperty(HTMLElement.prototype, 'scrollIntoView');
  }
});

/** First argument of the first recorded call: the assertions already prove the call happened. */
/** Argument `index` of the first recorded call: the assertions already prove the call happened. */
function firstCall<T>(spy: { mock: { calls: unknown[][] } }, index = 0): T {
  const call = (spy.mock.calls as unknown as unknown[][])[0] as unknown[];
  return call[index] as T;
}

const copyFrom = 'openai/gpt-4o';

const sourceEditor: ModelEditor = {
  summary: {
    id: 'gpt-4o',
    name: 'gpt-4o',
    family: 'gpt-4',
    disabled: null,
    capabilities: { tools: true, input: ['text', 'image'], output: ['text'] },
    cost: { input: 2.5, output: 10 },
    limit: { context: 128000, output: 4096 },
    has_settings: true,
    has_headers: true,
    has_variants: true,
    variants: [{ id: 'fast' }],
  },
  revision: 'rev-1',
};

const existingCopies = [
  { id: 'gpt-4o-copy', providerId: 'openai', ref: 'openai/gpt-4o-copy', name: 'gpt-4o-copy', isCustom: true },
  {
    id: 'claude-3-opus',
    providerId: 'anthropic',
    ref: 'anthropic/claude-3-opus',
    name: 'Claude 3 Opus',
    isCustom: false,
  },
];

const providers: ProviderDef[] = [
  { name: 'openai', models: {} },
  { name: 'anthropic', models: {} },
];

function createMockConfig(overrides: Record<string, unknown> = {}) {
  return {
    preferences: { locale: 'en' },
    providers,
    saving: false,
    loading: false,
    catalogLoading: false,
    models: () => existingCopies,
    catalogModels: () => [],
    getModelEditor: vi.fn().mockResolvedValue(structuredClone(sourceEditor)),
    getModelSection: vi.fn(),
    createModel: vi.fn().mockResolvedValue(sourceEditor),
    ...overrides,
  } as unknown as ConfigStore;
}

function cloneEditor(): ModelEditor {
  return structuredClone(sourceEditor);
}

describe('/models/new copy integration', () => {
  test('copy preselects provider, generates collision-free ID with suffix, and pre-fills metadata', async () => {
    mockPageUrl = new URL(`http://localhost/models/new?copyFrom=${encodeURIComponent(copyFrom)}`);
    const mockConfig = createMockConfig();

    render(NewModelPage, {}, { wrapper: Harness, wrapperProps: { config: mockConfig } });

    // 'openai/gpt-4o-copy' already exists, so the next ID is 'gpt-4o-copy-2'.
    await waitFor(() => {
      expect((screen.getByRole('textbox', { name: 'Model ID' }) as HTMLInputElement).value).toBe('gpt-4o-copy-2');
    });
    expect(mockConfig.getModelEditor).toHaveBeenCalledWith(copyFrom);
    expect((screen.getByRole('textbox', { name: 'Family' }) as HTMLInputElement).value).toBe('gpt-4');
    expect(screen.getByRole('textbox', { name: 'Model ID' }).hasAttribute('disabled')).toBe(false);
    expect(mockConfig.createModel).not.toHaveBeenCalled();
    // Runtime payloads are absent from the summary and must be loaded explicitly.
    expect(mockConfig.getModelSection).not.toHaveBeenCalled();
    expect(screen.queryByRole('textbox', { name: 'Variant name' })).toBeNull();
  });

  test('copy refuses to save while runtime sections are unresolved', async () => {
    mockPageUrl = new URL(`http://localhost/models/new?copyFrom=${encodeURIComponent(copyFrom)}`);
    const mockConfig = createMockConfig();

    render(NewModelPage, {}, { wrapper: Harness, wrapperProps: { config: mockConfig } });
    await waitFor(() =>
      expect((screen.getByRole('textbox', { name: 'Model ID' }) as HTMLInputElement).value).toBe('gpt-4o-copy-2'),
    );

    const save = screen.getByRole('button', { name: 'Save model' });
    expect(save.hasAttribute('disabled')).toBe(true);
    await fireEvent.click(save);
    expect(mockConfig.createModel).not.toHaveBeenCalled();
    expect(screen.getByRole('button', { name: 'Load source runtime values to copy' })).not.toBeNull();
  });

  test('loading source runtime values copies settings, headers, and variants before saving', async () => {
    mockPageUrl = new URL(`http://localhost/models/new?copyFrom=${encodeURIComponent(copyFrom)}`);
    const sections: Record<string, unknown> = {
      settings: { temperature: 0.7 },
      headers: { 'x-copy': 'yes' },
      variants: [{ id: 'fast', body: { speed: 1 } }],
    };
    const getModelSection = vi
      .fn()
      .mockImplementation((_ref: ModelRef, _rev: string, field: string) => Promise.resolve(sections[field]));
    const createModel = vi.fn().mockResolvedValue(cloneEditor());
    const mockConfig = createMockConfig({ getModelSection, createModel });

    render(NewModelPage, {}, { wrapper: Harness, wrapperProps: { config: mockConfig } });
    await waitFor(() =>
      expect((screen.getByRole('textbox', { name: 'Model ID' }) as HTMLInputElement).value).toBe('gpt-4o-copy-2'),
    );

    await fireEvent.click(screen.getByRole('button', { name: 'Load source runtime values to copy' }));
    await waitFor(() => expect(getModelSection).toHaveBeenCalledTimes(3));
    for (const field of ['settings', 'headers', 'variants']) {
      expect(getModelSection).toHaveBeenCalledWith(copyFrom, 'rev-1', field);
    }
    await waitFor(() =>
      expect((screen.getByRole('textbox', { name: 'Variant name' }) as HTMLInputElement).value).toBe('fast'),
    );
    await waitFor(() =>
      expect(screen.getByRole('button', { name: 'Save model' }).hasAttribute('disabled')).toBe(false),
    );

    await fireEvent.click(screen.getByRole('button', { name: 'Save model' }));

    await waitFor(() => expect(createModel).toHaveBeenCalledOnce());
    expect(createModel).toHaveBeenCalledWith({
      providerId: 'openai',
      id: 'gpt-4o-copy-2',
      fields: {
        family: { op: 'replace', value: 'gpt-4' },
        capabilities: { op: 'replace', value: { tools: true, input: ['text', 'image'], output: ['text'] } },
        cost: { op: 'replace', value: { input: 2.5, output: 10 } },
        limit: { op: 'replace', value: { context: 128000, output: 4096 } },
        settings: { op: 'replace', value: { temperature: 0.7 } },
        headers: { op: 'replace', value: { 'x-copy': 'yes' } },
        variants: { op: 'replace', value: [{ id: 'fast', body: { speed: 1 } }] },
      },
    });
    expect(goto).toHaveBeenCalledWith('/models');
  });

  test('clearing an unresolved runtime section lets the copy save without it', async () => {
    mockPageUrl = new URL(`http://localhost/models/new?copyFrom=${encodeURIComponent(copyFrom)}`);
    const getModelSection = vi
      .fn()
      .mockImplementation((_ref: ModelRef, _rev: string, field: string) =>
        Promise.resolve(field === 'variants' ? null : {}),
      );
    const createModel = vi.fn().mockResolvedValue(cloneEditor());
    const mockConfig = createMockConfig({ getModelSection, createModel });

    render(NewModelPage, {}, { wrapper: Harness, wrapperProps: { config: mockConfig } });
    await waitFor(() =>
      expect((screen.getByRole('textbox', { name: 'Model ID' }) as HTMLInputElement).value).toBe('gpt-4o-copy-2'),
    );

    for (const field of ['Options', 'Headers', 'Variants']) {
      await fireEvent.click(screen.getByRole('button', { name: `Clear ${field}` }));
    }
    await fireEvent.click(screen.getByRole('button', { name: 'Save model' }));

    await waitFor(() => expect(createModel).toHaveBeenCalledOnce());
    const fields = firstCall<{ fields: ModelFields }>(createModel).fields;
    expect(fields.settings).toEqual({ op: 'clear' });
    expect(fields.headers).toEqual({ op: 'clear' });
    expect(fields.variants).toEqual({ op: 'clear' });
    expect(getModelSection).not.toHaveBeenCalled();
  });

  test('reopening an already loaded copy section restores it instead of re-reading the source', async () => {
    mockPageUrl = new URL(`http://localhost/models/new?copyFrom=${encodeURIComponent(copyFrom)}`);
    const getModelSection = vi
      .fn()
      .mockImplementation((_ref: ModelRef, _revision: string, field: string) =>
        Promise.resolve(field === 'variants' ? [{ id: 'fast' }] : { marker: field }),
      );
    const createModel = vi.fn().mockResolvedValue(cloneEditor());
    const mockConfig = createMockConfig({ getModelSection, createModel });

    render(NewModelPage, {}, { wrapper: Harness, wrapperProps: { config: mockConfig } });
    await waitFor(() =>
      expect((screen.getByRole('textbox', { name: 'Model ID' }) as HTMLInputElement).value).toBe('gpt-4o-copy-2'),
    );

    await fireEvent.click(screen.getByRole('button', { name: 'Load source runtime values to copy' }));
    await waitFor(() => expect(getModelSection).toHaveBeenCalledTimes(3));
    const options = screen.getByRole('textbox', { name: 'Options' }) as HTMLTextAreaElement;
    await waitFor(() => expect(options.value).toContain('"marker": "settings"'));

    // Emptying the box returns the section to preserve while it stays loaded; reloading then restores the
    // already loaded copy value from the local baseline instead of reading the source again.
    await fireEvent.input(options, { target: { value: '' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Load existing Options' }));

    expect(getModelSection).toHaveBeenCalledTimes(3);
    await waitFor(() =>
      expect((screen.getByRole('textbox', { name: 'Options' }) as HTMLTextAreaElement).value).toContain(
        '"marker": "settings"',
      ),
    );

    await fireEvent.click(screen.getByRole('button', { name: 'Save model' }));
    await waitFor(() => expect(createModel).toHaveBeenCalledOnce());
    expect(firstCall<{ fields: ModelFields }>(createModel).fields.settings).toEqual({
      op: 'replace',
      value: { marker: 'settings' },
    });
  });

  test('invalid or missing copyFrom renders error state and directory return link', async () => {
    mockPageUrl = new URL('http://localhost/models/new?copyFrom=nonexistent%2Fmodel');
    const getModelEditor = vi.fn().mockRejectedValue({ code: 'not_found', message: 'model not found' });
    const mockConfig = createMockConfig({ getModelEditor });

    render(NewModelPage, {}, { wrapper: Harness, wrapperProps: { config: mockConfig } });

    await waitFor(() => {
      expect(screen.getByRole('alert').textContent).toContain('source custom model does not exist');
    });
    expect(screen.getByRole('link', { name: 'Back to models' }).getAttribute('href')).toBe('/models');
  });

  test('model copy retains user edits on failed save without mutating source', async () => {
    mockPageUrl = new URL(`http://localhost/models/new?copyFrom=${encodeURIComponent(copyFrom)}`);
    const getModelEditor = vi.fn().mockImplementation(() => Promise.resolve(cloneEditor()));
    const createModel = vi.fn().mockRejectedValue(new Error('disk write failed'));
    const mockConfig = createMockConfig({ getModelEditor, createModel });

    render(NewModelPage, {}, { wrapper: Harness, wrapperProps: { config: mockConfig } });

    await waitFor(() =>
      expect((screen.getByRole('textbox', { name: 'Model ID' }) as HTMLInputElement).value).toBe('gpt-4o-copy-2'),
    );
    await fireEvent.click(screen.getByRole('button', { name: 'Clear Options' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Clear Headers' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Clear Variants' }));
    const familyInput = screen.getByRole('textbox', { name: 'Family' }) as HTMLInputElement;
    await fireEvent.input(familyInput, { target: { value: 'edited-family-draft' } });
    expect(familyInput.value).toBe('edited-family-draft');

    await fireEvent.click(screen.getByRole('button', { name: 'Save model' }));
    await waitFor(() => expect(createModel).toHaveBeenCalledOnce());
    expect(familyInput.value).toBe('edited-family-draft');

    // The loaded editor summary was cloned, never mutated, and nothing navigated.
    const loaded = await getModelEditor.mock.results[0]?.value;
    expect(loaded).toEqual(sourceEditor);
    expect(goto).not.toHaveBeenCalled();
  });
});
