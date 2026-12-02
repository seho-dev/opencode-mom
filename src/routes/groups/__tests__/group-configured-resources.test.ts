import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterAll, beforeAll, expect, test, vi } from 'vitest';
import type { ConfigStore } from '$src/config/store.svelte.js';
import Harness from '$src/test-utils/harness.svelte';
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
    groups: [],
    saving: false,
    formResetVersion: 0,
    catalogLoading: false,
    catalogModels: () => catalog,
    models: () => [],
    slimPresets: [],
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
        name: 'Skills MCP Lane',
        description: '',
        type: 'slim',
        openCodeAgentOverrides: [],
        slimAgentOverrides: [
          { agentName: 'reviewer', modelRef: 'acme/fast' },
          { agentName: 'oracle', modelRef: 'acme/fast' },
        ],
        omoAgentOverrides: null,
        omoCategoryMappings: null,
        isEnabled: true,

        slimAgentConfig: {
          reviewer: { skills: ['deepwork'], mcps: ['codegraph'] },
          oracle: { skills: [], mcps: [] },
          writer: { skills: ['find-skills'], mcps: [] },
        },
      },
    },
    { wrapper: Harness, wrapperProps: { config: s } },
  );

const previewJson = () => JSON.parse(screen.getByText(/permission|"mode"|"skills"|"mcps"|"model"/).textContent ?? '{}');

test('configured agent rows expose extras editing without inline resource tags', async () => {
  mount(store());

  await waitFor(() => expect(previewJson()['agents']).toBeTruthy());

  // Preview resolves this group's own extras; no preset inheritance in the edit form.
  const agents = previewJson()['agents'] as Record<string, Record<string, unknown>>;
  expect(agents['reviewer']?.['skills']).toEqual(['deepwork']);
  expect(agents['reviewer']?.['mcps']).toEqual(['codegraph']);

  // The old inline resource chips are gone from the bound agent row.
  const boundRow = document.querySelector('.mapping-row-slim');
  expect(boundRow).toBeTruthy();
  expect(boundRow!.querySelectorAll('.agent-chip')).toHaveLength(0);
  expect(boundRow!.textContent).not.toContain('codegraph');
  expect(boundRow!.textContent).not.toContain('deepwork');

  // Extras editing stays available on the bound row.
  expect(screen.getAllByRole('button', { name: 'Agent extras' }).length).toBeGreaterThan(0);
});

test('extras-only agent row shows its name and extras editor without inline tags or a model mapping', async () => {
  mount(store());

  await waitFor(() => {
    const row = document.querySelector('.extras-only-agents');
    expect(row).toBeTruthy();
    expect(row!.textContent).toContain('writer');
  });

  const row = document.querySelector('.extras-only-agents') as HTMLElement;
  // No inline skill/mcp chip for the extras-only agent.
  expect(row.querySelectorAll('.agent-chip')).toHaveLength(0);
  expect(row.textContent).not.toContain('find-skills');

  // Extras editing is available even though this agent has no model binding.
  expect(within(row).getByRole('button', { name: 'Agent extras' })).toBeTruthy();
  // No model reference control on an extras-only row.
  expect(row.querySelector('[role="combobox"], select')).toBeNull();
});

test('preview shows configured skills and mcps for mapped and extras-only agents, including empty arrays', async () => {
  mount(store());

  await waitFor(() => expect(previewJson()['agents']).toBeTruthy());
  const agents = previewJson()['agents'] as Record<string, Record<string, unknown>>;
  expect(agents['reviewer']?.['skills']).toEqual(['deepwork']);
  expect(agents['reviewer']?.['mcps']).toEqual(['codegraph']);
  expect(agents['oracle']?.['skills']).toEqual([]);
  expect(agents['oracle']?.['mcps']).toEqual([]);
  expect(agents['writer']?.['skills']).toEqual(['find-skills']);
  expect(agents['writer']?.['mcps']).toEqual([]);
});

test('Agent extras dialog shows effective skills and mcps but no Preset defaults block', async () => {
  mount(store());

  await waitFor(() => expect(previewJson()['agents']).toBeTruthy());

  // reviewer binding row comes first; writer extras-only row adds a second button
  await fireEvent.click(screen.getAllByRole('button', { name: 'Agent extras' })[0]!);
  const dialog = await screen.findByRole('dialog');
  const text = (dialog.querySelector('textarea') as HTMLTextAreaElement).value;
  expect(text).toContain('skills');
  expect(text).toContain('deepwork');
  expect(text).toContain('codegraph');
  expect(dialog.textContent ?? '').not.toContain('Preset defaults');

  await fireEvent.click(within(dialog).getByRole('button', { name: 'Apply' }));
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
});
