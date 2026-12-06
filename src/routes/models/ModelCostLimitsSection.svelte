<script lang="ts">
import { Combobox } from '$src/components/combobox/index.js';
import FieldIntentActions from '$src/components/FieldIntentActions.svelte';
import { getI18n } from '$src/i18n/context.js';
import type { MetadataField, ModelForm, ModelIntents } from './modelForm.js';

const i18n = getI18n();

const LIMIT_PRESETS = [128_000, 256_000, 400_000, 500_000, 1_000_000].map((count) => ({
  value: String(count),
  label: count === 1_000_000 ? '1M' : `${count / 1_000}K`,
}));

let {
  form,
  mode,
  busy,
  intent,
  onResetMetadata,
}: {
  form: ModelForm;
  mode: 'new' | 'edit' | 'copy';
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
      <FieldIntentActions
        {mode}
        label={i18n.t('modelForm.cost')}
        intent={intent.cost}
        {busy}
        onClear={() => onResetMetadata('cost', true)}
        onReset={() => onResetMetadata('cost')}
      />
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
      <FieldIntentActions
        {mode}
        label={i18n.t('modelForm.limits')}
        intent={intent.limit}
        {busy}
        onClear={() => onResetMetadata('limit', true)}
        onReset={() => onResetMetadata('limit')}
      />
    </div>
  </div>
</fieldset>
