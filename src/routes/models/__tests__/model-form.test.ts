import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import type { ComponentProps } from 'svelte';
import { afterAll, beforeAll, expect, test, vi } from 'vitest';
import type { ConfigStore } from '$src/config/store.svelte.js';
import { toast } from '$src/shell/toast.svelte.js';
import Harness from '$src/test-utils/harness.svelte';
import type { ModelEditor, ModelFields, ModelRef, ModelSummary } from '$src/types/models.js';
import type { ProviderSummary } from '$src/types/providers.js';
import ModelForm from '../ModelForm.svelte';

vi.mock('$app/navigation', () => ({ goto: vi.fn().mockResolvedValue(undefined) }));
vi.mock('$src/shell/toast.svelte.js', () => ({ toast: vi.fn() }));

const scrollIntoView = Object.getOwnPropertyDescriptor(HTMLElement.prototype, 'scrollIntoView');

beforeAll(() => {
  Object.defineProperty(HTMLElement.prototype, 'scrollIntoView', { configurable: true, value: vi.fn() });
});
afterAll(() => {
  if (scrollIntoView) Object.defineProperty(HTMLElement.prototype, 'scrollIntoView', scrollIntoView);
  else Reflect.deleteProperty(HTMLElement.prototype, 'scrollIntoView');
});

/** First argument of the first recorded call: the assertions already prove the call happened. */
/** Argument `index` of the first recorded call: the assertions already prove the call happened. */
function firstCall<T>(spy: { mock: { calls: readonly unknown[][] } }, index = 0): T {
  const call = (spy.mock.calls as unknown as unknown[][])[0] as unknown[];
  return call[index] as T;
}

const provider: ProviderSummary = {
  name: 'example',
  package: null,
  hasPackage: false,
  hasApiKey: false,
  hasBaseUrl: false,
  hasHeaders: false,
  models: {},
};

// ModelSummary deliberately has no ref/provider_id: identity lives on ModelEditor and the route param.
const summary = (overrides: Partial<ModelSummary> = {}): ModelSummary => ({
  id: 'existing',
  name: 'existing',
  family: null,
  disabled: null,
  capabilities: null,
  cost: null,
  limit: null,
  has_settings: false,
  has_headers: false,
  has_variants: false,
  variants: [],
  ...overrides,
});

const editor = (overrides: Partial<ModelSummary> = {}): ModelEditor => ({
  summary: summary(overrides),
  revision: 'rev-1',
});

const config = (overrides: Record<string, unknown> = {}) =>
  ({
    preferences: { locale: 'en' },
    providers: [provider],
    agents: [],
    saving: false,
    formResetVersion: 0,
    catalogLoading: false,
    catalogModels: () => [],
    models: () => [],
    ...overrides,
  }) as unknown as ConfigStore;

type ModelFormProps = Omit<ComponentProps<typeof ModelForm>, 'onSaved'> & { onSaved?: () => Promise<void> };

const mount = (props: ModelFormProps, overrides: Record<string, unknown> = {}) =>
  render(
    ModelForm,
    { onSaved: vi.fn().mockResolvedValue(undefined), ...props },
    { wrapper: Harness, wrapperProps: { config: config(overrides) } },
  );

async function selectProvider() {
  await fireEvent.click(screen.getByRole('button', { name: 'Provider' }));
  await fireEvent.click(screen.getByRole('option', { name: 'example' }));
}

type SaveSpy = ModelFormProps['onSave'] & { mock: { calls: readonly unknown[][] } };

async function fillNewModel(onSave: ModelFormProps['onSave']) {
  mount({ mode: 'new', providers: [provider], onSave, onSaved: vi.fn().mockResolvedValue(undefined) });
  await selectProvider();
  await fireEvent.input(screen.getByRole('textbox', { name: 'Model ID' }), { target: { value: 'model-a' } });
  await fireEvent.click(screen.getByRole('button', { name: 'Save model' }));
  await waitFor(() => expect(onSave).toHaveBeenCalledOnce());
  return firstCall<ModelFields>(onSave as SaveSpy, 2);
}

test('new model requires an ID before saving', async () => {
  const onSave = vi.fn();

  mount({ mode: 'new', providers: [provider], onSave });
  await selectProvider();

  await fireEvent.click(screen.getByRole('button', { name: 'Save model' }));

  expect(onSave).not.toHaveBeenCalled();
  expect(screen.getByRole('textbox', { name: 'Model ID' }).getAttribute('required')).not.toBeNull();
});

test('invalid model token limits block saving and show a field error', async () => {
  const onSave = vi.fn();

  mount({ mode: 'new', providers: [provider], onSave });
  await selectProvider();
  await fireEvent.input(screen.getByRole('textbox', { name: 'Model ID' }), { target: { value: 'model-a' } });
  await fireEvent.input(screen.getByRole('combobox', { name: 'Context' }), { target: { value: '-1' } });

  await fireEvent.click(screen.getByRole('button', { name: 'Save model' }));

  expect(onSave).not.toHaveBeenCalled();
  await waitFor(() =>
    expect(screen.getByRole('combobox', { name: 'Context' }).getAttribute('aria-invalid')).toBe('true'),
  );
  expect(screen.getAllByRole('alert').some((alert) => alert.textContent?.includes('non-negative whole number'))).toBe(
    true,
  );
});

test('new model sends typed field operations and omits untouched sections', async () => {
  const onSave = vi.fn().mockResolvedValue(editor());
  const { container } = mount({
    mode: 'new',
    providers: [provider],
    onSave,
    onSaved: vi.fn().mockResolvedValue(undefined),
  });

  await selectProvider();
  await fireEvent.input(screen.getByRole('textbox', { name: 'Model ID' }), { target: { value: '  model-a  ' } });
  await fireEvent.input(screen.getByRole('textbox', { name: 'Family' }), { target: { value: '  family-a  ' } });
  await fireEvent.input(container.querySelector('#model-settings') as HTMLTextAreaElement, {
    target: { value: '{"temperature":0.5}' },
  });
  await fireEvent.input(container.querySelector('#model-headers') as HTMLTextAreaElement, {
    target: { value: '{"x-test":"yes"}' },
  });
  await fireEvent.click(screen.getByRole('button', { name: 'Add variant' }));
  await fireEvent.input(screen.getByRole('textbox', { name: 'Variant name' }), { target: { value: '  fast  ' } });
  await fireEvent.input(screen.getByRole('textbox', { name: 'Variant options JSON' }), {
    target: { value: '{"settings":{"temperature":0.2}}' },
  });

  await fireEvent.click(screen.getByRole('button', { name: 'Save model' }));

  await waitFor(() => expect(onSave).toHaveBeenCalledOnce());
  expect(onSave).toHaveBeenCalledWith('example', 'model-a', {
    family: { op: 'replace', value: 'family-a' },
    capabilities: {
      op: 'replace',
      value: { tools: true, input: ['text', 'image', 'pdf'], output: ['text', 'image', 'pdf'] },
    },
    settings: { op: 'replace', value: { temperature: 0.5 } },
    headers: { op: 'replace', value: { 'x-test': 'yes' } },
    variants: { op: 'replace', value: [{ id: 'fast', settings: { temperature: 0.2 } }] },
  });
});

test('creating a model never emits clear operations for untouched optional blocks', async () => {
  const fields = await fillNewModel(vi.fn().mockResolvedValue(editor()));

  // Creation sends only what the user filled in; untouched blocks stay absent rather than becoming clears.
  expect(Object.values(fields).some((operation) => (operation as { op: string }).op === 'clear')).toBe(false);
  expect(fields.disabled).toBeUndefined();
  expect(fields.cost).toBeUndefined();
  expect(fields.limit).toBeUndefined();
});

test('editing a model loads saved summary fields and sends edit-only changes', async () => {
  const onSave = vi.fn().mockResolvedValue(editor());
  const initial = editor({
    id: 'existing',
    family: 'old-family',
    has_variants: true,
    variants: [{ id: 'balanced' }],
  });

  mount({
    mode: 'edit',
    editor: initial,
    sourceRef: 'example/existing' as ModelRef,
    defaultProviderId: 'example',
    onSave,
    onSaved: vi.fn().mockResolvedValue(undefined),
  });

  await waitFor(() =>
    expect((screen.getByRole('textbox', { name: 'Family' }) as HTMLInputElement).value).toBe('old-family'),
  );
  expect((screen.getByRole('textbox', { name: 'Model ID' }) as HTMLInputElement).disabled).toBe(false);
  // Variant payloads are not in the summary; the section must be loaded explicitly.
  expect(screen.queryByRole('textbox', { name: 'Variant name' })).toBeNull();

  await fireEvent.input(screen.getByRole('textbox', { name: 'Family' }), { target: { value: '  updated  ' } });
  await fireEvent.click(screen.getByRole('button', { name: 'Save model' }));

  await waitFor(() => expect(onSave).toHaveBeenCalledOnce());
  expect(onSave).toHaveBeenCalledWith('example', 'existing', { family: { op: 'replace', value: 'updated' } });
});

test('editing an explicit empty capabilities block preserves its false tools value', async () => {
  const onSave = vi.fn().mockResolvedValue(editor());
  const initial = editor({ capabilities: { tools: false } });

  mount({
    mode: 'edit',
    editor: initial,
    sourceRef: 'example/existing' as ModelRef,
    defaultProviderId: 'example',
    onSave,
    onSaved: vi.fn().mockResolvedValue(undefined),
  });
  await fireEvent.click(screen.getByRole('button', { name: 'Save model' }));

  await waitFor(() => expect(onSave).toHaveBeenCalledOnce());
  // An untouched capabilities block is preserved, including its explicit false tools value.
  expect(onSave).toHaveBeenCalledWith('example', 'existing', {});
});

test('summary limit.input null renders empty while cost and limit siblings keep 0', async () => {
  const initial = editor({
    cost: { input: 0, output: 0, cache: { read: 0, write: 0 } },
    limit: { context: 0, output: 0, input: null },
  });

  mount({
    mode: 'edit',
    editor: initial,
    sourceRef: 'example/existing' as ModelRef,
    defaultProviderId: 'example',
    onSave: vi.fn(),
  });

  expect((screen.getByRole('combobox', { name: 'Input' }) as HTMLInputElement).value).toBe('');
  expect((screen.getByRole('spinbutton', { name: 'Input' }) as HTMLInputElement).value).toBe('0');
  expect((screen.getByRole('combobox', { name: 'Context' }) as HTMLInputElement).value).toBe('0');
});

test('editing a model with multiline variant json and backend-shaped nullable fields saves successfully', async () => {
  const onSave = vi.fn().mockResolvedValue(editor());
  const multilineVariantJson = `{\n  "settings": {\n    "reasoningEffort": "high"\n  }\n}`;
  const initial = editor({
    id: 'backend-variant-model',
    family: 'custom-family',
    capabilities: { tools: true },
    cost: { input: 0, output: 0 },
    limit: { context: 128000, output: 4096 },
    has_variants: true,
    variants: [{ id: 'high' }],
  });

  const config = {
    preferences: { locale: 'en' },
    providers: [provider],
    saving: false,
    savingFlag: false,
    getModelSection: vi.fn().mockResolvedValue([{ id: 'high', settings: { reasoningEffort: 'high' } }]),
    models: () => [],
    catalogModels: () => [],
  } as unknown as ConfigStore;

  render(
    ModelForm,
    {
      mode: 'edit',
      editor: initial,
      sourceRef: 'example/backend-variant-model' as ModelRef,
      defaultProviderId: 'example',
      onSave,
      onSaved: vi.fn().mockResolvedValue(undefined),
    },
    { wrapper: Harness, wrapperProps: { config } },
  );

  await fireEvent.click(screen.getByRole('button', { name: 'Load existing Variants' }));
  await waitFor(() =>
    expect((screen.getByRole('textbox', { name: 'Variant name' }) as HTMLInputElement).value).toBe('high'),
  );

  await fireEvent.click(screen.getByRole('button', { name: 'Add variant' }));
  await fireEvent.input(screen.getAllByRole('textbox', { name: 'Variant name' })[0] as HTMLElement, {
    target: { value: 'copy' },
  });
  await fireEvent.input(screen.getAllByRole('textbox', { name: 'Variant options JSON' })[0] as HTMLElement, {
    target: { value: multilineVariantJson },
  });
  await fireEvent.click(screen.getByRole('button', { name: 'Save model' }));

  await waitFor(() => expect(onSave).toHaveBeenCalledOnce());
  expect(onSave).toHaveBeenCalledWith('example', 'backend-variant-model', {
    variants: { op: 'replace', value: [{ id: 'copy', settings: { reasoningEffort: 'high' } }] },
  });
});

test('invalid Options JSON errors only its own field and does not blame valid variant', async () => {
  const onSave = vi.fn();
  const initial = editor({ has_settings: true, has_variants: true });

  const { container } = mount({
    mode: 'edit',
    editor: initial,
    sourceRef: 'example/existing' as ModelRef,
    defaultProviderId: 'example',
    onSave,
  });

  await waitFor(() => expect(screen.getByRole('button', { name: 'Load existing Options' })).not.toBeNull());
  const settingsArea = container.querySelector('#model-settings') as HTMLTextAreaElement;
  await fireEvent.input(settingsArea, { target: { value: '{invalid_json' } });

  await fireEvent.click(screen.getByRole('button', { name: 'Save model' }));

  expect(onSave).not.toHaveBeenCalled();
  await waitFor(() => {
    const settingsError = document.getElementById('model-settings-error');
    expect(settingsError).not.toBeNull();
    expect(settingsError?.textContent).toContain('valid JSON object');
  });
  expect(document.getElementById('variant-0-error')).toBeNull();
});

test('saving a model keeps nested null in settings and omits untouched blocks', async () => {
  const onSave = vi.fn().mockResolvedValue(editor());
  const initial = editor({
    id: 'backend-model',
    has_settings: true,
    cost: { input: 0, output: 0 },
    limit: { context: 128000, output: 4096, input: null },
  });

  const config = {
    preferences: { locale: 'en' },
    providers: [provider],
    saving: false,
    getModelSection: vi.fn().mockResolvedValue({ reasoning: null, temperature: 0 }),
    models: () => [],
    catalogModels: () => [],
  } as unknown as ConfigStore;

  render(
    ModelForm,
    {
      mode: 'edit',
      editor: initial,
      sourceRef: 'example/backend-model' as ModelRef,
      defaultProviderId: 'example',
      onSave,
      onSaved: vi.fn().mockResolvedValue(undefined),
    },
    { wrapper: Harness, wrapperProps: { config } },
  );

  await fireEvent.click(screen.getByRole('button', { name: 'Load existing Options' }));

  const settingsEl = await waitFor(() => {
    const element = screen.getByRole('textbox', { name: 'Options' }) as HTMLTextAreaElement;
    expect(element.value).toContain('"reasoning": null');
    return element;
  });
  expect(settingsEl.value).toContain('"temperature": 0');
  expect((screen.getByRole('combobox', { name: 'Input' }) as HTMLInputElement).value).toBe('');

  await fireEvent.click(screen.getByRole('button', { name: 'Save model' }));

  await waitFor(() => expect(onSave).toHaveBeenCalledOnce());
  // Loading is read-only: the untouched section stays preserved rather than being rewritten verbatim.
  expect(onSave).toHaveBeenCalledWith('example', 'backend-model', {});
});

test('a model update never sends a section the user did not load or edit', async () => {
  const onSave = vi.fn().mockResolvedValue(editor());
  const initial = editor({ has_settings: true, has_headers: true, has_variants: true });

  mount({
    mode: 'edit',
    editor: initial,
    sourceRef: 'example/existing' as ModelRef,
    defaultProviderId: 'example',
    onSave,
  });
  await fireEvent.input(screen.getByRole('textbox', { name: 'Family' }), { target: { value: 'f' } });
  await fireEvent.click(screen.getByRole('button', { name: 'Save model' }));

  await waitFor(() => expect(onSave).toHaveBeenCalledOnce());
  const fields = firstCall<ModelFields>(onSave, 2);
  expect(fields.settings).toBeUndefined();
  expect(fields.headers).toBeUndefined();
  expect(fields.variants).toBeUndefined();
});

test('clearing a loaded section sends an explicit clear operation', async () => {
  const onSave = vi.fn().mockResolvedValue(editor());
  const initial = editor({ has_settings: true });

  const config = {
    preferences: { locale: 'en' },
    providers: [provider],
    saving: false,
    getModelSection: vi.fn().mockResolvedValue({ temperature: 1 }),
    models: () => [],
    catalogModels: () => [],
  } as unknown as ConfigStore;

  render(
    ModelForm,
    {
      mode: 'edit',
      editor: initial,
      sourceRef: 'example/existing' as ModelRef,
      defaultProviderId: 'example',
      onSave,
      onSaved: vi.fn().mockResolvedValue(undefined),
    },
    { wrapper: Harness, wrapperProps: { config } },
  );

  await fireEvent.click(screen.getByRole('button', { name: 'Clear Options' }));
  await fireEvent.click(screen.getByRole('button', { name: 'Save model' }));

  await waitFor(() => expect(onSave).toHaveBeenCalledOnce());
  expect(firstCall<ModelFields>(onSave, 2).settings).toEqual({ op: 'clear' });
});

test('clearing an existing variant name blocks the save instead of silently dropping the row', async () => {
  const onSave = vi.fn().mockResolvedValue(editor());
  const initial = editor({ has_variants: true, variants: [{ id: 'balanced' }] });

  const getModelSection = vi.fn().mockResolvedValue([{ id: 'balanced', body: { speed: 1 } }]);

  mount(
    {
      mode: 'edit',
      editor: initial,
      sourceRef: 'example/existing' as ModelRef,
      defaultProviderId: 'example',
      onSave,
    },
    { getModelSection },
  );
  await fireEvent.click(screen.getByRole('button', { name: 'Load existing Variants' }));
  await waitFor(() => expect(screen.queryByRole('textbox', { name: 'Variant name' })).not.toBeNull());
  expect((screen.getByRole('textbox', { name: 'Variant name' }) as HTMLInputElement).value).toBe('balanced');

  // A loaded row carries a payload, so blanking its name is a real deletion attempt, not an empty leftover row.
  await fireEvent.input(screen.getByRole('textbox', { name: 'Variant name' }), { target: { value: '   ' } });
  await fireEvent.click(screen.getByRole('button', { name: 'Save model' }));

  expect(onSave).not.toHaveBeenCalled();
  await waitFor(() =>
    expect(screen.getByRole('textbox', { name: 'Variant name' }).getAttribute('aria-invalid')).toBe('true'),
  );
});

test('a new blank variant row is ignored rather than blocking the save', async () => {
  const onSave = vi.fn().mockResolvedValue(editor());

  mount({
    mode: 'new',
    providers: [provider],
    onSave,
    onSaved: vi.fn().mockResolvedValue(undefined),
  });
  await fireEvent.click(screen.getByRole('button', { name: 'Provider' }));
  await fireEvent.click(screen.getByRole('option', { name: 'example' }));
  await fireEvent.input(screen.getByRole('textbox', { name: 'Model ID' }), { target: { value: 'model-a' } });
  await fireEvent.click(screen.getByRole('button', { name: 'Add variant' }));
  // Leftover empty row from Add variant: no name and no payload.
  await fireEvent.click(screen.getByRole('button', { name: 'Save model' }));

  await waitFor(() => expect(onSave).toHaveBeenCalledOnce());
  // The empty added row is dropped; the explicit variants intent still carries the resulting empty list.
  expect(firstCall<ModelFields>(onSave, 2).variants).toEqual({ op: 'replace', value: [] });
});

test('unloaded runtime sections stay preserved even when the summary reports them present', async () => {
  const onSave = vi.fn().mockResolvedValue(editor());
  const getModelSection = vi.fn().mockResolvedValue({ temperature: 1 });
  const initial = editor({ has_settings: true, has_headers: true, has_variants: true });

  mount(
    {
      mode: 'edit',
      editor: initial,
      sourceRef: 'example/existing' as ModelRef,
      defaultProviderId: 'example',
      onSave,
    },
    { getModelSection },
  );

  // has_* flags only advertise presence; the payloads stay behind an explicit section read.
  expect(screen.queryByRole('textbox', { name: 'Variant name' })).toBeNull();
  await fireEvent.input(screen.getByRole('textbox', { name: 'Family' }), { target: { value: 'touched' } });
  await fireEvent.click(screen.getByRole('button', { name: 'Save model' }));

  await waitFor(() => expect(onSave).toHaveBeenCalledOnce());
  const fields = firstCall<ModelFields>(onSave, 2);
  expect(fields.family).toEqual({ op: 'replace', value: 'touched' });
  // Never loaded means never written: no section read, no replace, and crucially no clear.
  expect(getModelSection).not.toHaveBeenCalled();
  for (const section of ['settings', 'headers', 'variants'] as const) expect(fields[section]).toBeUndefined();
});

test('an unconfirmed save keeps the draft and refuses to resubmit', async () => {
  const onSave = vi.fn().mockRejectedValue({ code: 'configuration_failed', outcome: { disposition: 'unknown' } });
  const initial = editor();

  mount({
    mode: 'edit',
    editor: initial,
    sourceRef: 'example/existing' as ModelRef,
    defaultProviderId: 'example',
    onSave,
    onSaved: vi.fn().mockResolvedValue(undefined),
  });
  await fireEvent.input(screen.getByRole('textbox', { name: 'Family' }), { target: { value: 'draft-family' } });
  await fireEvent.click(screen.getByRole('button', { name: 'Save model' }));

  await waitFor(() =>
    expect(toast).toHaveBeenCalledWith(
      expect.objectContaining({ variant: 'error', description: expect.stringContaining('could not be confirmed') }),
    ),
  );
  expect(onSave).toHaveBeenCalledOnce();
  expect((screen.getByRole('textbox', { name: 'Family' }) as HTMLInputElement).value).toBe('draft-family');
  expect(screen.getByRole('alert').textContent).toContain('could not be confirmed');
  expect(screen.getByRole('button', { name: 'Save model' }).hasAttribute('disabled')).toBe(true);

  await fireEvent.click(screen.getByRole('button', { name: 'Save model' }));
  expect(onSave).toHaveBeenCalledOnce();
  expect(toast).toHaveBeenCalledWith(
    expect.objectContaining({ variant: 'error', description: expect.stringContaining('could not be confirmed') }),
  );
});

test.each(['not_applied', 'not_dispatched'] as const)(
  'a %s save keeps the draft and stays resubmittable',
  async (disposition) => {
    const onSave = vi
      .fn()
      .mockRejectedValueOnce({ code: 'configuration_failed', outcome: { disposition } })
      .mockResolvedValueOnce(editor());
    const onSaved = vi.fn().mockResolvedValue(undefined);

    mount({
      mode: 'edit',
      editor: editor(),
      sourceRef: 'example/existing' as ModelRef,
      defaultProviderId: 'example',
      onSave,
      onSaved,
    });
    await fireEvent.input(screen.getByRole('textbox', { name: 'Family' }), { target: { value: 'draft-family' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Save model' }));

    await waitFor(() => expect(onSave).toHaveBeenCalledOnce());
    // Nothing was written, so this is a plain retryable failure rather than an uncertain outcome.
    expect((screen.getByRole('textbox', { name: 'Family' }) as HTMLInputElement).value).toBe('draft-family');
    expect(screen.queryByText(/could not be confirmed/i)).toBeNull();
    expect(toast).toHaveBeenCalledWith(
      expect.objectContaining({ variant: 'error', description: expect.stringContaining('Save failed') }),
    );
    expect(screen.getByRole('button', { name: 'Save model' }).hasAttribute('disabled')).toBe(false);

    // The form allows the retry that the blocked path forbids.
    await fireEvent.click(screen.getByRole('button', { name: 'Save model' }));
    await waitFor(() => expect(onSave).toHaveBeenCalledTimes(2));
    await waitFor(() => expect(onSaved).toHaveBeenCalledOnce());
  },
);

test('an applied-but-reported-failed save clears the draft and reports success', async () => {
  const onSave = vi.fn().mockRejectedValue({ code: 'configuration_failed', outcome: { disposition: 'applied' } });
  const onSaved = vi.fn().mockResolvedValue(undefined);
  const initial = editor();

  mount({
    mode: 'edit',
    editor: initial,
    sourceRef: 'example/existing' as ModelRef,
    defaultProviderId: 'example',
    onSave,
    onSaved,
  });
  await fireEvent.input(screen.getByRole('textbox', { name: 'Family' }), { target: { value: 'applied-family' } });
  await fireEvent.click(screen.getByRole('button', { name: 'Save model' }));

  await waitFor(() => expect(onSaved).toHaveBeenCalledOnce());
  expect(screen.queryByRole('alert')).toBeNull();
});

test('editing a model keeps the ID as the rename handle', async () => {
  const onSave = vi.fn().mockResolvedValue(editor());
  const initial = editor({ id: 'existing' });
  mount({
    mode: 'edit',
    editor: initial,
    sourceRef: 'example/existing' as ModelRef,
    defaultProviderId: 'example',
    onSave,
    onSaved: vi.fn().mockResolvedValue(undefined),
  });

  await waitFor(() =>
    expect((screen.getByRole('textbox', { name: 'Model ID' }) as HTMLInputElement).value).toBe('existing'),
  );
  expect((screen.getByRole('textbox', { name: 'Model ID' }) as HTMLInputElement).disabled).toBe(false);

  await fireEvent.input(screen.getByRole('textbox', { name: 'Model ID' }), { target: { value: 'renamed' } });
  await fireEvent.click(screen.getByRole('button', { name: 'Save model' }));

  await waitFor(() => expect(onSave).toHaveBeenCalledOnce());
  // Route receives the new ID as the second argument so it can request a rename.
  expect(onSave).toHaveBeenCalledWith('example', 'renamed', expect.anything());
});

test('new mode hides partial-update intent actions and hints while edit and copy expose mode-appropriate labels', () => {
  const newView = mount({ mode: 'new', providers: [provider], onSave: vi.fn() });

  expect(screen.queryByRole('button', { name: /^Clear / })).toBeNull();
  expect(screen.queryByRole('button', { name: 'Keep existing' })).toBeNull();
  expect(screen.queryByRole('button', { name: 'Discard changes' })).toBeNull();
  expect(screen.queryByText(/Editing replaces this section/)).toBeNull();
  newView.unmount();

  const editView = mount({
    mode: 'edit',
    editor: editor(),
    sourceRef: 'example/existing' as ModelRef,
    defaultProviderId: 'example',
    onSave: vi.fn(),
  });

  expect(screen.getByRole('button', { name: 'Clear Options' })).toBeTruthy();
  expect(screen.getByRole('button', { name: 'Clear Headers' })).toBeTruthy();
  expect(screen.getByRole('button', { name: 'Clear Variants' })).toBeTruthy();
  expect(screen.getAllByRole('button', { name: 'Keep existing' }).length).toBeGreaterThan(0);
  expect(screen.queryByRole('button', { name: 'Discard changes' })).toBeNull();
  editView.unmount();

  mount({
    mode: 'copy',
    providers: [provider],
    editor: editor(),
    sourceRef: 'example/existing' as ModelRef,
    defaultProviderId: 'example',
    initialId: 'existing-copy',
    onSave: vi.fn(),
  });

  expect(screen.getByRole('button', { name: 'Clear Options' })).toBeTruthy();
  expect(screen.getAllByRole('button', { name: 'Discard changes' }).length).toBeGreaterThan(0);
  expect(screen.queryByRole('button', { name: 'Keep existing' })).toBeNull();
});

test('model-enabled switch uses positive polarity in new and edit modes', async () => {
  const onNewSave = vi.fn().mockResolvedValue(editor());
  const newView = mount({ mode: 'new', providers: [provider], onSave: onNewSave });

  await selectProvider();
  await fireEvent.input(screen.getByRole('textbox', { name: 'Model ID' }), { target: { value: 'toggle-model' } });

  const newEnabled = screen.getByRole('checkbox', { name: 'Enabled' }) as HTMLInputElement;

  expect(newEnabled.id).toBe('model-enabled');
  expect(newEnabled.checked).toBe(true);
  await fireEvent.click(newEnabled);
  expect(newEnabled.checked).toBe(false);
  await fireEvent.click(screen.getByRole('button', { name: 'Save model' }));

  await waitFor(() => expect(onNewSave).toHaveBeenCalledOnce());
  expect(firstCall<ModelFields>(onNewSave, 2).disabled).toEqual({ op: 'replace', value: true });
  newView.unmount();

  const onEditSave = vi.fn().mockResolvedValue(editor({ disabled: false }));
  mount({
    mode: 'edit',
    editor: editor({ disabled: true }),
    sourceRef: 'example/existing' as ModelRef,
    defaultProviderId: 'example',
    onSave: onEditSave,
  });

  const editEnabled = screen.getByRole('checkbox', { name: 'Enabled' }) as HTMLInputElement;

  await waitFor(() => expect(editEnabled.checked).toBe(false));
  await fireEvent.click(editEnabled);
  expect(editEnabled.checked).toBe(true);
  await fireEvent.click(screen.getByRole('button', { name: 'Save model' }));

  await waitFor(() => expect(onEditSave).toHaveBeenCalledOnce());
  expect(firstCall<ModelFields>(onEditSave, 2).disabled).toEqual({ op: 'replace', value: false });
});
