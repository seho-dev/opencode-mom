<script lang="ts">
import { createForm } from '@tanstack/svelte-form';
import { onDestroy } from 'svelte';
import { z } from 'zod';
import { Button } from '$src/components/button/index.js';
import FormActions from '$src/components/FormActions.svelte';
import { getConfig } from '$src/config/context.js';
import { getI18n } from '$src/i18n/context.js';
import { toast } from '$src/shell/toast.svelte.js';
import type { CommandError } from '$src/types/app.js';
import type { ModelEditor, ModelFields, ModelRef, ModelSummary, ModelVariant } from '$src/types/models.js';
import type { ProviderSummary } from '$src/types/providers.js';
import { isValidTokenCount } from '$src/utils/index.js';
import ModelCapabilitiesSection from './ModelCapabilitiesSection.svelte';
import ModelCostLimitsSection from './ModelCostLimitsSection.svelte';
import ModelIdentitySection from './ModelIdentitySection.svelte';
import ModelRuntimeSection from './ModelRuntimeSection.svelte';
import {
  anyFilled,
  emptyIntents,
  emptyVariant,
  formValuesToFields,
  initMods,
  type MetadataField,
  MODALITIES,
  type ModelFormValues,
  modelToFormValues,
  parseObject,
  type RuntimeField,
} from './modelForm.js';

const i18n = getI18n();
const config = getConfig();

let {
  mode,
  providers = [],
  defaultProviderId = '',
  editor,
  initialId,
  sourceRef,
  saving = false,
  submitLabel = i18n.t('modelForm.save'),
  onSave,
  onSaved,
}: {
  mode: 'new' | 'edit' | 'copy';
  providers?: ProviderSummary[];
  defaultProviderId?: string;
  editor?: ModelEditor;
  initialId?: string;
  sourceRef?: ModelRef;
  saving?: boolean;
  submitLabel?: string;
  onSave: (providerId: string, id: string, fields: ModelFields) => Promise<ModelEditor>;
  onSaved: () => Promise<void>;
} = $props();

const defaults = (): ModelFormValues => ({
  providerId: defaultProviderId,
  id: '',
  family: '',
  disabled: false,
  tools: mode === 'new',
  costInput: '',
  costOutput: '',
  costCacheRead: '',
  costCacheWrite: '',
  limitContext: '',
  limitOutput: '',
  limitInput: '',
  modalityInput: initMods(mode === 'new' ? ['text', 'image', 'pdf'] : undefined),
  modalityOutput: initMods(mode === 'new' ? ['text', 'image', 'pdf'] : undefined),
  settings: '',
  headers: '',
  variants: [],
});
let intent = $state(emptyIntents());
let sectionLoaded = $state({ settings: false, headers: false, variants: false });
let sectionLoading = $state({ settings: false, headers: false, variants: false });
let sectionError = $state({ settings: false, headers: false, variants: false });
const sectionRequests = { settings: 0, headers: 0, variants: 0 };
let mounted = true;
let submitting = $state(false);
let saved = $state(false);
let blocked = $state(false);
let initial = $state.raw<ModelSummary | undefined>(undefined);
let baseline = $state.raw<ModelFormValues>(defaults());
let runtimeBaseline = { settings: '', headers: '', variants: '' };
let existingVariantRows: boolean[] = [];
const busy = $derived(saving || submitting || saved);
const loadingSection = $derived(Object.values(sectionLoading).some(Boolean));
const copyPending = $derived(
  mode === 'copy' &&
    (['settings', 'headers', 'variants'] as const).some((field) => present(field) && intent[field] === 'preserve'),
);
const schema = z
  .object({
    providerId: z.string(),
    id: z.string(),
    family: z.string(),
    disabled: z.boolean(),
    tools: z.boolean(),
    costInput: z.string(),
    costOutput: z.string(),
    costCacheRead: z.string(),
    costCacheWrite: z.string(),
    limitContext: z.string(),
    limitOutput: z.string(),
    limitInput: z.string(),
    modalityInput: z.record(z.enum(MODALITIES), z.boolean()),
    modalityOutput: z.record(z.enum(MODALITIES), z.boolean()),
    settings: z.string(),
    headers: z.string(),
    variants: z.array(z.object({ key: z.string(), json: z.string() })),
  })
  .superRefine((value, ctx) => {
    const issue = (path: (string | number)[], message: string) => ctx.addIssue({ code: 'custom', path, message });
    const validateCost =
      intent.cost !== 'clear' &&
      (mode !== 'edit' ||
        (['costInput', 'costOutput', 'costCacheRead', 'costCacheWrite'] as const).some(
          (key) => value[key] !== baseline[key],
        ));
    const validateLimit =
      intent.limit !== 'clear' &&
      (mode !== 'edit' ||
        (['limitContext', 'limitOutput', 'limitInput'] as const).some((key) => value[key] !== baseline[key]));

    if (!value.id.trim()) issue(['id'], i18n.t('validation.modelIdRequired'));

    if (validateCost && anyFilled(value.costInput, value.costOutput, value.costCacheRead, value.costCacheWrite)) {
      if (!value.costInput.trim()) issue(['costInput'], i18n.t('validation.costRequired'));
      if (!value.costOutput.trim()) issue(['costOutput'], i18n.t('validation.costRequired'));
    }

    for (const key of ['costInput', 'costOutput', 'costCacheRead', 'costCacheWrite'] as const) {
      if (validateCost && value[key].trim() && !Number.isFinite(Number(value[key])))
        issue([key], i18n.t('validation.costInvalid'));
    }

    if (validateLimit && anyFilled(value.limitContext, value.limitOutput, value.limitInput)) {
      if (!value.limitContext.trim()) issue(['limitContext'], i18n.t('validation.limitRequired'));
      if (!value.limitOutput.trim()) issue(['limitOutput'], i18n.t('validation.limitRequired'));
    }

    for (const key of ['limitContext', 'limitOutput', 'limitInput'] as const) {
      if (validateLimit && value[key].trim() && !isValidTokenCount(value[key]))
        issue([key], i18n.t('validation.limitInvalid'));
    }

    const jsonError = (field: string) => i18n.t('modelForm.jsonObjectError', { field });
    if (intent.settings === 'replace' && parseObject(value.settings) === undefined)
      issue(['settings'], jsonError(i18n.t('modelForm.options')));
    const headers = parseObject(value.headers);
    if (intent.headers === 'replace' && headers === undefined)
      issue(['headers'], jsonError(i18n.t('modelForm.headers')));
    else if (
      intent.headers === 'replace' &&
      headers &&
      Object.values(headers).some((header) => typeof header !== 'string')
    )
      issue(['headers'], i18n.t('validation.headersStrings'));

    value.variants.forEach((row, index) => {
      if (intent.variants !== 'replace') return;
      const entry = parseObject(row.json);
      if (!row.key.trim()) {
        if (!existingVariantRows[index] && entry !== undefined && Object.keys(entry).length === 0) return;
        issue(['variants', index, 'key'], i18n.t('toast.fixFields'));
      }
      if (entry === undefined) issue(['variants', index, 'json'], jsonError(i18n.t('modelForm.variantOptionsJson')));
      else if ('id' in entry) issue(['variants', index, 'json'], i18n.t('modelForm.variantIdError'));
    });
  });

let initialized = $state('');
const form = createForm(() => ({
  defaultValues: defaults(),
  validators: { onSubmit: schema },
  onSubmitInvalid: () => toast({ variant: 'error', description: i18n.t('toast.fixFields') }),

  onSubmit: async ({ value }) => {
    if (busy || blocked || loadingSection || copyPending) return;
    const operations = { ...intent };
    if (mode === 'edit' && intent.variants === 'replace' && JSON.stringify(value.variants) === runtimeBaseline.variants)
      operations.variants = 'preserve';
    submitting = true;
    try {
      await onSave(
        mode === 'edit' ? defaultProviderId : value.providerId,
        value.id.trim(),
        formValuesToFields(value, baseline, initial, operations, mode !== 'edit'),
      );
      if (!mounted) return;
      discard();
      saved = true;
    } catch (error) {
      if (!mounted) return;
      const disposition = (error as CommandError)?.outcome?.disposition;
      if (disposition === 'applied') {
        discard();
        saved = true;
      } else {
        blocked = disposition === 'unknown' || disposition === 'partial' || !disposition;
        toast({ variant: 'error', description: i18n.t(blocked ? 'editor.uncertainSave' : 'editor.saveFailed') });
      }
    } finally {
      if (mounted) submitting = false;
    }
    if (mounted && saved)
      void onSaved().catch(() => {
        if (mounted) toast({ variant: 'error', description: i18n.t('editor.savedNavigationFailed') });
      });
  },
}));
const selectedProvider = form.useSelector((state) => state.values.providerId);
const variants = form.useSelector((state) => state.values.variants);

$effect(() => {
  const key = editor ? `${mode}:${sourceRef}` : mode === 'new' ? 'new' : '';
  if (!key || initialized === key) return;

  initialized = key;
  initial = editor ? structuredClone(editor.summary) : undefined;
  baseline = initial ? modelToFormValues(initial, defaultProviderId, defaults()) : defaults();
  if (mode === 'copy' && initialId) baseline.id = initialId;
  form.reset(structuredClone(baseline));
});

function addVariant() {
  intent.variants = 'replace';
  existingVariantRows.push(false);
  form.pushFieldValue('variants', emptyVariant());
}

function removeVariant(index: number) {
  intent.variants = 'replace';
  existingVariantRows.splice(index, 1);
  form.removeFieldValue('variants', index);
}

function present(field: RuntimeField) {
  return field === 'settings'
    ? initial?.has_settings === true
    : field === 'headers'
      ? initial?.has_headers === true
      : initial?.has_variants === true;
}

function changeRuntime(field: RuntimeField, value?: string) {
  intent[field] =
    value !== undefined && (!value.trim() || (mode === 'edit' && value === runtimeBaseline[field]))
      ? 'preserve'
      : 'replace';
  sectionRequests[field] += 1;
  sectionLoading[field] = false;
  sectionError[field] = false;
}

function resetRuntime(field: RuntimeField, clear = false) {
  sectionRequests[field] += 1;
  sectionLoading[field] = false;
  sectionLoaded[field] = false;
  sectionError[field] = false;
  intent[field] = clear ? 'clear' : 'preserve';
  runtimeBaseline[field] = '';
  if (field === 'variants') {
    existingVariantRows = [];
    form.setFieldValue('variants', []);
  } else form.setFieldValue(field, '');
}

async function loadSection(field: RuntimeField) {
  if (!editor || !sourceRef || busy || sectionLoading[field]) return;
  if (mode === 'copy' && sectionLoaded[field] && intent[field] === 'preserve' && field !== 'variants') {
    form.setFieldValue(field, runtimeBaseline[field]);
    intent[field] = runtimeBaseline[field] ? 'replace' : 'clear';
    return;
  }
  const request = ++sectionRequests[field];
  sectionLoading[field] = true;
  sectionError[field] = false;
  try {
    const value = await config.getModelSection(sourceRef, editor.revision, field);
    if (!mounted || sectionRequests[field] !== request) return;
    if (field === 'variants') {
      if (value !== null && !Array.isArray(value)) throw new Error('Invalid section');
      const rows = ((value ?? []) as ModelVariant[]).map((entry) => {
        const { id, ...options } = entry;
        return { key: id, json: JSON.stringify(options, null, 2) };
      });
      runtimeBaseline.variants = JSON.stringify(rows);
      existingVariantRows = rows.map(() => true);
      form.setFieldValue('variants', rows);
    } else {
      if (value !== null && (Array.isArray(value) || typeof value !== 'object')) throw new Error('Invalid section');
      const text = value === null ? '' : JSON.stringify(value, null, 2);
      runtimeBaseline[field] = text;
      form.setFieldValue(field, text);
    }
    sectionLoaded[field] = true;
    intent[field] = mode === 'copy' && value !== null ? 'replace' : 'preserve';
    if (mode === 'copy' && value === null) intent[field] = 'clear';
  } catch {
    if (mounted && sectionRequests[field] === request) sectionError[field] = true;
  } finally {
    if (mounted && sectionRequests[field] === request) sectionLoading[field] = false;
  }
}

function loadCopyRuntime() {
  for (const field of ['settings', 'headers', 'variants'] as const) {
    if (present(field) && intent[field] === 'preserve') void loadSection(field);
  }
}

function resetMetadata(field: MetadataField, clear = false) {
  intent[field] = clear ? 'clear' : 'preserve';
  const values = clear
    ? { ...defaults(), tools: false, modalityInput: initMods(), modalityOutput: initMods() }
    : baseline;
  if (field === 'family') form.setFieldValue('family', values.family);
  if (field === 'disabled') form.setFieldValue('disabled', values.disabled);
  if (field === 'capabilities') {
    form.setFieldValue('tools', values.tools);
    form.setFieldValue('modalityInput', { ...values.modalityInput });
    form.setFieldValue('modalityOutput', { ...values.modalityOutput });
  }
  if (field === 'cost') {
    form.setFieldValue('costInput', values.costInput);
    form.setFieldValue('costOutput', values.costOutput);
    form.setFieldValue('costCacheRead', values.costCacheRead);
    form.setFieldValue('costCacheWrite', values.costCacheWrite);
  }
  if (field === 'limit') {
    form.setFieldValue('limitContext', values.limitContext);
    form.setFieldValue('limitOutput', values.limitOutput);
    form.setFieldValue('limitInput', values.limitInput);
  }
}

function discard() {
  for (const field of ['settings', 'headers', 'variants'] as const) sectionRequests[field] += 1;
  form.reset(defaults());
  baseline = defaults();
  runtimeBaseline = { settings: '', headers: '', variants: '' };
  existingVariantRows = [];
  initial = undefined;
  sectionLoaded = { settings: false, headers: false, variants: false };
  intent = emptyIntents();
}

onDestroy(() => {
  mounted = false;
  discard();
});
</script>

<form
  class="panel form-panel"
  novalidate
  onsubmit={(event) => {
    event.preventDefault();
    form.handleSubmit();
  }}
>
  <div class="form-body form-stack">
    {#if saved}
      <p class="state-banner success" role="status">{i18n.t('configuration.saved')}</p>
    {/if}
    {#if blocked}
      <p class="state-banner error" role="alert">{i18n.t('editor.uncertainSave')}</p>
    {/if}
    {#if mode === 'copy'}
      <div class="type-note">
        <p class="mb-2">{i18n.t('editor.copyRuntimeHint')}</p>
        <Button size="sm" variant="outline" disabled={busy || loadingSection || !copyPending} onclick={loadCopyRuntime}
          >{i18n.t('editor.loadCopyRuntime')}</Button
        >
      </div>
    {/if}

    <ModelIdentitySection
      {form}
      {mode}
      {defaultProviderId}
      {providers}
      {busy}
      {intent}
      onResetMetadata={resetMetadata}
    />

    <ModelCapabilitiesSection {form} {mode} {busy} {intent} onResetMetadata={resetMetadata} />

    <ModelCostLimitsSection {form} {mode} {busy} {intent} onResetMetadata={resetMetadata} />

    <ModelRuntimeSection
      {form}
      {mode}
      {editor}
      {busy}
      {intent}
      {present}
      {sectionLoading}
      {sectionLoaded}
      {sectionError}
      onChangeRuntime={changeRuntime}
      onLoadSection={loadSection}
      onResetRuntime={resetRuntime}
      onAddVariant={addVariant}
      onRemoveVariant={removeVariant}
      {variants}
    />
  </div>
  <FormActions
    ><Button href="/models" variant="outline" disabled={submitting} onclick={discard}>{i18n.t('common.cancel')}</Button
    ><Button
      type="submit"
      disabled={busy || blocked || loadingSection || copyPending || (mode !== 'edit' && !selectedProvider.current)}
      >{submitLabel}</Button
    ></FormActions
  >
</form>
