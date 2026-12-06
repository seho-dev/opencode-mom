<script lang="ts">
import { Checkbox } from '$src/components/checkbox/index.js';
import FieldIntentActions from '$src/components/FieldIntentActions.svelte';
import { Switch } from '$src/components/switch/index.js';
import { getI18n } from '$src/i18n/context.js';
import type { MetadataField, ModelForm, ModelIntents } from './modelForm.js';
import { MODALITIES } from './modelForm.js';

const i18n = getI18n();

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
</script>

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
              onCheckedChange={(checked) => field.handleChange(checked)}
              disabled={busy || intent.capabilities === 'clear'}
            />
          {/snippet}</form.Field
        >
        <label for="model-tools">{i18n.t('modelForm.toolCall')}</label>
      </div>
      {#if mode !== 'new'}
        <small class="field-hint">{i18n.t('editor.replaceMetadataHint')}</small>
      {/if}
    </div>
    <div class="field full">
      <div class="grid grid-cols-2 gap-x-8">
        <div class="grid gap-2">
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
        <div class="grid gap-2">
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
      <FieldIntentActions
        {mode}
        label={i18n.t('modelForm.capabilities')}
        intent={intent.capabilities}
        {busy}
        onClear={() => onResetMetadata('capabilities', true)}
        onReset={() => onResetMetadata('capabilities')}
      />
    </div>
  </div>
</fieldset>
