import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { beforeEach, expect, test, vi } from 'vitest';
import type { ConfigStore } from '$src/config/store.svelte.js';
import Harness from '$src/test-utils/harness.svelte';
import type { ProviderEditor, ProviderFields, ProviderSection } from '$src/types/providers.js';
import EditProviderPage from '../[id]/edit/+page.svelte';
import NewProviderPage from '../new/+page.svelte';

const { goto, params, toast } = vi.hoisted(() => ({
  goto: vi.fn(() => Promise.resolve()),
  params: { id: 'existing' },
  toast: vi.fn(),
}));

vi.mock('$app/navigation', () => ({ goto }));
vi.mock('$app/state', () => ({ page: { params, url: new URL('http://localhost/providers/new') } }));
vi.mock('$src/shell/toast.svelte.js', () => ({ toast }));

/** Argument `index` of the first recorded call: the assertions already prove the call happened. */
function firstCall<T>(spy: { mock: { calls: unknown[][] } }, index = 0): T {
  const call = (spy.mock.calls as unknown as unknown[][])[0] as unknown[];
  return call[index] as T;
}

const editor = (overrides: Record<string, unknown> = {}): ProviderEditor => ({
  summary: {
    name: 'existing',
    package: null,
    hasPackage: true,
    hasApiKey: true,
    hasBaseUrl: true,
    hasHeaders: true,
    models: {},
    ...overrides,
  },
  revision: 'rev-1',
});

const savedSections = {
  package: '@opencode/ai/providers/openai-compatible',
  api_key: 'sk-example-saved-key',
  base_url: 'https://saved.example.com/v1',
  headers: { 'X-Provider': 'example' },
};

function configWith(source: ProviderEditor | Error = editor()) {
  const createProvider = vi.fn().mockResolvedValue(editor());
  const updateProvider = vi.fn().mockResolvedValue(editor());
  const getProviderEditor = vi.fn().mockImplementation(() => {
    if (source instanceof Error) return Promise.reject(source);
    return Promise.resolve(source);
  });
  const getProviderSection = vi.fn((_id: string, _revision: string, section: ProviderSection) =>
    Promise.resolve(savedSections[section]),
  );
  const config = {
    preferences: { locale: 'en', theme: 'dark' },
    providers: [],
    loading: false,
    saving: false,
    createProvider,
    updateProvider,
    getProviderEditor,
    getProviderSection,
  } as unknown as ConfigStore;

  return { config, createProvider, updateProvider, getProviderEditor, getProviderSection };
}

function mount(component: typeof NewProviderPage | typeof EditProviderPage, config: ConfigStore) {
  return render(component as typeof NewProviderPage, {}, { wrapper: Harness, wrapperProps: { config } });
}

beforeEach(() => {
  // Unmount first: a leftover form could otherwise submit into this test's mocks.
  cleanup();
  goto.mockReset();
  goto.mockImplementation(() => Promise.resolve());
  toast.mockReset();
  params.id = 'existing';
});

test('new provider validates NPM package and headers before saving', async () => {
  const { config, createProvider } = configWith();

  mount(NewProviderPage, config);

  await fireEvent.input(screen.getByRole('textbox', { name: 'Name' }), { target: { value: 'example' } });
  await fireEvent.click(screen.getByRole('button', { name: 'Save provider' }));
  await waitFor(() => expect(document.getElementById('provider-npm-error')).not.toBeNull());
  const npmAdapter = screen.getByRole('combobox', { name: 'Adapter package' });
  expect(npmAdapter.getAttribute('aria-describedby')).toBe('provider-npm-error');
  expect(document.getElementById('provider-npm-error')?.textContent?.trim()).toBe(
    'Fix the highlighted fields before saving.',
  );
  expect(createProvider).not.toHaveBeenCalled();

  await fireEvent.input(npmAdapter, { target: { value: '@opencode/ai/providers/openai' } });

  await fireEvent.input(screen.getByRole('textbox', { name: 'Headers' }), { target: { value: '{bad' } });
  await fireEvent.click(screen.getByRole('button', { name: 'Save provider' }));
  expect(await screen.findByText('Must be a valid JSON object, not an array or scalar.')).toBeTruthy();
  expect(createProvider).not.toHaveBeenCalled();

  await fireEvent.input(screen.getByRole('textbox', { name: 'Headers' }), { target: { value: '{"X-Count":1}' } });
  await fireEvent.click(screen.getByRole('button', { name: 'Save provider' }));
  expect(await screen.findByText('Header values must be strings.')).toBeTruthy();
  expect(createProvider).not.toHaveBeenCalled();
  expect(goto).not.toHaveBeenCalled();
});

test('new provider sends typed field operations and navigates after saving', async () => {
  const { config, createProvider } = configWith();

  mount(NewProviderPage, config);

  await fireEvent.input(screen.getByRole('textbox', { name: 'Name' }), { target: { value: 'example' } });
  await fireEvent.input(screen.getByRole('combobox', { name: 'Adapter package' }), {
    target: { value: '@opencode/ai/providers/openai' },
  });
  await fireEvent.input(screen.getByRole('textbox', { name: 'Base URL' }), {
    target: { value: 'https://api.example.com/v1' },
  });
  await fireEvent.input(screen.getByLabelText('API key'), { target: { value: 'secret' } });
  await fireEvent.input(screen.getByRole('textbox', { name: 'Headers' }), {
    target: { value: '{"Authorization":"Bearer token"}' },
  });

  await fireEvent.click(screen.getByRole('button', { name: 'Save provider' }));

  await waitFor(() => expect(createProvider).toHaveBeenCalledOnce());
  expect(createProvider).toHaveBeenCalledWith({
    name: 'example',
    fields: {
      package: { op: 'replace', value: '@opencode/ai/providers/openai' },
      apiKey: { op: 'replace', value: 'secret' },
      baseUrl: { op: 'replace', value: 'https://api.example.com/v1' },
      headers: { op: 'replace', value: { Authorization: 'Bearer token' } },
    },
  });
  expect(goto).toHaveBeenCalledWith('/providers');
});

test('new provider never clears secrets it was not given', async () => {
  const { config, createProvider } = configWith();

  mount(NewProviderPage, config);
  await fireEvent.input(screen.getByRole('textbox', { name: 'Name' }), { target: { value: 'example' } });
  await fireEvent.input(screen.getByRole('combobox', { name: 'Adapter package' }), {
    target: { value: '@opencode/ai/providers/openai' },
  });
  await fireEvent.click(screen.getByRole('button', { name: 'Save provider' }));

  await waitFor(() => expect(createProvider).toHaveBeenCalledOnce());
  const fields = firstCall<{ fields: ProviderFields }>(createProvider).fields;
  expect(Object.values(fields).some((operation) => operation?.op === 'clear')).toBe(false);
});

test('edit loads saved values, keeps the name immutable, and sends only changed inputs', async () => {
  const { config, updateProvider, getProviderSection } = configWith();

  mount(EditProviderPage, config);

  const baseUrl = (await screen.findByDisplayValue(savedSections.base_url)) as HTMLInputElement;
  const name = screen.getByRole('textbox', { name: 'Name' }) as HTMLInputElement;
  const adapter = screen.getByRole('combobox', { name: 'Adapter package' }) as HTMLInputElement;
  const apiKey = screen.getByLabelText('API key') as HTMLInputElement;
  const headers = screen.getByRole('textbox', { name: 'Headers' }) as HTMLTextAreaElement;

  expect(name.disabled).toBe(true);
  expect(name.value).toBe('existing');
  expect(adapter.value).toBe(savedSections.package);
  expect(apiKey.value).toBe(savedSections.api_key);
  expect(apiKey.type).toBe('password');
  expect(JSON.parse(headers.value)).toEqual(savedSections.headers);
  expect(getProviderSection).toHaveBeenCalledTimes(4);
  for (const section of Object.keys(savedSections)) {
    expect(getProviderSection).toHaveBeenCalledWith('existing', 'rev-1', section);
  }
  expect(screen.queryByRole('button', { name: /^Load existing\b/ })).toBeNull();
  expect(screen.queryByRole('button', { name: /^Clear\b/ })).toBeNull();
  expect(screen.queryByRole('button', { name: 'Keep existing' })).toBeNull();
  expect(screen.queryByText('Existing value kept')).toBeNull();

  await fireEvent.input(baseUrl, { target: { value: 'https://new.example.com' } });
  await fireEvent.click(screen.getByRole('button', { name: 'Save changes' }));

  await waitFor(() => expect(updateProvider).toHaveBeenCalledOnce());
  expect(updateProvider).toHaveBeenCalledWith({
    id: 'existing',
    expectedRevision: 'rev-1',
    fields: { baseUrl: { op: 'replace', value: 'https://new.example.com' } },
  });
  expect(goto).toHaveBeenCalledWith('/providers');
});

test('edit leaves absent inputs empty and omits them and unchanged values on save', async () => {
  const source = editor({ hasApiKey: false, hasBaseUrl: false, hasHeaders: false });
  const { config, updateProvider, getProviderSection } = configWith(source);

  mount(EditProviderPage, config);
  await screen.findByDisplayValue(savedSections.package);
  expect((screen.getByLabelText('API key') as HTMLInputElement).value).toBe('');
  expect((screen.getByRole('textbox', { name: 'Base URL' }) as HTMLInputElement).value).toBe('');
  expect((screen.getByRole('textbox', { name: 'Headers' }) as HTMLTextAreaElement).value).toBe('');
  expect(getProviderSection).toHaveBeenCalledOnce();
  expect(getProviderSection).toHaveBeenCalledWith('existing', 'rev-1', 'package');

  await fireEvent.click(screen.getByRole('button', { name: 'Save changes' }));
  await waitFor(() => expect(updateProvider).toHaveBeenCalledOnce());
  expect(firstCall<{ fields: ProviderFields }>(updateProvider).fields).toEqual({});
});

test('edit clears a saved API key only after the input is emptied and saved', async () => {
  const { config, updateProvider } = configWith();

  mount(EditProviderPage, config);
  const apiKey = await screen.findByDisplayValue(savedSections.api_key);
  await fireEvent.input(apiKey, { target: { value: '' } });
  expect(updateProvider).not.toHaveBeenCalled();
  await fireEvent.click(screen.getByRole('button', { name: 'Save changes' }));

  await waitFor(() => expect(updateProvider).toHaveBeenCalledOnce());
  expect(firstCall<{ fields: ProviderFields }>(updateProvider).fields).toEqual({ apiKey: { op: 'clear' } });
});

test('edit reports a failed section load in a single banner and retries the read', async () => {
  const { config, updateProvider, getProviderSection } = configWith();
  getProviderSection.mockRejectedValueOnce(new Error('source changed'));

  mount(EditProviderPage, config);
  const banner = await screen.findByRole('alert');
  expect(banner.textContent).toContain('Could not load this editor. Retry to read the current configuration.');
  expect(screen.queryByRole('button', { name: 'Save changes' })).toBeNull();

  await fireEvent.click(within(banner).getByRole('button', { name: 'Retry' }));

  await screen.findByDisplayValue(savedSections.base_url);
  expect(screen.queryByRole('alert')).toBeNull();
  expect(updateProvider).not.toHaveBeenCalled();
});

test.each(['not_applied', 'not_dispatched'] as const)(
  'a %s provider update keeps the draft and stays resubmittable',
  async (disposition) => {
    const { config, updateProvider, getProviderEditor } = configWith();
    getProviderEditor.mockResolvedValue(editor());
    updateProvider
      .mockRejectedValueOnce({ code: 'configuration_failed', outcome: { disposition } })
      .mockResolvedValueOnce(editor());

    mount(EditProviderPage, config);
    await screen.findByRole('textbox', { name: /Name/ });
    await fireEvent.input(screen.getByRole('textbox', { name: 'Base URL' }), {
      target: { value: 'https://draft.example.com' },
    });
    await fireEvent.click(screen.getByRole('button', { name: 'Save changes' }));

    await waitFor(() => expect(updateProvider).toHaveBeenCalledOnce());
    expect((screen.getByRole('textbox', { name: 'Base URL' }) as HTMLInputElement).value).toBe(
      'https://draft.example.com',
    );
    // The form's own busy state can still be settling; what matters is that it becomes resubmittable.
    await waitFor(() =>
      expect(screen.getByRole('button', { name: 'Save changes' }).hasAttribute('disabled')).toBe(false),
    );

    await fireEvent.click(screen.getByRole('button', { name: 'Save changes' }));
    await waitFor(() => expect(updateProvider).toHaveBeenCalledTimes(2));
    expect(toast).toHaveBeenCalledWith(
      expect.objectContaining({ variant: 'error', description: expect.stringContaining('Save failed') }),
    );
  },
);

test('an uncertain provider save locks resubmission but keeps the draft', async () => {
  const { config, updateProvider } = configWith();
  updateProvider.mockRejectedValue({ code: 'configuration_failed', outcome: { disposition: 'unknown' } });

  mount(EditProviderPage, config);
  await screen.findByRole('textbox', { name: /Name/ });
  const baseUrl = screen.getByRole('textbox', { name: 'Base URL' }) as HTMLInputElement;
  await fireEvent.input(baseUrl, { target: { value: 'https://uncertain.example.com' } });
  await fireEvent.click(screen.getByRole('button', { name: 'Save changes' }));

  // The outcome is unknowable, so the form keeps the draft and refuses to resubmit.
  await waitFor(() => expect(screen.getByRole('alert').textContent).toContain('could not be confirmed'));
  expect(screen.getByRole('button', { name: 'Save changes' }).hasAttribute('disabled')).toBe(true);
  expect(screen.queryByText('Saved to global configuration. Reload OpenCode manually to apply.')).toBeNull();

  await fireEvent.click(screen.getByRole('button', { name: 'Save changes' }));
  expect(updateProvider).toHaveBeenCalledOnce();
  expect(baseUrl.value).toBe('https://uncertain.example.com');
});

test('provider combobox offers native 23 @opencode/ai/providers options while still accepting custom packages', async () => {
  const { config, createProvider } = configWith();

  mount(NewProviderPage, config);

  const npmInput = screen.getByRole('combobox', { name: 'Adapter package' }) as HTMLInputElement;
  expect(npmInput.placeholder).toBe('@opencode/ai/providers/openai-compatible');
  expect(npmInput.getAttribute('aria-describedby')).toBeNull();

  await fireEvent.keyDown(npmInput, { key: 'ArrowDown' });
  const options = screen.getAllByRole('option');
  expect(options).toHaveLength(23);
  expect(options.some((opt) => opt.textContent?.includes('aisdk'))).toBe(false);
  expect(options.some((opt) => opt.textContent?.includes('@opencode/ai/providers/openai-compatible'))).toBe(true);

  await fireEvent.input(screen.getByRole('textbox', { name: 'Name' }), { target: { value: 'custom-driver' } });
  await fireEvent.input(npmInput, { target: { value: 'file:///local/custom-provider' } });
  await fireEvent.click(screen.getByRole('button', { name: 'Save provider' }));

  await waitFor(() => expect(createProvider).toHaveBeenCalledOnce());
  expect(createProvider).toHaveBeenCalledWith(
    expect.objectContaining({
      name: 'custom-driver',
      fields: expect.objectContaining({
        package: { op: 'replace', value: 'file:///local/custom-provider' },
      }),
    }),
  );
});
