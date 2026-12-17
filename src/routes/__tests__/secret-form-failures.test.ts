import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterAll, beforeAll, beforeEach, expect, test, vi } from 'vitest';
import type { CommandAdapter } from '$src/config/adapter.js';
import { type ConfigStore, createConfigStore } from '$src/config/store.svelte.js';
import Harness from '$src/test-utils/harness.svelte';
import type { ProviderDef, ProviderSection } from '$src/types/providers.js';
import EditModelPage from '../models/[id]/edit/+page.svelte';
import NewModelPage from '../models/new/+page.svelte';
import EditProviderPage from '../providers/[id]/edit/+page.svelte';
import NewProviderPage from '../providers/new/+page.svelte';

const { goto, toast, page } = vi.hoisted(() => ({
  goto: vi.fn().mockResolvedValue(undefined),
  toast: vi.fn(),
  page: { params: { id: 'example' }, url: new URL('http://localhost/models/new') },
}));

vi.mock('$app/navigation', () => ({ goto }));
vi.mock('$app/state', () => ({ page }));
vi.mock('$src/shell/toast.svelte.js', () => ({ toast }));

const errorCanary = 'private-error-message-canary';
const detailCanary = 'private-error-detail-canary';
const provider: ProviderDef = {
  name: 'example',
  package: '@opencode/ai/providers/openai',
  settings: { apiKey: 'saved-key', baseURL: 'https://saved.example.com' },
  headers: { Authorization: 'saved-provider-header' },
  models: {},
};

const providerEditor = () => ({
  summary: {
    name: 'example',
    // The summary only reports package presence; the value stays backend-side unless explicitly loaded.
    package: null,
    hasPackage: true,
    hasApiKey: true,
    hasBaseUrl: true,
    hasHeaders: true,
    models: {},
  },
  revision: 'rev-1',
});

const modelEditor = () => ({
  summary: {
    id: 'existing',
    ref: 'example/existing',
    provider_id: 'example',
    name: 'existing',
    family: null,
    disabled: null,
    capabilities: null,
    cost: null,
    limit: null,
    has_settings: true,
    has_headers: true,
    has_variants: true,
    variants: [{ id: 'fast' }],
  },
  revision: 'rev-model-1',
});

const scrollIntoView = Object.getOwnPropertyDescriptor(HTMLElement.prototype, 'scrollIntoView');

beforeAll(() => {
  Object.defineProperty(HTMLElement.prototype, 'scrollIntoView', { configurable: true, value: vi.fn() });
});

afterAll(() => {
  if (scrollIntoView) Object.defineProperty(HTMLElement.prototype, 'scrollIntoView', scrollIntoView);
  else Reflect.deleteProperty(HTMLElement.prototype, 'scrollIntoView');
});

beforeEach(() => {
  cleanup();
  goto.mockReset();
  toast.mockReset();
  page.params.id = 'example';
});

/** First argument of the first recorded call: the assertions already prove the call happened. */
/** Argument `index` of the first recorded call: the assertions already prove the call happened. */
function firstCall<T>(spy: { mock: { calls: unknown[][] } }, index = 0): T {
  const call = (spy.mock.calls as unknown as unknown[][])[0] as unknown[];
  return call[index] as T;
}

async function failingStore() {
  const write = vi.fn().mockRejectedValue(
    Object.assign(new Error(errorCanary), {
      code: 'configuration_failed',
      detail: { apiKey: detailCanary },
    }),
  );
  const adapter = {
    loadAppState: vi.fn().mockResolvedValue({
      // The backend answers /state with provider summaries, so no credential ever
      // travels in this payload. Saved values reach the form through
      // getProviderSection instead.
      providers: [structuredClone(providerEditor().summary)],
      agents: [],
      groups: [],
      preferences: { locale: 'en', theme: 'dark' },
    }),
    createProviderFields: write,
    updateProviderFields: write,
    createModelFields: write,
    updateModelFields: write,
    getProviderEditor: vi.fn().mockResolvedValue(providerEditor()),
    getModelEditor: vi.fn().mockResolvedValue(modelEditor()),
    getProviderSection: vi.fn((_id: string, _revision: string, section: ProviderSection) =>
      Promise.resolve(
        {
          package: provider.package,
          base_url: provider.settings?.baseURL,
          api_key: provider.settings?.apiKey,
          headers: provider.headers,
        }[section] ?? null,
      ),
    ),
    getModelSection: vi.fn(),
  };
  const config = createConfigStore(adapter as unknown as CommandAdapter, false, false);
  await config.refresh(true);
  return { config, write, adapter };
}

function expectPrivateFailure(config: ConfigStore, operation: string, secrets: string[]) {
  expect(config.error).toEqual({
    code: 'configuration_failed',
    message: 'Configuration operation failed. Review the draft in the original form and retry.',
  });
  expect(config.draftRecovery).toEqual({ operation, payload: null, error: config.error, conflict: false });
  expect(config.saving).toBe(false);
  const exposed = JSON.stringify([config.error, config.draftRecovery, config.providers, toast.mock.calls]);
  for (const secret of [errorCanary, detailCanary, ...secrets]) expect(exposed).not.toContain(secret);
  expect(document.body.textContent).not.toContain(errorCanary);
}

test.each(['new', 'edit'] as const)('%s provider keeps failed credentials local until unmount', async (mode) => {
  const { config, write } = await failingStore();
  const operation = mode === 'new' ? 'createProvider' : 'updateProvider';
  const mounted =
    mode === 'new'
      ? render(NewProviderPage, {}, { wrapper: Harness, wrapperProps: { config } })
      : render(EditProviderPage, {}, { wrapper: Harness, wrapperProps: { config } });
  const key = 'unsaved-provider-api-key-canary';
  const header = 'unsaved-provider-header-canary';
  const headers = JSON.stringify({ Authorization: header });

  if (mode === 'new') {
    await fireEvent.input(screen.getByRole('textbox', { name: 'Name' }), { target: { value: 'example' } });
    await fireEvent.input(screen.getByRole('combobox', { name: 'Adapter package' }), {
      target: { value: provider.package },
    });
  } else {
    await screen.findByRole('textbox', { name: /Name/ });
  }
  await fireEvent.input(screen.getByLabelText('API key'), { target: { value: key } });
  await fireEvent.input(screen.getByRole('textbox', { name: 'Headers' }), { target: { value: headers } });
  await fireEvent.click(screen.getByRole('button', { name: mode === 'new' ? 'Save provider' : 'Save changes' }));

  await waitFor(() => expect(config.draftRecovery?.operation).toBe(operation));
  expect(write).toHaveBeenCalledOnce();
  const fields = firstCall<{ fields: Record<string, unknown> }>(write).fields;
  expect(fields).toEqual({
    ...(mode === 'new' ? { package: { op: 'replace', value: provider.package } } : {}),
    apiKey: { op: 'replace', value: key },
    headers: { op: 'replace', value: { Authorization: header } },
  });
  // Sections the user never touched are never sent as clears.
  expect(Object.values(fields).some((operation) => (operation as { op: string }).op === 'clear')).toBe(false);
  // After a failed save, credentials stay in the mounted form and out of shared state.
  expect(screen.getByLabelText<HTMLInputElement>('API key').value).toBe(key);
  expect(screen.getByRole<HTMLTextAreaElement>('textbox', { name: 'Headers' }).value).toBe(headers);
  expectPrivateFailure(config, operation, [key, header, 'saved-key', 'saved-provider-header']);

  mounted.unmount();
  expectPrivateFailure(config, operation, [key, header]);
  expect(screen.queryByDisplayValue(key)).toBeNull();
});

test.each(['new', 'edit'] as const)('%s model keeps failed secrets local until unmount', async (mode) => {
  const { config, write, adapter } = await failingStore();
  const operation = mode === 'new' ? 'createModel' : 'updateModel';
  page.params.id = encodeURIComponent('example/existing');
  adapter.getModelSection.mockImplementation((_ref: unknown, _revision: string, section: string) =>
    Promise.resolve(
      section === 'settings'
        ? { token: 'saved-model-token' }
        : section === 'headers'
          ? { Authorization: 'saved-model-header' }
          : [{ id: 'fast', settings: { token: 'saved-variant-token' } }],
    ),
  );
  const token = 'unsaved-model-settings-canary';
  const header = 'unsaved-model-header-canary';
  const variantToken = 'unsaved-model-variant-canary';
  const settings = JSON.stringify({ token });
  const headers = JSON.stringify({ Authorization: header });
  const variant = JSON.stringify({ settings: { token: variantToken } });
  const mounted =
    mode === 'new'
      ? render(NewModelPage, {}, { wrapper: Harness, wrapperProps: { config } })
      : render(EditModelPage, {}, { wrapper: Harness, wrapperProps: { config } });

  if (mode === 'new') {
    await fireEvent.click(screen.getByRole('button', { name: 'Provider' }));
    await fireEvent.click(screen.getByRole('option', { name: 'example' }));
    await fireEvent.input(screen.getByRole('textbox', { name: 'Model ID' }), { target: { value: 'existing' } });
  } else {
    await screen.findByRole('textbox', { name: 'Model ID' });
  }
  await fireEvent.input(screen.getByRole('textbox', { name: 'Options' }), { target: { value: settings } });
  await fireEvent.input(screen.getByRole('textbox', { name: 'Headers' }), { target: { value: headers } });
  await fireEvent.click(screen.getByRole('button', { name: 'Add variant' }));
  await fireEvent.input(screen.getByRole('textbox', { name: 'Variant name' }), { target: { value: 'fast' } });
  await fireEvent.input(screen.getByRole('textbox', { name: 'Variant options JSON' }), { target: { value: variant } });
  await fireEvent.click(screen.getByRole('button', { name: mode === 'new' ? 'Save model' : 'Save changes' }));

  await waitFor(() => expect(config.draftRecovery?.operation).toBe(operation));
  expect(write).toHaveBeenCalledOnce();
  expect(write).toHaveBeenCalledWith(
    expect.objectContaining({
      fields: expect.objectContaining({
        settings: { op: 'replace', value: { token } },
        headers: { op: 'replace', value: { Authorization: header } },
        variants: { op: 'replace', value: [{ id: 'fast', settings: { token: variantToken } }] },
      }),
    }),
  );
  expect(screen.getByRole('textbox', { name: 'Options' }).textContent).toBe('');
  expect(screen.getByRole('textbox', { name: 'Headers' }).textContent).toBe('');
  expect(screen.getByRole('textbox', { name: 'Variant options JSON' }).textContent).toBe('');
  expectPrivateFailure(config, operation, [token, header, variantToken]);

  mounted.unmount();
  expectPrivateFailure(config, operation, [token, header, variantToken]);
  for (const secret of [token, header, variantToken]) expect(document.body.textContent).not.toContain(secret);
});
