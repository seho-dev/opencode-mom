<script lang="ts">
import { Plus, Trash2 } from '@lucide/svelte';
import { Button } from '$src/components/button/index.js';
import FieldHelp from '$src/components/FieldHelp.svelte';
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
      <div class="label-with-help">
        <label class="group-title" for="model-settings">{i18n.t('modelForm.options')}</label>
        <FieldHelp label={i18n.t('modelForm.options')} tip={i18n.t('modelForm.optionsHint')} />
      </div>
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
      <small id="model-settings-hint" class="field-hint sr-only">{i18n.t('modelForm.optionsHint')}</small>
      {#if editor && mode !== 'new'}
        <div class="flex flex-wrap items-center gap-2">
          <Button
            size="sm"
            variant="outline"
            disabled={busy || sectionLoading.settings || (sectionLoaded.settings && mode !== 'copy') || intent.settings !== 'preserve'}
            aria-busy={sectionLoading.settings}
            onclick={() => onLoadSection('settings')}
            >{i18n.t(sectionLoading.settings ? 'common.loading' : 'editor.loadField', { field: i18n.t('modelForm.options') })}</Button
          >
        </div>
        {#if sectionError.settings}
          <p class="field-error" role="alert">{i18n.t('editor.sectionFailed')}</p>
        {/if}
      {/if}
    </div>
    <div class="field">
      <div class="label-with-help">
        <label class="group-title" for="model-headers">{i18n.t('modelForm.headers')}</label>
        <FieldHelp label={i18n.t('modelForm.headers')} tip={i18n.t('modelForm.headersHint')} />
      </div>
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
      <small id="model-headers-hint" class="field-hint sr-only">{i18n.t('modelForm.headersHint')}</small>
      {#if editor && mode !== 'new'}
        <div class="flex flex-wrap items-center gap-2">
          <Button
            size="sm"
            variant="outline"
            disabled={busy || sectionLoading.headers || (sectionLoaded.headers && mode !== 'copy') || intent.headers !== 'preserve'}
            aria-busy={sectionLoading.headers}
            onclick={() => onLoadSection('headers')}
            >{i18n.t(sectionLoading.headers ? 'common.loading' : 'editor.loadField', { field: i18n.t('modelForm.headers') })}</Button
          >
        </div>
        {#if sectionError.headers}
          <p class="field-error" role="alert">{i18n.t('editor.sectionFailed')}</p>
        {/if}
      {/if}
    </div>
    <div class="field full">
      <p class="group-title label-with-help">
        {i18n.t('modelForm.variants')}
        <FieldHelp label={i18n.t('modelForm.variants')} tip={i18n.t('modelForm.variantsHint')} />
      </p>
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
      <small id="model-variants-hint" class="field-hint sr-only">{i18n.t('modelForm.variantsHint')}</small>
      {#if editor && mode !== 'new'}
        <div class="flex flex-wrap items-center gap-2">
          <Button
            size="sm"
            variant="outline"
            disabled={busy || sectionLoading.variants || (sectionLoaded.variants && mode !== 'copy') || intent.variants !== 'preserve'}
            aria-busy={sectionLoading.variants}
            onclick={() => onLoadSection('variants')}
            >{i18n.t(sectionLoading.variants ? 'common.loading' : 'editor.loadField', { field: i18n.t('modelForm.variants') })}</Button
          >
        </div>
        {#if sectionError.variants}
          <p class="field-error" role="alert">{i18n.t('editor.sectionFailed')}</p>
        {/if}
      {/if}
    </div>
  </div>
</fieldset>
