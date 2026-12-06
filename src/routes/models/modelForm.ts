import type { FormApi } from '@tanstack/form-core';
import type { SvelteFormApi } from '@tanstack/svelte-form';
import type { ModelFields, ModelModality, ModelSummary, ModelVariant } from '$src/types/models.js';
import { safeParseJsonObject } from '$src/utils/index.js';

export type { ModelVariant };

/** Typed form instance for ModelForm sections. Using `any` for validator params avoids
 *  the 11-generic-param chain while preserving `form.Field` and `useSelector` signatures. */
export type ModelForm = FormApi<ModelFormValues, any, any, any, any, any, any, any, any, any, any, any> &
  SvelteFormApi<ModelFormValues, any, any, any, any, any, any, any, any, any, any, any>;

export type VariantRow = { key: string; json: string };

export type ModelFormValues = {
  providerId: string;
  id: string;
  family: string;
  disabled: boolean;
  tools: boolean;
  costInput: string;
  costOutput: string;
  costCacheRead: string;
  costCacheWrite: string;
  limitContext: string;
  limitOutput: string;
  limitInput: string;
  modalityInput: Record<ModelModality, boolean>;
  modalityOutput: Record<ModelModality, boolean>;
  settings: string;
  headers: string;
  variants: VariantRow[];
};

export const MODALITIES: ModelModality[] = ['text', 'audio', 'image', 'video', 'pdf'];
export const emptyVariant = (): VariantRow => ({ key: '', json: '{}' });
const numStr = (value: number | null | undefined) => (value == null ? '' : String(value));
export const initMods = (values?: ModelModality[] | null) => {
  const selected: Record<ModelModality, boolean> = {
    text: false,
    audio: false,
    image: false,
    video: false,
    pdf: false,
  };

  for (const value of values ?? []) selected[value] = true;

  return selected;
};

export const parseObject = (text: string): Record<string, unknown> | undefined =>
  !text.trim() ? {} : (safeParseJsonObject(text) ?? undefined);
export const anyFilled = (...values: string[]) => values.some((value) => value.trim() !== '');

export type MetadataField = 'family' | 'disabled' | 'capabilities' | 'cost' | 'limit';
export type RuntimeField = 'settings' | 'headers' | 'variants';
export type Intent = 'preserve' | 'replace' | 'clear';
export type ModelIntents = Record<MetadataField | RuntimeField, Intent>;
export const emptyIntents = (): ModelIntents => ({
  family: 'preserve',
  disabled: 'preserve',
  capabilities: 'preserve',
  cost: 'preserve',
  limit: 'preserve',
  settings: 'preserve',
  headers: 'preserve',
  variants: 'preserve',
});

export function modelToFormValues(
  initial: ModelSummary,
  providerId: string,
  defaults: ModelFormValues,
): ModelFormValues {
  return {
    ...defaults,
    providerId,
    id: initial.id,
    family: initial.family ?? '',
    disabled: initial.disabled === true,
    tools: initial.capabilities?.tools ?? false,
    costInput: numStr(initial.cost?.input),
    costOutput: numStr(initial.cost?.output),
    costCacheRead: numStr(initial.cost?.cache?.read),
    costCacheWrite: numStr(initial.cost?.cache?.write),
    limitContext: numStr(initial.limit?.context),
    limitOutput: numStr(initial.limit?.output),
    limitInput: numStr(initial.limit?.input),
    modalityInput: initMods(initial.capabilities?.input),
    modalityOutput: initMods(initial.capabilities?.output),
    settings: '',
    headers: '',
    variants: [],
  };
}

export function formValuesToFields(
  value: ModelFormValues,
  baseline: ModelFormValues,
  initial: ModelSummary | undefined,
  intent: ModelIntents,
  create: boolean,
): ModelFields {
  const fields: ModelFields = {};
  const changed = (keys: (keyof ModelFormValues)[]) =>
    keys.some((key) => JSON.stringify(value[key]) !== JSON.stringify(baseline[key]));
  const costChanged = changed(['costInput', 'costOutput', 'costCacheRead', 'costCacheWrite']);
  const limitChanged = changed(['limitContext', 'limitOutput', 'limitInput']);
  const capabilitiesChanged = changed(['tools', 'modalityInput', 'modalityOutput']);

  if (intent.family === 'clear') fields.family = { op: 'clear' };
  else if (create && initial?.family != null && value.family === baseline.family)
    fields.family = { op: 'replace', value: initial.family };
  else if ((create || value.family !== baseline.family) && value.family.trim())
    fields.family = { op: 'replace', value: value.family.trim() };
  if (intent.disabled === 'clear') fields.disabled = { op: 'clear' };
  else if (value.disabled !== baseline.disabled || (create && (value.disabled || initial?.disabled != null)))
    fields.disabled = { op: 'replace', value: value.disabled };

  if (intent.capabilities === 'clear') fields.capabilities = { op: 'clear' };
  else if (capabilitiesChanged || (create && (initial?.capabilities != null || !initial))) {
    const capabilities = { ...initial?.capabilities };
    if (!initial || value.tools !== baseline.tools) capabilities.tools = value.tools;
    for (const side of ['input', 'output'] as const) {
      const key = side === 'input' ? 'modalityInput' : 'modalityOutput';
      if (!initial || changed([key])) {
        const existing: ModelModality[] = initial?.capabilities?.[side] ?? [];
        capabilities[side] = [
          ...existing.filter((modality) => !MODALITIES.includes(modality)),
          ...MODALITIES.filter((modality) => value[key][modality]),
        ];
      }
    }
    fields.capabilities = { op: 'replace', value: capabilities };
  }

  if (intent.cost === 'clear') fields.cost = { op: 'clear' };
  else if (
    (create || costChanged) &&
    ((create && initial?.cost != null) ||
      anyFilled(value.costInput, value.costOutput, value.costCacheRead, value.costCacheWrite))
  ) {
    const cost = { ...initial?.cost };
    for (const [field, key] of [
      ['costInput', 'input'],
      ['costOutput', 'output'],
    ] as const) {
      if (value[field] === baseline[field] && initial) continue;
      if (value[field].trim()) cost[key] = Number(value[field]);
      else delete cost[key];
    }
    if (changed(['costCacheRead', 'costCacheWrite']) || !initial) {
      const cache = { ...initial?.cost?.cache };
      for (const [field, key] of [
        ['costCacheRead', 'read'],
        ['costCacheWrite', 'write'],
      ] as const) {
        if (value[field] === baseline[field] && initial) continue;
        if (value[field].trim()) cache[key] = Number(value[field]);
        else delete cache[key];
      }
      if (Object.keys(cache).length) cost.cache = cache;
      else delete cost.cache;
    }
    fields.cost = { op: 'replace', value: cost };
  }

  if (intent.limit === 'clear') fields.limit = { op: 'clear' };
  else if (
    (create || limitChanged) &&
    ((create && initial?.limit != null) || anyFilled(value.limitContext, value.limitOutput, value.limitInput))
  ) {
    const limit = { ...initial?.limit };
    for (const [field, key] of [
      ['limitContext', 'context'],
      ['limitOutput', 'output'],
      ['limitInput', 'input'],
    ] as const) {
      if (value[field] === baseline[field] && initial) continue;
      if (value[field].trim()) limit[key] = Number(value[field]);
      else delete limit[key];
    }
    fields.limit = { op: 'replace', value: limit };
  }

  for (const field of ['settings', 'headers'] as const) {
    if (intent[field] === 'clear') fields[field] = { op: 'clear' };
    else if (intent[field] === 'replace' && value[field].trim()) {
      const object = parseObject(value[field]);
      if (object !== undefined) {
        if (field === 'headers') fields.headers = { op: 'replace', value: object as Record<string, string> };
        else fields.settings = { op: 'replace', value: object };
      }
    }
  }
  if (intent.variants === 'clear') fields.variants = { op: 'clear' };
  else if (intent.variants === 'replace') {
    fields.variants = {
      op: 'replace',
      value: value.variants
        .filter((row) => row.key.trim())
        .map(
          (row) =>
            ({
              id: row.key.trim(),
              ...parseObject(row.json),
            }) as ModelVariant,
        ),
    };
  }
  return fields;
}
