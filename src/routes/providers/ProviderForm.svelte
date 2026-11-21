<script lang="ts">
import { Eye, EyeOff } from '@lucide/svelte';
import { createForm } from '@tanstack/svelte-form';
import { onDestroy } from 'svelte';
import { goto } from '$app/navigation';
import { Button } from '$src/components/button/index.js';
import { Combobox } from '$src/components/combobox/index.js';
import FormActions from '$src/components/FormActions.svelte';
import { getConfig } from '$src/config/context.js';
import { getI18n } from '$src/i18n/context.js';
import { providerSchema } from '$src/routes/providers/schema.js';
import { toast } from '$src/shell/toast.svelte.js';
import type { CommandError } from '$src/types/app.js';
import type { ProviderEditor, ProviderFields, ProviderSection } from '$src/types/providers.js';

const PACKAGE_OPTIONS = [
  '@opencode/ai/providers/openai',
  '@opencode/ai/providers/openai/chat',
  '@opencode/ai/providers/openai/responses',
  '@opencode/ai/providers/openai-compatible',
  '@opencode/ai/providers/openai-compatible/responses',
  '@opencode/ai/providers/anthropic',
  '@opencode/ai/providers/anthropic-compatible',
  '@opencode/ai/providers/google',
  '@opencode/ai/providers/google-vertex',
  '@opencode/ai/providers/google-vertex/gemini',
  '@opencode/ai/providers/google-vertex/chat',
  '@opencode/ai/providers/google-vertex/responses',
  '@opencode/ai/providers/google-vertex/messages',
  '@opencode/ai/providers/azure',
  '@opencode/ai/providers/azure/chat',
  '@opencode/ai/providers/azure/responses',
  '@opencode/ai/providers/amazon-bedrock',
  '@opencode/ai/providers/amazon-bedrock/mantle',
  '@opencode/ai/providers/amazon-bedrock/mantle/chat',
  '@opencode/ai/providers/amazon-bedrock/mantle/messages',
  '@opencode/ai/providers/amazon-bedrock/mantle/responses',
  '@opencode/ai/providers/openrouter',
  '@opencode/ai/providers/xai',
].map((value) => ({ value, label: value }));

let { source }: { source?: ProviderEditor } = $props();
const config = getConfig();
const i18n = getI18n();
type Field = 'package' | 'apiKey' | 'baseURL' | 'headers';
type Intent = 'preserve' | 'replace' | 'clear';
const emptyValues = () => ({ name: '', package: '', baseURL: '', apiKey: '', headers: '' });
const emptyIntents = (): Record<Field, Intent> => ({
  package: 'preserve',
  apiKey: 'preserve',
  baseURL: 'preserve',
  headers: 'preserve',
});
const sections = { package: 'package', apiKey: 'api_key', baseURL: 'base_url', headers: 'headers' } satisfies Record<
  Field,
  ProviderSection
>;
let baseline = emptyValues();
let intent = $state(emptyIntents());
let sectionLoading = $state({ package: false, apiKey: false, baseURL: false, headers: false });
let sectionLoaded = $state({ package: false, apiKey: false, baseURL: false, headers: false });
let sectionError = $state({ package: false, apiKey: false, baseURL: false, headers: false });
const requests = { package: 0, apiKey: 0, baseURL: 0, headers: 0 };
let loaded = $state('');
let apiKeyVisible = $state(false);
let submitting = $state(false);
let saved = $state(false);
let blocked = $state(false);
let mounted = true;
const busy = $derived(config.saving || submitting || saved);
const errorText = (errors: readonly unknown[]) =>
  errors
    .map((error) => (typeof error === 'string' ? error : String((error as { message?: string })?.message ?? '')))
    .join(', ');

const schema = $derived(
  providerSchema(
    {
      required: i18n.t('toast.fixFields'),
      json: i18n.t('validation.jsonObject'),
      object: i18n.t('validation.mustBeJsonObject', { label: i18n.t('providers.headersLabel') }),
      strings: i18n.t('validation.headersStrings'),
    },
    !source,
  ),
);
const form = createForm(() => ({
  defaultValues: emptyValues(),
  validators: {
    onSubmit: ({ value }) => {
      const result = schema.safeParse({ ...value, headers: intent.headers === 'replace' ? value.headers : '' });
      if (result.success) return undefined;
      return { fields: Object.fromEntries(result.error.issues.map((issue) => [issue.path[0], issue.message])) };
    },
  },

  onSubmit: async ({ value }) => {
    if (busy || blocked || Object.values(sectionLoading).some(Boolean)) return;
    const parsed = schema.parse({ ...value, headers: intent.headers === 'replace' ? value.headers : '' });
    const fields: ProviderFields = {};
    if (intent.package === 'clear') fields.package = { op: 'clear' };
    else if ((!source || intent.package === 'replace') && parsed.package.trim())
      fields.package = { op: 'replace', value: parsed.package.trim() };
    if (intent.apiKey === 'clear') fields.apiKey = { op: 'clear' };
    else if (intent.apiKey === 'replace' && parsed.apiKey) fields.apiKey = { op: 'replace', value: parsed.apiKey };
    if (intent.baseURL === 'clear') fields.baseUrl = { op: 'clear' };
    else if (intent.baseURL === 'replace' && parsed.baseURL) fields.baseUrl = { op: 'replace', value: parsed.baseURL };
    if (intent.headers === 'clear') fields.headers = { op: 'clear' };
    else if (intent.headers === 'replace' && parsed.headers !== undefined)
      fields.headers = { op: 'replace', value: parsed.headers };

    submitting = true;
    try {
      if (source) {
        await config.updateProvider({
          id: source.summary.name,
          expectedRevision: source.revision,
          fields,
        });
      } else {
        await config.createProvider({ name: parsed.name.trim(), fields });
      }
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
        toast({
          variant: 'error',
          description: i18n.t(blocked ? 'editor.uncertainSave' : 'editor.saveFailed'),
        });
      }
    } finally {
      if (mounted) submitting = false;
    }
    if (mounted && saved)
      void goto('/providers').catch(() => {
        if (mounted) toast({ variant: 'error', description: i18n.t('editor.savedNavigationFailed') });
      });
  },

  onSubmitInvalid: () => toast({ variant: 'error', description: i18n.t('toast.fixFields') }),
}));

$effect(() => {
  if (source && loaded !== source.summary.name) {
    loaded = source.summary.name;
    baseline = { ...emptyValues(), name: source.summary.name, package: source.summary.package ?? '' };
    form.reset({ ...baseline });
  }
});

function change(field: Field, value: string) {
  intent[field] = value.trim() && value !== baseline[field] ? 'replace' : 'preserve';
  requests[field] += 1;
  sectionLoading[field] = false;
  sectionError[field] = false;
}

function setIntent(field: Field, operation: Intent) {
  intent[field] = operation;
  form.setFieldValue(field, operation === 'preserve' && field === 'package' ? (source?.summary.package ?? '') : '');
  baseline[field] = field === 'package' ? (source?.summary.package ?? '') : '';
  requests[field] += 1;
  sectionLoaded[field] = false;
  sectionLoading[field] = false;
  sectionError[field] = false;
  if (field === 'apiKey') apiKeyVisible = false;
}

async function loadSection(field: Field) {
  if (!source || busy || sectionLoading[field]) return;
  const request = ++requests[field];
  sectionLoading[field] = true;
  sectionError[field] = false;
  try {
    const value = await config.getProviderSection(source.summary.name, source.revision, sections[field]);
    if (!mounted || requests[field] !== request) return;
    const text = value === null ? '' : typeof value === 'string' ? value : JSON.stringify(value, null, 2);
    baseline[field] = text;
    form.setFieldValue(field, text);
    sectionLoaded[field] = true;
    intent[field] = 'preserve';
  } catch {
    if (mounted && requests[field] === request) sectionError[field] = true;
  } finally {
    if (mounted && requests[field] === request) sectionLoading[field] = false;
  }
}

function discard() {
  for (const field of ['package', 'apiKey', 'baseURL', 'headers'] as const) requests[field] += 1;
  form.reset(emptyValues());
  baseline = emptyValues();
  intent = emptyIntents();
  sectionLoaded = { package: false, apiKey: false, baseURL: false, headers: false };
  apiKeyVisible = false;
}

onDestroy(() => {
  mounted = false;
  discard();
});
</script>

{#snippet fieldActions(field: Field, label: string, present: boolean)}
  <div class="flex flex-wrap items-center gap-2">
    <small class="field-hint"
      >{i18n.t(intent[field] === 'clear' ? 'editor.willClear' : intent[field] === 'replace' ? 'editor.willReplace' : present ? 'editor.preserved' : 'editor.notSet')}</small
    >
    {#if source && (field !== 'package' || (source.summary.hasPackage && source.summary.package === null))}
      <Button
        size="sm"
        variant="outline"
        disabled={busy || sectionLoading[field] || sectionLoaded[field] || intent[field] !== 'preserve'}
        aria-busy={sectionLoading[field]}
        onclick={() => loadSection(field)}
      >
        {i18n.t(sectionLoading[field] ? 'common.loading' : 'editor.loadField', { field: label })}
      </Button>
    {/if}
    <Button
      size="sm"
      variant="ghost"
      disabled={busy || intent[field] === 'clear'}
      onclick={() => setIntent(field, 'clear')}
      aria-label={i18n.t('editor.clearField', { field: label })}
      >{i18n.t('editor.clear')}</Button
    >
    <Button
      size="sm"
      variant="ghost"
      disabled={busy || (intent[field] === 'preserve' && !sectionLoaded[field])}
      onclick={() => setIntent(field, 'preserve')}
      >{i18n.t(source ? 'editor.keepExisting' : 'editor.reset')}</Button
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
    <div class="field">
      {#if source}
        <label for="provider-name">{i18n.t('providers.nameLabel')}</label>
        <input id="provider-name" value={source.summary.name} disabled>
      {:else}
        <label for="provider-name"
          >{i18n.t('providers.nameLabel')}<span class="field-required" aria-hidden="true">*</span></label
        >
        <form.Field name="name">
          {#snippet children(field)}
            <input
              id="provider-name"
              name={field.name}
              value={field.state.value}
              oninput={(event) => field.handleChange(event.currentTarget.value)}
              onblur={field.handleBlur}
              disabled={busy}
              placeholder={i18n.t('providers.namePlaceholder')}
              aria-invalid={field.state.meta.errors.length ? 'true' : undefined}
              aria-describedby={field.state.meta.errors.length ? 'provider-name-error' : undefined}
            >
            {#if field.state.meta.errors.length}
              <p id="provider-name-error" class="field-error" role="alert">
                {errorText(field.state.meta.errors)}
              </p>
            {/if}
          {/snippet}
        </form.Field>
      {/if}
    </div>
    <div class="field">
      <label for="provider-npm"
        >{i18n.t('providers.npmLabel')}
        {#if !source}
          <span class="field-required" aria-hidden="true">*</span>
        {/if}</label
      >
      <form.Field name="package">
        {#snippet children(field)}
          <div onfocusout={() => field.handleBlur()}>
            <Combobox
              id="provider-npm"
              bind:value={() => field.state.value, (value) => { field.handleChange(value); change('package', value); }}
              disabled={busy || intent.package === 'clear'}
              options={PACKAGE_OPTIONS}
              placeholder="@opencode/ai/providers/openai-compatible"
              aria-invalid={field.state.meta.errors.length ? 'true' : undefined}
              aria-describedby={field.state.meta.errors.length ? 'provider-npm-hint provider-npm-error' : 'provider-npm-hint'}
            />
          </div>
          {#if field.state.meta.errors.length}
            <p id="provider-npm-error" class="field-error" role="alert">
              {errorText(field.state.meta.errors)}
            </p>
          {/if}
        {/snippet}
      </form.Field>
      <small id="provider-npm-hint" class="field-hint">{i18n.t('providers.npmHint')}</small>
      {@render fieldActions('package', i18n.t('providers.npmLabel'), source?.summary.hasPackage ?? false)}
    </div>
    <div class="field full">
      <label for="provider-base-url">{i18n.t('providers.baseUrlLabel')}</label>
      <form.Field name="baseURL">
        {#snippet children(field)}
          <input
            id="provider-base-url"
            autocomplete="off"
            spellcheck={false}
            name={field.name}
            value={field.state.value}
            oninput={(event) => { field.handleChange(event.currentTarget.value); change('baseURL', event.currentTarget.value); }}
            disabled={busy || intent.baseURL === 'clear'}
            onblur={field.handleBlur}
            placeholder={i18n.t('providers.baseUrlPlaceholder')}
            aria-invalid={field.state.meta.errors.length ? 'true' : undefined}
            aria-describedby={field.state.meta.errors.length ? 'provider-base-url-error' : undefined}
          >
          {#if field.state.meta.errors.length}
            <p id="provider-base-url-error" class="field-error" role="alert">
              {errorText(field.state.meta.errors)}
            </p>
          {/if}
        {/snippet}
      </form.Field>
      {@render fieldActions('baseURL', i18n.t('providers.baseUrlLabel'), source?.summary.hasBaseUrl ?? false)}
    </div>
    <div class="field full">
      <label for="provider-api-key">{i18n.t('providers.apiKeyLabel')}</label>
      <div class="flex gap-2">
        <form.Field name="apiKey">
          {#snippet children(field)}
            <input
              id="provider-api-key"
              class="min-w-0 flex-1"
              type={apiKeyVisible ? 'text' : 'password'}
              name={field.name}
              value={field.state.value}
              oninput={(event) => { field.handleChange(event.currentTarget.value); change('apiKey', event.currentTarget.value); }}
              disabled={busy || intent.apiKey === 'clear'}
              onblur={field.handleBlur}
              autocomplete="off"
              aria-invalid={field.state.meta.errors.length ? 'true' : undefined}
              aria-describedby={field.state.meta.errors.length ? 'provider-api-key-error' : undefined}
            >
            {#if field.state.meta.errors.length}
              <p id="provider-api-key-error" class="field-error" role="alert">
                {errorText(field.state.meta.errors)}
              </p>
            {/if}
          {/snippet}
        </form.Field>
        <Button
          type="button"
          variant="ghost"
          size="icon-sm"
          aria-label={apiKeyVisible ? i18n.t('providers.hideApiKey') : i18n.t('providers.showApiKey')}
          disabled={busy}
          onclick={() => (apiKeyVisible = !apiKeyVisible)}
        >
          {#if apiKeyVisible}
            <EyeOff size={14} />
          {:else}
            <Eye size={14} />
          {/if}
        </Button>
      </div>
      <small class="field-hint">{i18n.t('providers.keepKeyHint')}</small>
      {@render fieldActions('apiKey', i18n.t('providers.apiKeyLabel'), source?.summary.hasApiKey ?? false)}
    </div>
    <div class="field full">
      <label for="provider-headers">{i18n.t('providers.headersLabel')}</label>
      <form.Field name="headers">
        {#snippet children(field)}
          <textarea
            id="provider-headers"
            spellcheck={false}
            name={field.name}
            value={field.state.value}
            oninput={(event) => { field.handleChange(event.currentTarget.value); change('headers', event.currentTarget.value); }}
            disabled={busy || intent.headers === 'clear'}
            onblur={field.handleBlur}
            placeholder={`{ "Authorization": "..." }`}
            aria-invalid={field.state.meta.errors.length ? 'true' : undefined}
            aria-describedby={field.state.meta.errors.length ? 'provider-headers-error' : undefined}
          ></textarea>
          {#if field.state.meta.errors.length}
            <p id="provider-headers-error" class="field-error" role="alert">
              {errorText(field.state.meta.errors)}
            </p>
          {/if}
        {/snippet}
      </form.Field>
      <small class="field-hint">{i18n.t('providers.headersHint')}</small>
      <small class="field-hint">{i18n.t('editor.replaceObjectHint')}</small>
      {@render fieldActions('headers', i18n.t('providers.headersLabel'), source?.summary.hasHeaders ?? false)}
    </div>
  </div>
  <FormActions>
    <Button href="/providers" variant="outline" disabled={submitting} onclick={discard}
      >{i18n.t('common.cancel')}</Button
    >
    <Button type="submit" disabled={busy || blocked || Object.values(sectionLoading).some(Boolean)}
      >{i18n.t(source ? 'providers.saveChanges' : 'providers.saveProvider')}</Button
    >
  </FormActions>
</form>
