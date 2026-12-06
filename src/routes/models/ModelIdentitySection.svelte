<script lang="ts">
import FieldIntentActions from '$src/components/FieldIntentActions.svelte';
import Select from '$src/components/Select.svelte';
import { Switch } from '$src/components/switch/index.js';
import { getI18n } from '$src/i18n/context.js';
import type { ProviderSummary } from '$src/types/providers.js';
import type { MetadataField, ModelForm, ModelIntents } from './modelForm.js';

const i18n = getI18n();

let {
  form,
  mode,
  defaultProviderId,
  providers,
  busy,
  intent,
  onResetMetadata,
}: {
  form: ModelForm;
  mode: 'new' | 'edit' | 'copy';
  defaultProviderId: string;
  providers: ProviderSummary[];
  busy: boolean;
  intent: ModelIntents;
  onResetMetadata: (field: MetadataField, clear?: boolean) => void;
} = $props();

const errorText = (errors: readonly unknown[]) =>
  errors
    .map((error) => (typeof error === 'string' ? error : String((error as { message: string }).message)))
    .join(', ');
</script>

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
      <FieldIntentActions
        {mode}
        label={i18n.t('modelForm.family')}
        intent={intent.family}
        {busy}
        onClear={() => onResetMetadata('family', true)}
        onReset={() => onResetMetadata('family')}
      />
    </div>
    <div class="field">
      <span class="group-title">{i18n.t('common.status')}</span>
      <div class="check-row control-height">
        <form.Field name="disabled"
          >{#snippet children(field)}
            <Switch
              id="model-enabled"
              checked={!field.state.value}
              onCheckedChange={(enabled) => field.handleChange(!enabled)}
              disabled={busy || intent.disabled === 'clear'}
            />
          {/snippet}</form.Field
        >
        <label for="model-enabled">{i18n.t('common.enabled')}</label>
      </div>
      <FieldIntentActions
        {mode}
        label={i18n.t('common.enabled')}
        intent={intent.disabled}
        {busy}
        onClear={() => onResetMetadata('disabled', true)}
        onReset={() => onResetMetadata('disabled')}
      />
    </div>
  </div>
</fieldset>
