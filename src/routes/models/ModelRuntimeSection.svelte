<script lang="ts">
import { Plus, Trash2 } from '@lucide/svelte';
import { Button } from '$src/components/button/index.js';
import FieldIntentActions from '$src/components/FieldIntentActions.svelte';
import { getI18n } from '$src/i18n/context.js';
import type { ModelEditor } from '$src/types/models.js';
import type { ModelForm, ModelFormValues, ModelIntents, RuntimeField } from './modelForm.js';

const i18n = getI18n();

let {
  form,
  mode,
  editor,
  busy,
  intent,
  present,
  sectionLoading,
  sectionLoaded,
  sectionError,
  onChangeRuntime,
  onLoadSection,
  onResetRuntime,
  onAddVariant,
  onRemoveVariant,
  variants,
}: {
  form: ModelForm;
  mode: 'new' | 'edit' | 'copy';
  editor?: ModelEditor;
  busy: boolean;
  intent: ModelIntents;
  present: (field: RuntimeField) => boolean;
  sectionLoading: Record<RuntimeField, boolean>;
  sectionLoaded: Record<RuntimeField, boolean>;
  sectionError: Record<RuntimeField, boolean>;
  onChangeRuntime: (field: RuntimeField, value?: string) => void;
  onLoadSection: (field: RuntimeField) => void;
  onResetRuntime: (field: RuntimeField, clear?: boolean) => void;
  onAddVariant: () => void;
  onRemoveVariant: (index: number) => void;
  variants: { readonly current: ModelFormValues['variants'] };
} = $props();

const errorText = (errors: readonly unknown[]) =>
  errors
    .map((error) => (typeof error === 'string' ? error : String((error as { message: string }).message)))
    .join(', ');
</script>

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
            oninput={(event) => { field.handleChange(event.currentTarget.value); onChangeRuntime('settings', event.currentTarget.value); }}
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
      {#if mode !== 'new'}
        <small class="field-hint">{i18n.t('editor.replaceObjectHint')}</small>
      {/if}
      <FieldIntentActions
        {mode}
        label={i18n.t('modelForm.options')}
        intent={intent.settings}
        {busy}
        showStatus
        present={present('settings')}
        canLoad={!!editor}
        sectionLoading={sectionLoading.settings}
        sectionError={sectionError.settings}
        loadDisabled={sectionLoading.settings || (sectionLoaded.settings && mode !== 'copy') || intent.settings !== 'preserve'}
        resetDisabled={intent.settings === 'preserve' && !sectionLoaded.settings}
        onLoad={() => onLoadSection('settings')}
        onClear={() => onResetRuntime('settings', true)}
        onReset={() => onResetRuntime('settings')}
      />
    </div>
    <div class="field">
      <label class="group-title" for="model-headers">{i18n.t('modelForm.headers')}</label>
      <form.Field name="headers"
        >{#snippet children(field)}
          <textarea
            id="model-headers"
            spellcheck={false}
            value={field.state.value}
            oninput={(event) => { field.handleChange(event.currentTarget.value); onChangeRuntime('headers', event.currentTarget.value); }}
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
      {#if mode !== 'new'}
        <small class="field-hint">{i18n.t('editor.replaceObjectHint')}</small>
      {/if}
      <FieldIntentActions
        {mode}
        label={i18n.t('modelForm.headers')}
        intent={intent.headers}
        {busy}
        showStatus
        present={present('headers')}
        canLoad={!!editor}
        sectionLoading={sectionLoading.headers}
        sectionError={sectionError.headers}
        loadDisabled={sectionLoading.headers || (sectionLoaded.headers && mode !== 'copy') || intent.headers !== 'preserve'}
        resetDisabled={intent.headers === 'preserve' && !sectionLoaded.headers}
        onLoad={() => onLoadSection('headers')}
        onClear={() => onResetRuntime('headers', true)}
        onReset={() => onResetRuntime('headers')}
      />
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
                  oninput={(event) => { field.handleChange(event.currentTarget.value); onChangeRuntime('variants'); }}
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
                  oninput={(event) => { field.handleChange(event.currentTarget.value); onChangeRuntime('variants'); }}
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
            onclick={() => onRemoveVariant(index)}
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
          onclick={onAddVariant}
          ><Plus size={14} /> {i18n.t('modelForm.addVariant')}</Button
        >
      </div>
      <small id="model-variants-hint" class="field-hint">{i18n.t('modelForm.variantsHint')}</small>
      {#if mode !== 'new'}
        <small class="field-hint">{i18n.t('editor.replaceVariantsHint')}</small>
      {/if}
      <FieldIntentActions
        {mode}
        label={i18n.t('modelForm.variants')}
        intent={intent.variants}
        {busy}
        showStatus
        present={present('variants')}
        canLoad={!!editor}
        sectionLoading={sectionLoading.variants}
        sectionError={sectionError.variants}
        loadDisabled={sectionLoading.variants || (sectionLoaded.variants && mode !== 'copy') || intent.variants !== 'preserve'}
        resetDisabled={intent.variants === 'preserve' && !sectionLoaded.variants}
        onLoad={() => onLoadSection('variants')}
        onClear={() => onResetRuntime('variants', true)}
        onReset={() => onResetRuntime('variants')}
      />
    </div>
  </div>
</fieldset>
