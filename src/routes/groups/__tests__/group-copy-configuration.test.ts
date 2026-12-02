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

const catalog = [
  {
    ref: 'acme/fast',
    providerId: 'acme',
    modelId: 'fast',
    name: 'Fast',
    isCustom: true,
    variants: [{ id: 'fast-v' }],
  },
];

const sourceGroup: Group = {
  id: 'source-1',
  name: 'Source Lane',
  description: 'source description',
  type: 'slim',
  openCodeAgentOverrides: [],
  slimAgentOverrides: [{ agentName: 'reviewer', modelRef: 'acme/fast', variant: 'fast-v' }],
  omoAgentOverrides: null,
  omoCategoryMappings: null,
  slimAgentConfig: { reviewer: { temperature: 0.4, mcps: ['codegraph'] } },
  isEnabled: true,
  updatedAt: '2026-01-01T00:00:00Z',
};

const config = (overrides: Partial<ConfigStore> = {}) =>
  ({
    preferences: { locale: 'en', defaultPlugin: 'slim' },
    locale: 'en',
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
    groups: [sourceGroup, { ...sourceGroup, id: 'self-1', name: 'Self Lane' }],
    saving: false,
    formResetVersion: 0,
    catalogLoading: false,
    catalogModels: () => catalog,
    models: () => [],
    slimPresets: [
      {
        name: 'shared-base',
        config: {
          permission: { bash: { '*': 'allow' } },
          agents: {
            reviewer: { mode: 'subagent', mcps: ['codegraph'], variant: 'preset-v' },
            oracle: { mode: 'primary' },
          },
        },
      },
    ],
    slimPresetsLoading: false,
    slimPresetsError: null,
    loadSlimPresets: vi.fn().mockResolvedValue(undefined),
    saveGroup: vi.fn().mockResolvedValue(undefined),
    ...overrides,
  }) as unknown as ConfigStore;

const mount = (store: ConfigStore, props: Record<string, unknown> = {}) =>
  render(GroupForm, props, { wrapper: Harness, wrapperProps: { config: store } });

const previewText = () => screen.getByText(/permission|"mode"|"temperature"|"model"/).textContent ?? '';

const sourceTrigger = () => screen.getByRole('button', { name: /source group/i });

async function selectSourceGroup(name: RegExp, excludes?: RegExp) {
  await fireEvent.click(sourceTrigger());
  const listbox = await screen.findByRole('listbox');
  if (excludes) expect(within(listbox).queryByRole('option', { name: excludes })).toBeNull();
  await fireEvent.click(within(listbox).getByRole('option', { name }));
}

test('selecting a source group fills its mappings into the draft; identity/status preserved and no auto-save', async () => {
  const store = config();
  mount(store, {
    initialGroup: {
      name: 'Draft Lane',
      description: 'draft description',
      type: 'slim',
      openCodeAgentOverrides: [],
      slimAgentOverrides: [],
      omoAgentOverrides: null,
      omoCategoryMappings: null,
      isEnabled: false,
      slimAgentConfig: undefined,
    },
  });

  expect((screen.getByRole('textbox', { name: 'Group name' }) as HTMLInputElement).value).toBe('Draft Lane');
  await selectSourceGroup(/Source Lane/, /Draft Lane/);

  // Selection fills the source's mappings into the draft without saving.
  await waitFor(() => expect(screen.getByRole('combobox', { name: 'Mapping name' })).toBeTruthy());
  expect((screen.getByRole('combobox', { name: 'Mapping name' }) as HTMLInputElement).value).toBe('reviewer');
  expect(previewText()).toContain('codegraph');
  expect(previewText()).toContain('fast-v');

  // Identity and enabled status stay with the draft.
  expect((screen.getByRole('textbox', { name: 'Group name' }) as HTMLInputElement).value).toBe('Draft Lane');
  expect((screen.getByRole('textbox', { name: 'Description' }) as HTMLInputElement).value).toBe('draft description');
  expect((screen.getByRole('checkbox', { name: 'Enable this group' }) as HTMLInputElement).checked).toBe(false);
  expect(store.saveGroup).not.toHaveBeenCalled();
});

test('Copy group settings snapshots source config into the draft, keeps destination identity/status, and does not auto-save', async () => {
  const store = config();
  mount(store, {
    group: { ...sourceGroup, id: 'self-1', name: 'Self Lane', description: 'self description', isEnabled: false },
  });

  await selectSourceGroup(/Source Lane/);
  await fireEvent.click(screen.getByRole('button', { name: /copy group settings/i }));

  // Destination identity/status stay; configuration is copied as an independent snapshot.
  expect((screen.getByRole('textbox', { name: 'Group name' }) as HTMLInputElement).value).toBe('Self Lane');
  expect((screen.getByRole('checkbox', { name: 'Enable this group' }) as HTMLInputElement).checked).toBe(false);
  expect((screen.getByRole('combobox', { name: 'Mapping name' }) as HTMLInputElement).value).toBe('reviewer');
  expect(store.saveGroup).not.toHaveBeenCalled();

  // Preview reflects the copied own values, not the shared preset chain.
  await waitFor(() => expect(previewText()).toContain('codegraph'));
  expect(previewText()).not.toContain('"mode"');
  expect(previewText()).toContain('fast-v');

  await fireEvent.click(screen.getByRole('button', { name: 'Save group' }));
  await waitFor(() => expect(store.saveGroup).toHaveBeenCalledOnce());
  expect(store.saveGroup).toHaveBeenCalledWith(
    expect.objectContaining({
      id: 'self-1',
      name: 'Self Lane',
      description: 'self description',
      type: 'slim',
      slimAgentOverrides: sourceGroup.slimAgentOverrides,
      slimAgentConfig: sourceGroup.slimAgentConfig,
      isEnabled: false,
    }),
  );
});

test('after Copy group settings, independent edits do not mutate the source group or store', async () => {
  const store = config();
  const snapshot = structuredClone(sourceGroup);
  mount(store, {
    group: { ...sourceGroup, id: 'self-1', name: 'Self Lane', description: 'self description', isEnabled: false },
  });

  await selectSourceGroup(/Source Lane/);
  await fireEvent.click(screen.getByRole('button', { name: /copy group settings/i }));

  await fireEvent.click(screen.getByRole('button', { name: 'Remove mapping' }));
  await fireEvent.input(screen.getByRole('textbox', { name: 'Group name' }), { target: { value: 'Edited Lane' } });

  expect(store.groups?.[0]?.name).toBe('Source Lane');
  expect(store.groups?.[0]?.slimAgentOverrides).toEqual(snapshot.slimAgentOverrides);
  expect(store.groups?.[0]?.slimAgentConfig).toEqual(snapshot.slimAgentConfig);
  expect(sourceGroup.slimAgentConfig).toEqual(snapshot.slimAgentConfig);

  await fireEvent.click(screen.getByRole('button', { name: 'Save group' }));
  await waitFor(() => expect(store.saveGroup).toHaveBeenCalledOnce());
  expect(store.saveGroup).toHaveBeenCalledWith(
    expect.objectContaining({
      name: 'Edited Lane',
      slimAgentOverrides: null,
      slimAgentConfig: sourceGroup.slimAgentConfig,
    }),
  );
  expect(store.groups?.[0]?.name).toBe('Source Lane');
});
