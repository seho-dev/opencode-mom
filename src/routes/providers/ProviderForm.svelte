<script lang="ts">
import { Eye, EyeOff } from '@lucide/svelte';
import { createForm } from '@tanstack/svelte-form';
import { onDestroy } from 'svelte';
import { goto } from '$app/navigation';
import { Button } from '$src/components/button/index.js';
import { Combobox } from '$src/components/combobox/index.js';
import FieldHelp from '$src/components/FieldHelp.svelte';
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

let { source, onRetry }: { source?: ProviderEditor; onRetry?: () => void } = $props();
const config = getConfig();
const i18n = getI18n();
const emptyValues = () => ({ name: '', package: '', baseURL: '', apiKey: '', headers: '' });
let baseline = emptyValues();
let loadState = $state<'loading' | 'failed' | 'ready'>('loading');
let loadRequest = 0;
let apiKeyVisible = $state(false);
let submitting = $state(false);
let saved = $state(false);
let blocked = $state(false);
let mounted = true;
const busy = $derived(config.saving || submitting || saved);
const ready = $derived(!source || loadState === 'ready');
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
      const result = schema.safeParse(withChangedHeaders(value));
      if (result.success) return undefined;
      return { fields: Object.fromEntries(result.error.issues.map((issue) => [issue.path[0], issue.message])) };
    },
  },

  onSubmit: async ({ value }) => {
    if (busy || blocked || !ready) return;
    const parsed = schema.parse(withChangedHeaders(value));
    const fields: ProviderFields = {};
    const packageOp = stringOp(parsed.package, baseline.package, parsed.package.trim());
    const baseUrlOp = stringOp(parsed.baseURL, baseline.baseURL);
    const apiKeyOp = stringOp(parsed.apiKey, baseline.apiKey);
    if (packageOp) fields.package = packageOp;
    if (baseUrlOp) fields.baseUrl = baseUrlOp;
    if (apiKeyOp) fields.apiKey = apiKeyOp;
    if (parsed.headers !== undefined) fields.headers = { op: 'replace', value: parsed.headers };
    else if (baseline.headers && value.headers !== baseline.headers) fields.headers = { op: 'clear' };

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
  if (source) void loadFields(source);
});

function withChangedHeaders(value: ReturnType<typeof emptyValues>) {
  return { ...value, headers: value.headers === baseline.headers ? '' : value.headers };
}

function stringOp(value: string, previous: string, replacement = value): ProviderFields['package'] {
  if (value === previous) return undefined;
  if (value.trim()) return { op: 'replace', value: replacement };
  return previous ? { op: 'clear' } : undefined;
}

async function loadFields({ summary, revision }: ProviderEditor) {
  const request = ++loadRequest;
  loadState = 'loading';
  const read = (section: ProviderSection) => config.getProviderSection(summary.name, revision, section);
  const readText = async (section: ProviderSection) => {
    const value = await read(section);
    if (value === null) return '';
    if (typeof value !== 'string') throw new Error('Invalid provider section');
    return value;
  };
  try {
    const [packageName, baseURL, apiKey, headers] = await Promise.all([
      summary.package ?? (summary.hasPackage ? readText('package') : ''),
      summary.hasBaseUrl ? readText('base_url') : '',
      summary.hasApiKey ? readText('api_key') : '',
      summary.hasHeaders ? read('headers') : null,
    ]);
    if (!mounted || request !== loadRequest) return;
    if (
      headers !== null &&
      (typeof headers !== 'object' ||
        Array.isArray(headers) ||
        !Object.values(headers).every((value) => typeof value === 'string'))
    ) {
      throw new Error('Invalid provider section');
    }
    baseline = {
      name: summary.name,
      package: packageName,
      baseURL,
      apiKey,
      headers: headers === null ? '' : JSON.stringify(headers, null, 2),
    };
    form.reset({ ...baseline });
    loadState = 'ready';
  } catch {
    if (mounted && request === loadRequest) loadState = 'failed';
  }
}

function discard() {
  loadRequest += 1;
  form.reset(emptyValues());
  baseline = emptyValues();
  apiKeyVisible = false;
}

onDestroy(() => {
  mounted = false;
  discard();
});
</script>

{#if !ready}
  {#if loadState === 'failed'}
    <div class="state-banner error" role="alert">
      {i18n.t('editor.loadFailed')}
      <Button variant="outline" size="sm" onclick={onRetry}>{i18n.t('configuration.retry')}</Button>
    </div>
  {:else}
    <p class="state-banner" role="status">{i18n.t('common.loadingConfiguration')}</p>
  {/if}
  <FormActions>
    <Button href="/providers" variant="outline" onclick={discard}>{i18n.t('common.cancel')}</Button>
  </FormActions>
{:else}
  <form
    class="panel form-panel"
    onsubmit={(event) => {
      event.preventDefault();
      form.handleSubmit();
    }}
  >
    <div class="form-body form-grid">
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
        <div class="label-with-help">
          <label for="provider-npm">
            {i18n.t('providers.npmLabel')}
            {#if !source}
              <span class="field-required" aria-hidden="true">*</span>
            {/if}
          </label>
          <FieldHelp label={i18n.t('providers.npmLabel')} tip={i18n.t('providers.npmHint')} />
        </div>
        <form.Field name="package">
          {#snippet children(field)}
            <div onfocusout={() => field.handleBlur()}>
              <Combobox
                id="provider-npm"
                bind:value={() => field.state.value, (value) => field.handleChange(value)}
                disabled={busy}
                options={PACKAGE_OPTIONS}
                placeholder="@opencode/ai/providers/openai-compatible"
                aria-invalid={field.state.meta.errors.length ? 'true' : undefined}
                aria-describedby={field.state.meta.errors.length ? 'provider-npm-error' : undefined}
              />
            </div>
            {#if field.state.meta.errors.length}
              <p id="provider-npm-error" class="field-error" role="alert">
                {errorText(field.state.meta.errors)}
              </p>
            {/if}
          {/snippet}
        </form.Field>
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
              oninput={(event) => field.handleChange(event.currentTarget.value)}
              disabled={busy}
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
      </div>
      <div class="field full">
        <label for="provider-api-key">{i18n.t('providers.apiKeyLabel')}</label>
        <form.Field name="apiKey">
          {#snippet children(field)}
            <div class="flex items-center gap-2">
              <input
                id="provider-api-key"
                class="min-w-0 flex-1"
                type={apiKeyVisible ? 'text' : 'password'}
                name={field.name}
                value={field.state.value}
                oninput={(event) => field.handleChange(event.currentTarget.value)}
                disabled={busy}
                onblur={field.handleBlur}
                autocomplete="off"
                aria-invalid={field.state.meta.errors.length ? 'true' : undefined}
                aria-describedby={field.state.meta.errors.length ? 'provider-api-key-error' : undefined}
              >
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
            {#if field.state.meta.errors.length}
              <p id="provider-api-key-error" class="field-error" role="alert">
                {errorText(field.state.meta.errors)}
              </p>
            {/if}
          {/snippet}
        </form.Field>
      </div>
      <div class="field full">
        <div class="label-with-help">
          <label for="provider-headers">{i18n.t('providers.headersLabel')}</label>
          <FieldHelp
            label={i18n.t('providers.headersLabel')}
            tip={i18n.t(source ? 'providers.editHeadersHint' : 'providers.headersHint')}
          />
        </div>
        <form.Field name="headers">
          {#snippet children(field)}
            <textarea
              id="provider-headers"
              spellcheck={false}
              name={field.name}
              value={field.state.value}
              oninput={(event) => field.handleChange(event.currentTarget.value)}
              disabled={busy}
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
      </div>
    </div>
    <FormActions>
      <Button href="/providers" variant="outline" disabled={submitting} onclick={discard}
        >{i18n.t('common.cancel')}</Button
      >
      <Button type="submit" disabled={busy || blocked}
        >{i18n.t(source ? 'providers.saveChanges' : 'providers.saveProvider')}</Button
      >
    </FormActions>
  </form>
{/if}
