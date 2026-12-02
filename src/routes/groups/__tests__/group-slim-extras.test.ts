import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterAll, beforeAll, expect, test, vi } from 'vitest';
import type { ConfigStore } from '$src/config/store.svelte.js';
import Harness from '$src/test-utils/harness.svelte';
import type { Group } from '$src/types/groups.js';
import type { ProviderSummary } from '$src/types/providers.js';
import GroupForm from '../GroupForm.svelte';

vi.mock('$app/navigation', () => ({ goto: vi.fn().mockResolvedValue(undefined) }));

const scrollIntoView = Object.getOwnPropertyDescriptor(HTMLElement.prototype, 'scrollIntoView');
beforeAll(() => {
  Object.defineProperty(HTMLElement.prototype, 'scrollIntoView', { configurable: true, value: vi.fn() });
});
afterAll(() => {
  if (scrollIntoView) Object.defineProperty(HTMLElement.prototype, 'scrollIntoView', scrollIntoView);
  else Reflect.deleteProperty(HTMLElement.prototype, 'scrollIntoView');
});

const catalog = [{ ref: 'acme/fast', providerId: 'acme', modelId: 'fast', name: 'Fast', isCustom: true, variants: [] }];

const slimGroup: Group = {
  id: 'slim-extras-1',
  name: 'Worker',
  description: '',
  type: 'slim',
  openCodeAgentOverrides: [],
  slimAgentOverrides: [{ agentName: 'reviewer', modelRef: 'acme/fast' }],
  omoAgentOverrides: null,
  omoCategoryMappings: null,
  isEnabled: true,
  updatedAt: '2026-01-01T00:00:00Z',
};

const config = (overrides: Partial<ConfigStore> = {}) =>
  ({
    preferences: { locale: 'en', defaultPlugin: 'slim' },
    providers: [
      {
        name: 'acme',
        package: null,
        hasApiKey: false,
        hasBaseUrl: false,
        hasPackage: false,
        hasHeaders: false,
        models: {},
      },
    ] satisfies ProviderSummary[],
    agents: [{ id: 'reviewer', source: 'builtin', system: 'slim' }],
    saving: false,
    formResetVersion: 0,
    catalogLoading: false,
    catalogModels: () => catalog,
    models: () => [],
    slimPresets: [
      {
        name: 'shared',
        config: {
          permission: { bash: { '*': 'allow' } },
          agents: { reviewer: { mode: 'primary', mcps: ['codegraph'] } },
        },
      },
    ],
    slimPresetsLoading: false,
    slimPresetsError: null,
    loadSlimPresets: vi.fn().mockResolvedValue(undefined),
    saveGroup: vi.fn().mockResolvedValue(undefined),
    ...overrides,
  }) as unknown as ConfigStore;

const mount = (store: ConfigStore) =>
  render(GroupForm, { group: slimGroup }, { wrapper: Harness, wrapperProps: { config: store } });

const previewText = () => screen.getByText(/"model"/).textContent ?? '';

test('Slim form ignores preset inheritance and saves only its own explicit config', async () => {
  const saveGroup = vi.fn().mockResolvedValue(undefined);

  render(
    GroupForm,
    {
      initialGroup: {
        name: 'Copied Worker',
        description: slimGroup.description,
        type: slimGroup.type,
        openCodeAgentOverrides: slimGroup.openCodeAgentOverrides,
        slimAgentOverrides: slimGroup.slimAgentOverrides,
        omoAgentOverrides: slimGroup.omoAgentOverrides,
        omoCategoryMappings: slimGroup.omoCategoryMappings,
        isEnabled: slimGroup.isEnabled,
      },
    },
    { wrapper: Harness, wrapperProps: { config: config({ saveGroup }) } },
  );

  // Preview reflects only the group's own binding, not the preset chain.
  await waitFor(() => expect(previewText()).toContain('acme/fast'));
  expect(previewText()).not.toContain('"bash"');
  expect(previewText()).not.toContain('codegraph');
  expect(previewText()).not.toContain('"mode"');

  await fireEvent.click(screen.getByRole('button', { name: 'Save group' }));
  await waitFor(() => expect(saveGroup).toHaveBeenCalledOnce());
  const saved = saveGroup.mock.calls[0]?.[0] as Record<string, unknown>;
  expect(saved['slimAgentConfig']).toBeUndefined();
});

test('agent-extras gear rejects invalid JSON then applies valid extras to preview and persistence', async () => {
  const saveGroup = vi.fn().mockResolvedValue(undefined);
  const store = config({ saveGroup });
  mount(store);

  await fireEvent.click(screen.getByRole('button', { name: 'Agent extras' }));
  const dialog = await screen.findByRole('dialog');
  expect(within(dialog).getByText('Extra config for reviewer')).toBeTruthy();
  const textarea = within(dialog).getByRole('textbox');

  await fireEvent.input(textarea, { target: { value: '{not json' } });
  await fireEvent.click(within(dialog).getByRole('button', { name: 'Apply' }));
  expect(within(screen.getByRole('dialog')).getByRole('alert').textContent).toContain('Invalid JSON object');

  await fireEvent.input(textarea, { target: { value: '{"temperature": 0.7, "maxSteps": 5}' } });
  await fireEvent.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Apply' }));
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());

  const preview = screen.getByText(/"temperature"/).textContent ?? '';
  expect(preview).toContain('"temperature"');
  expect(preview).toContain('0.7');

  await fireEvent.click(screen.getByRole('button', { name: 'Save group' }));
  await waitFor(() => expect(saveGroup).toHaveBeenCalledOnce());
  expect(saveGroup).toHaveBeenCalledWith(
    expect.objectContaining({
      slimAgentConfig: { reviewer: { temperature: 0.7, maxSteps: 5 } },
    }),
  );
});
