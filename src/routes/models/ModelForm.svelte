<script lang="ts">
import { Plus, Trash2 } from '@lucide/svelte';
import { createForm } from '@tanstack/svelte-form';
import { onDestroy } from 'svelte';
import { z } from 'zod';
import { Button } from '$src/components/button/index.js';
import { Checkbox } from '$src/components/checkbox/index.js';
import { Combobox } from '$src/components/combobox/index.js';
import FormActions from '$src/components/FormActions.svelte';
import Select from '$src/components/Select.svelte';
import { Switch } from '$src/components/switch/index.js';
import { getConfig } from '$src/config/context.js';
import { getI18n } from '$src/i18n/context.js';
import { toast } from '$src/shell/toast.svelte.js';
import type { CommandError } from '$src/types/app.js';
import type { ModelEditor, ModelFields, ModelRef, ModelSummary, ModelVariant } from '$src/types/models.js';
import type { ProviderSummary } from '$src/types/providers.js';
import { isValidTokenCount } from '$src/utils/index.js';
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

const LIMIT_PRESETS = [128_000, 256_000, 400_000, 500_000, 1_000_000].map((count) => ({
  value: String(count),
  label: count === 1_000_000 ? '1M' : `${count / 1_000}K`,
}));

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
const errorText = (errors: readonly unknown[]) =>
  errors
    .map((error) => (typeof error === 'string' ? error : String((error as { message: string }).message)))
    .join(', ');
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
const variants = form.useSelector((state) => state.values.variants);
const selectedProvider = form.useSelector((state) => state.values.providerId);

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

{#snippet metadataActions(field: MetadataField, label: string)}
  <div class="field full flex flex-wrap items-center gap-2">
    {#if intent[field] === 'clear'}
      <small class="field-hint">{i18n.t('editor.willClear')}</small>
    {/if}
    <Button
      size="sm"
      variant="ghost"
      disabled={busy || intent[field] === 'clear'}
      aria-label={i18n.t('editor.clearField', { field: label })}
      onclick={() => resetMetadata(field, true)}
      >{i18n.t('editor.clearField', { field: label })}</Button
    >
    <Button size="sm" variant="ghost" disabled={busy} onclick={() => resetMetadata(field)}
      >{i18n.t(mode === 'edit' ? 'editor.keepExisting' : 'editor.reset')}</Button
    >
  </div>
{/snippet}

{#snippet runtimeActions(field: RuntimeField, label: string)}
  <div class="flex flex-wrap items-center gap-2">
    <small class="field-hint"
      >{i18n.t(intent[field] === 'clear' ? 'editor.willClear' : intent[field] === 'replace' ? 'editor.willReplace' : present(field) ? 'editor.preserved' : 'editor.notSet')}</small
    >
    {#if editor}
      <Button
        size="sm"
        variant="outline"
        disabled={busy || sectionLoading[field] || (sectionLoaded[field] && mode !== 'copy') || intent[field] !== 'preserve'}
        aria-busy={sectionLoading[field]}
        onclick={() => loadSection(field)}
        >{i18n.t(sectionLoading[field] ? 'common.loading' : 'editor.loadField', { field: label })}</Button
      >
    {/if}
    <Button
      size="sm"
      variant="ghost"
      disabled={busy || intent[field] === 'clear'}
      aria-label={i18n.t('editor.clearField', { field: label })}
      onclick={() => resetRuntime(field, true)}
      >{i18n.t('editor.clear')}</Button
    >
    <Button
      size="sm"
      variant="ghost"
      disabled={busy || (intent[field] === 'preserve' && !sectionLoaded[field])}
      onclick={() => resetRuntime(field)}
      >{i18n.t(mode === 'edit' ? 'editor.keepExisting' : 'editor.reset')}</Button
    >
  </div>
  {#if sectionError[field]}
    <p class="field-error" role="alert">{i18n.t('editor.sectionFailed')}</p>
  {/if}
{/snippet}

<form
  class="panel form-panel"
  onsubmit={(event) => {
    event.preventDefault();
    form.handleSubmit();
  }}
>
  <div class="form-body form-grid">
    <p class="form-hint">{i18n.t('editor.blankPreserves')}</p>
    {#if saved}
      <p class="state-banner success" role="status">{i18n.t('configuration.saved')}</p>
    {/if}
    {#if blocked}
      <p class="state-banner error" role="alert">{i18n.t('editor.uncertainSave')}</p>
    {/if}
    {#if mode === 'copy'}
      <div class="type-note">
        <p>{i18n.t('editor.copyRuntimeHint')}</p>
        <Button size="sm" variant="outline" disabled={busy || loadingSection || !copyPending} onclick={loadCopyRuntime}
          >{i18n.t('editor.loadCopyRuntime')}</Button
        >
      </div>
    {/if}
    <fieldset class="group-fieldset">
      <legend>{i18n.t('modelForm.identity')}</legend>
      <div class="form-grid">
        {#if mode !== 'edit'}
          <div class="field">
            <label for="model-provider"
              >{i18n.t('modelForm.provider')}<span class="field-required" aria-hidden="true">*</span></label
            >
            <form.Field name="providerId">
              {#snippet children(field)}
                <Select
                  id="model-provider"
                  value={field.state.value}
                  onchange={(value) => field.handleChange(value)}
                  disabled={busy}
                  placeholder={i18n.t('modelForm.selectProvider')}
                  options={providers.map((provider) => ({ value: provider.name }))}
                />
              {/snippet}
            </form.Field>
          </div>
          <div class="field">
            <label for="model-id"
              >{i18n.t('modelForm.modelId')}<span class="field-required" aria-hidden="true">*</span></label
            >
            <form.Field name="id">
              {#snippet children(field)}
                <input
                  id="model-id"
                  value={field.state.value}
                  oninput={(event) => field.handleChange(event.currentTarget.value)}
                  onblur={field.handleBlur}
                  required
                  aria-invalid={field.state.meta.errors.length ? 'true' : undefined}
                  aria-describedby={field.state.meta.errors.length ? 'model-id-error' : undefined}
                  disabled={busy}
                  placeholder={i18n.t('modelForm.modelIdPlaceholder')}
                >
                {#if field.state.meta.errors.length}
                  <p id="model-id-error" class="field-error" role="alert">{errorText(field.state.meta.errors)}</p>
                {/if}
              {/snippet}
            </form.Field>
          </div>
        {:else}
          <div class="field">
            <label for="model-provider">{i18n.t('modelForm.provider')}</label>
            <input id="model-provider" value={defaultProviderId} disabled>
          </div>
          <div class="field">
            <label for="model-id"
              >{i18n.t('modelForm.modelId')}<span class="field-required" aria-hidden="true">*</span></label
            >
            <form.Field name="id">
              {#snippet children(field)}
                <input
                  id="model-id"
                  value={field.state.value}
                  oninput={(event) => field.handleChange(event.currentTarget.value)}
                  onblur={field.handleBlur}
                  required
                  aria-invalid={field.state.meta.errors.length ? 'true' : undefined}
                  aria-describedby={field.state.meta.errors.length ? 'model-id-error' : undefined}
                  disabled={busy}
                >
                {#if field.state.meta.errors.length}
                  <p id="model-id-error" class="field-error" role="alert">{errorText(field.state.meta.errors)}</p>
                {/if}
              {/snippet}
            </form.Field>
          </div>
        {/if}
        <div class="field">
          <label for="model-family">{i18n.t('modelForm.family')}</label>
          <form.Field name="family">
            {#snippet children(field)}
              <input
                id="model-family"
                value={field.state.value}
                oninput={(event) => field.handleChange(event.currentTarget.value)}
                onblur={field.handleBlur}
                disabled={busy || intent.family === 'clear'}
                placeholder={i18n.t('modelForm.familyPlaceholder')}
              >
            {/snippet}
          </form.Field>
          {@render metadataActions('family', i18n.t('modelForm.family'))}
        </div>
        <div class="field">
          <div class="check-row">
            <form.Field name="disabled"
              >{#snippet children(field)}
                <Switch
                  id="model-disabled"
                  checked={field.state.value}
                  onchange={(event) => field.handleChange(event.currentTarget.checked)}
                  disabled={busy || intent.disabled === 'clear'}
                />
              {/snippet}</form.Field
            >
            <label for="model-disabled">{i18n.t('common.disabled')}</label>
          </div>
          {@render metadataActions('disabled', i18n.t('common.disabled'))}
        </div>
      </div>
    </fieldset>

    <fieldset class="group-fieldset">
      <legend>{i18n.t('modelForm.capabilities')}</legend>
      <div class="form-grid">
        <div class="field full">
          <div class="check-row">
            <form.Field name="tools"
              >{#snippet children(field)}
                <Switch
                  id="model-tools"
                  checked={field.state.value}
                  onchange={(event) => field.handleChange(event.currentTarget.checked)}
                  disabled={busy || intent.capabilities === 'clear'}
                />
              {/snippet}</form.Field
            >
            <label for="model-tools">{i18n.t('modelForm.toolCall')}</label>
          </div>
          <small class="field-hint">{i18n.t('modelForm.capabilitiesHint')}</small>
          <small class="field-hint">{i18n.t('editor.replaceMetadataHint')}</small>
        </div>
        <div class="field full">
          <div class="grid grid-cols-2 gap-x-8">
            <div>
              <p class="group-title">{i18n.t('modelForm.inputModalities')}</p>
              <div class="grid gap-y-2">
                {#each MODALITIES as modality}
                  <div class="check-row">
                    <form.Field name={`modalityInput.${modality}`}>
                      {#snippet children(field)}
                        <Checkbox
                          id="model-input-{modality}"
                          checked={field.state.value}
                          onCheckedChange={(checked) => field.handleChange(checked)}
                          disabled={busy || intent.capabilities === 'clear'}
                        />
                      {/snippet}
                    </form.Field>
                    <label for="model-input-{modality}">{modality}</label>
                  </div>
                {/each}
              </div>
            </div>
            <div>
              <p class="group-title">{i18n.t('modelForm.outputModalities')}</p>
              <div class="grid gap-y-2">
                {#each MODALITIES as modality}
                  <div class="check-row">
                    <form.Field name={`modalityOutput.${modality}`}>
                      {#snippet children(field)}
                        <Checkbox
                          id="model-output-{modality}"
                          checked={field.state.value}
                          onCheckedChange={(checked) => field.handleChange(checked)}
                          disabled={busy || intent.capabilities === 'clear'}
                        />
                      {/snippet}
                    </form.Field>
                    <label for="model-output-{modality}">{modality}</label>
                  </div>
                {/each}
              </div>
            </div>
          </div>
        </div>
        {@render metadataActions('capabilities', i18n.t('modelForm.capabilities'))}
      </div>
    </fieldset>

    <fieldset class="group-fieldset">
      <legend>{i18n.t('modelForm.limitsCost')}</legend>
      <div class="form-grid">
        <div class="field full">
          <p class="group-title">{i18n.t('modelForm.cost')}</p>
          <div class="num-grid">
            <div class="sub-field">
              <label for="cost-input">{i18n.t('modelForm.input')}</label>
              <form.Field name="costInput"
                >{#snippet children(field)}
                  <input
                    id="cost-input"
                    type="number"
                    step="any"
                    value={field.state.value}
                    oninput={(event) => field.handleChange(event.currentTarget.value)}
                    onblur={field.handleBlur}
                    aria-invalid={field.state.meta.errors.length ? 'true' : undefined}
                    aria-describedby={field.state.meta.errors.length ? 'cost-input-error' : undefined}
                    disabled={busy || intent.cost === 'clear'}
                  >
                  {#if field.state.meta.errors.length}
                    <p id="cost-input-error" class="field-error" role="alert">{errorText(field.state.meta.errors)}</p>
                  {/if}
                {/snippet}</form.Field
              >
            </div>
            <div class="sub-field">
              <label for="cost-output">{i18n.t('modelForm.output')}</label>
              <form.Field name="costOutput"
                >{#snippet children(field)}
                  <input
                    id="cost-output"
                    type="number"
                    step="any"
                    value={field.state.value}
                    oninput={(event) => field.handleChange(event.currentTarget.value)}
                    onblur={field.handleBlur}
                    aria-invalid={field.state.meta.errors.length ? 'true' : undefined}
                    aria-describedby={field.state.meta.errors.length ? 'cost-output-error' : undefined}
                    disabled={busy || intent.cost === 'clear'}
                  >
                  {#if field.state.meta.errors.length}
                    <p id="cost-output-error" class="field-error" role="alert">{errorText(field.state.meta.errors)}</p>
                  {/if}
                {/snippet}</form.Field
              >
            </div>
            <div class="sub-field">
              <label for="cost-cache-read">{i18n.t('modelForm.cacheRead')}</label>
              <form.Field name="costCacheRead"
                >{#snippet children(field)}
                  <input
                    id="cost-cache-read"
                    type="number"
                    step="any"
                    value={field.state.value}
                    oninput={(event) => field.handleChange(event.currentTarget.value)}
                    onblur={field.handleBlur}
                    aria-invalid={field.state.meta.errors.length ? 'true' : undefined}
                    aria-describedby={field.state.meta.errors.length ? 'cost-cache-read-error' : undefined}
                    disabled={busy || intent.cost === 'clear'}
                  >
                  {#if field.state.meta.errors.length}
                    <p id="cost-cache-read-error" class="field-error" role="alert">
                      {errorText(field.state.meta.errors)}
                    </p>
                  {/if}
                {/snippet}</form.Field
              >
            </div>
            <div class="sub-field">
              <label for="cost-cache-write">{i18n.t('modelForm.cacheWrite')}</label>
              <form.Field name="costCacheWrite"
                >{#snippet children(field)}
                  <input
                    id="cost-cache-write"
                    type="number"
                    step="any"
                    value={field.state.value}
                    oninput={(event) => field.handleChange(event.currentTarget.value)}
                    onblur={field.handleBlur}
                    aria-invalid={field.state.meta.errors.length ? 'true' : undefined}
                    aria-describedby={field.state.meta.errors.length ? 'cost-cache-write-error' : undefined}
                    disabled={busy || intent.cost === 'clear'}
                  >
                  {#if field.state.meta.errors.length}
                    <p id="cost-cache-write-error" class="field-error" role="alert">
                      {errorText(field.state.meta.errors)}
                    </p>
                  {/if}
                {/snippet}</form.Field
              >
            </div>
          </div>
          <small class="field-hint">{i18n.t('modelForm.costHint')}</small>
          <small class="field-hint">{i18n.t('editor.replaceMetadataHint')}</small>
          {@render metadataActions('cost', i18n.t('modelForm.cost'))}
        </div>
        <div class="field full">
          <p class="group-title">{i18n.t('modelForm.limits')}</p>
          <div class="num-grid">
            <div class="sub-field">
              <label for="limit-context">{i18n.t('modelForm.context')}</label>
              <form.Field name="limitContext"
                >{#snippet children(field)}
                  <Combobox
                    id="limit-context"
                    value={field.state.value}
                    onchange={(value) => field.handleChange(value)}
                    onblur={field.handleBlur}
                    aria-invalid={field.state.meta.errors.length ? 'true' : undefined}
                    aria-describedby={field.state.meta.errors.length ? 'limit-context-error' : undefined}
                    options={LIMIT_PRESETS}
                    inputmode="numeric"
                    disabled={busy || intent.limit === 'clear'}
                  />
                  {#if field.state.meta.errors.length}
                    <p id="limit-context-error" class="field-error" role="alert">
                      {errorText(field.state.meta.errors)}
                    </p>
                  {/if}
                {/snippet}</form.Field
              >
            </div>
            <div class="sub-field">
              <label for="limit-output">{i18n.t('modelForm.output')}</label>
              <form.Field name="limitOutput"
                >{#snippet children(field)}
                  <Combobox
                    id="limit-output"
                    value={field.state.value}
                    onchange={(value) => field.handleChange(value)}
                    onblur={field.handleBlur}
                    aria-invalid={field.state.meta.errors.length ? 'true' : undefined}
                    aria-describedby={field.state.meta.errors.length ? 'limit-output-error' : undefined}
                    options={LIMIT_PRESETS}
                    inputmode="numeric"
                    disabled={busy || intent.limit === 'clear'}
                  />
                  {#if field.state.meta.errors.length}
                    <p id="limit-output-error" class="field-error" role="alert">{errorText(field.state.meta.errors)}</p>
                  {/if}
                {/snippet}</form.Field
              >
            </div>
            <div class="sub-field">
              <label for="limit-input">{i18n.t('modelForm.input')}</label>
              <form.Field name="limitInput"
                >{#snippet children(field)}
                  <Combobox
                    id="limit-input"
                    value={field.state.value}
                    onchange={(value) => field.handleChange(value)}
                    onblur={field.handleBlur}
                    aria-invalid={field.state.meta.errors.length ? 'true' : undefined}
                    aria-describedby={field.state.meta.errors.length ? 'limit-input-error' : undefined}
                    options={LIMIT_PRESETS}
                    inputmode="numeric"
                    disabled={busy || intent.limit === 'clear'}
                  />
                  {#if field.state.meta.errors.length}
                    <p id="limit-input-error" class="field-error" role="alert">{errorText(field.state.meta.errors)}</p>
                  {/if}
                {/snippet}</form.Field
              >
            </div>
          </div>
          <small class="field-hint">{i18n.t('modelForm.limitsHint')}</small>
          <small class="field-hint">{i18n.t('editor.replaceMetadataHint')}</small>
          {@render metadataActions('limit', i18n.t('modelForm.limits'))}
        </div>
      </div>
    </fieldset>

    <fieldset class="group-fieldset">
      <legend>{i18n.t('modelForm.runtime')}</legend>
      <div class="form-grid">
        <div class="field">
          <label class="group-title" for="model-settings">{i18n.t('modelForm.options')}</label>
          <form.Field name="settings"
            >{#snippet children(field)}
              <textarea
                id="model-settings"
                spellcheck={false}
                value={field.state.value}
                oninput={(event) => { field.handleChange(event.currentTarget.value); changeRuntime('settings', event.currentTarget.value); }}
                onblur={field.handleBlur}
                aria-invalid={field.state.meta.errors.length ? 'true' : undefined}
                aria-describedby={`model-settings-hint${field.state.meta.errors.length ? ' model-settings-error' : ''}`}
                disabled={busy || sectionLoading.settings || intent.settings === 'clear' || (present('settings') && !sectionLoaded.settings)}
              ></textarea>
              {#if field.state.meta.errors.length}
                <p id="model-settings-error" class="field-error" role="alert">{errorText(field.state.meta.errors)}</p>
              {/if}
            {/snippet}</form.Field
          >
          <small id="model-settings-hint" class="field-hint">{i18n.t('modelForm.optionsHint')}</small>
          <small class="field-hint">{i18n.t('editor.replaceObjectHint')}</small>
          {@render runtimeActions('settings', i18n.t('modelForm.options'))}
        </div>
        <div class="field">
          <label class="group-title" for="model-headers">{i18n.t('modelForm.headers')}</label>
          <form.Field name="headers"
            >{#snippet children(field)}
              <textarea
                id="model-headers"
                spellcheck={false}
                value={field.state.value}
                oninput={(event) => { field.handleChange(event.currentTarget.value); changeRuntime('headers', event.currentTarget.value); }}
                onblur={field.handleBlur}
                aria-invalid={field.state.meta.errors.length ? 'true' : undefined}
                aria-describedby={`model-headers-hint${field.state.meta.errors.length ? ' model-headers-error' : ''}`}
                disabled={busy || sectionLoading.headers || intent.headers === 'clear' || (present('headers') && !sectionLoaded.headers)}
              ></textarea>
              {#if field.state.meta.errors.length}
                <p id="model-headers-error" class="field-error" role="alert">{errorText(field.state.meta.errors)}</p>
              {/if}
            {/snippet}</form.Field
          >
          <small id="model-headers-hint" class="field-hint">{i18n.t('modelForm.headersHint')}</small>
          <small class="field-hint">{i18n.t('editor.replaceObjectHint')}</small>
          {@render runtimeActions('headers', i18n.t('modelForm.headers'))}
        </div>
        <div class="field full">
          <p class="group-title">{i18n.t('modelForm.variants')}</p>
          {#each variants.current as variant, index}
            <div class="variant-row">
              <div class="variant-cell">
                <form.Field name={`variants[${index}].key`}
                  >{#snippet children(field)}
                    <input
                      aria-label={i18n.t('modelForm.variantName')}
                      placeholder={i18n.t('modelForm.variantNamePlaceholder')}
                      value={field.state.value}
                      oninput={(event) => { field.handleChange(event.currentTarget.value); changeRuntime('variants'); }}
                      onblur={field.handleBlur}
                      disabled={busy || intent.variants === 'clear'}
                      aria-invalid={field.state.meta.errors.length ? 'true' : undefined}
                      aria-describedby={field.state.meta.errors.length ? `variant-${index}-name-error` : undefined}
                    >
                    {#if field.state.meta.errors.length}
                      <p id={`variant-${index}-name-error`} class="field-error" role="alert">
                        {errorText(field.state.meta.errors)}
                      </p>
                    {/if}
                  {/snippet}</form.Field
                >
              </div>
              <div class="variant-cell">
                <form.Field name={`variants[${index}].json`}
                  >{#snippet children(field)}
                    <textarea
                      aria-label={i18n.t('modelForm.variantOptionsJson')}
                      spellcheck={false}
                      placeholder={'{}'}
                      value={field.state.value}
                      oninput={(event) => { field.handleChange(event.currentTarget.value); changeRuntime('variants'); }}
                      onblur={field.handleBlur}
                      aria-invalid={field.state.meta.errors.length ? 'true' : undefined}
                      aria-describedby={`model-variants-hint${field.state.meta.errors.length ? ` variant-${index}-error` : ''}`}
                      disabled={busy || intent.variants === 'clear'}
                    ></textarea>
                    {#if field.state.meta.errors.length}
                      <p id={`variant-${index}-error`} class="field-error" role="alert">
                        {errorText(field.state.meta.errors)}
                      </p>
                    {/if}
                  {/snippet}</form.Field
                >
              </div>
              <Button
                type="button"
                size="icon-sm"
                variant="ghost"
                aria-label={i18n.t('modelForm.removeVariant')}
                disabled={busy || intent.variants === 'clear'}
                onclick={() => removeVariant(index)}
                ><Trash2 size={14} /></Button
              >
            </div>
          {/each}
          <div class="variants-actions">
            <Button
              type="button"
              size="sm"
              variant="outline"
              disabled={busy || sectionLoading.variants || intent.variants === 'clear' || (present('variants') && !sectionLoaded.variants)}
              onclick={addVariant}
              ><Plus size={14} /> {i18n.t('modelForm.addVariant')}</Button
            >
          </div>
          <small id="model-variants-hint" class="field-hint">{i18n.t('modelForm.variantsHint')}</small>
          <small class="field-hint">{i18n.t('editor.replaceVariantsHint')}</small>
          {@render runtimeActions('variants', i18n.t('modelForm.variants'))}
        </div>
      </div>
    </fieldset>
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
