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
  { ref: 'acme/fast', providerId: 'acme', modelId: 'fast', name: 'Fast', isCustom: true, variants: [] },
  { ref: 'acme/slow', providerId: 'acme', modelId: 'slow', name: 'Slow', isCustom: true, variants: [] },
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
  slimAgentConfig: {
    reviewer: { skills: ['deepwork'], mcps: ['codegraph'], temperature: 0.2 },
    writer: { skills: ['find-skills'], mcps: [] },
  },
  isEnabled: true,
  updatedAt: '2026-01-01T00:00:00Z',
};

const store = (overrides: Partial<ConfigStore> = {}) =>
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
    groups: [sourceGroup],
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
          agents: {
            reviewer: { mode: 'subagent', mcps: ['preset-mcp'], temperature: 0.1 },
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

const mount = (s: ConfigStore) =>
  render(
    GroupForm,
    {
      initialGroup: {
        name: 'Draft Lane',
        description: 'draft description',
        type: 'slim',
        openCodeAgentOverrides: [],
        slimAgentOverrides: [{ agentName: 'reviewer', modelRef: 'acme/slow' }],
        omoAgentOverrides: null,
        omoCategoryMappings: null,
        isEnabled: false,
        slimAgentConfig: undefined,
      },
    },
    { wrapper: Harness, wrapperProps: { config: s } },
  );

const previewText = () => screen.getByText(/permission|"mode"|"temperature"|"model"/).textContent ?? '';

async function selectSource() {
  await fireEvent.click(screen.getByRole('button', { name: /source group/i }));
  await fireEvent.click(within(await screen.findByRole('listbox')).getByRole('option', { name: /Source Lane/ }));
}

test('Copy group settings snapshots source skills/mcps into independent draft; preset chain and source stay untouched', async () => {
  const saveGroup = vi.fn().mockResolvedValue(undefined);
  const sourceSnapshot = structuredClone(sourceGroup);
  const s = store({ saveGroup });
  mount(s);

  // Selecting a source fills the draft immediately with an independent snapshot of its skills/mcps.
  await selectSource();
  await waitFor(() => expect(previewText()).toContain('deepwork'));
  expect(previewText()).toContain('codegraph');
  expect(previewText()).toContain('find-skills');
  expect(previewText()).toContain('"temperature"');
  expect(previewText()).toContain('"variant"');
  // Preset-only values are not inherited.
  expect(previewText()).not.toContain('"mode"');
  expect(previewText()).not.toContain('preset-mcp');
  // Filled binding replaces the draft binding with the source binding.
  expect(previewText()).toContain('acme/fast');
  expect(previewText()).not.toContain('acme/slow');

  // Explicit copy keeps the now-filled config, does not duplicate rows or re-inherit presets.
  await fireEvent.click(screen.getByRole('button', { name: /copy group settings/i }));
  await waitFor(() => expect(screen.getAllByRole('combobox', { name: 'Mapping name' })).toHaveLength(1));
  expect(previewText()).toContain('deepwork');
  expect(previewText()).not.toContain('"mode"');

  expect((screen.getByRole('combobox', { name: 'Mapping name' }) as HTMLInputElement).value).toBe('reviewer');
  expect(screen.getByRole('button', { name: 'Model reference' }).textContent).toContain('acme/fast');

  // Extra config opens with the copied values plus the copied binding model.
  await fireEvent.click(screen.getAllByRole('button', { name: 'Agent extras' })[0]!);
  const dialog = await screen.findByRole('dialog');
  const textarea = within(dialog).getByRole('textbox') as HTMLTextAreaElement;
  const initial = JSON.parse(textarea.value) as Record<string, unknown>;
  expect(initial).toEqual({
    skills: ['deepwork'],
    mcps: ['codegraph'],
    temperature: 0.2,
    model: 'acme/fast',
    variant: 'fast-v',
  });

  // Apply one intentional change; only the changed key persists.
  await fireEvent.input(textarea, { target: { value: JSON.stringify({ ...initial, temperature: 0.9 }) } });
  await fireEvent.click(within(dialog).getByRole('button', { name: 'Apply' }));
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());

  await fireEvent.click(screen.getByRole('button', { name: 'Save group' }));
  await waitFor(() => expect(saveGroup).toHaveBeenCalledOnce());
  expect(saveGroup).toHaveBeenCalledWith(
    expect.objectContaining({
      name: 'Draft Lane',
      slimAgentOverrides: [{ agentName: 'reviewer', modelRef: 'acme/fast', variant: 'fast-v' }],
      slimAgentConfig: {
        reviewer: { skills: ['deepwork'], mcps: ['codegraph'], temperature: 0.9 },
        writer: { skills: ['find-skills'], mcps: [] },
      },
    }),
  );
  // Source group and its extras are unchanged by the copy/edit/save cycle.
  expect(sourceGroup).toEqual(sourceSnapshot);
});
