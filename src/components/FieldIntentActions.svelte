<script lang="ts">
import { Button } from '$src/components/button/index.js';
import { getI18n } from '$src/i18n/context.js';
import { cn } from '$src/utils/index.js';

const i18n = getI18n();

let {
  mode,
  label,
  intent,
  busy,
  onClear,
  onReset,
  class: className,
  showStatus = false,
  present = false,
  canLoad = false,
  sectionLoading = false,
  sectionError = false,
  loadDisabled = false,
  resetDisabled = false,
  onLoad,
}: {
  mode: 'new' | 'edit' | 'copy';
  label: string;
  intent: 'preserve' | 'replace' | 'clear';
  busy: boolean;
  onClear: () => void;
  onReset: () => void;
  class?: string;
  showStatus?: boolean;
  present?: boolean;
  canLoad?: boolean;
  sectionLoading?: boolean;
  sectionError?: boolean;
  loadDisabled?: boolean;
  resetDisabled?: boolean;
  onLoad?: () => void;
} = $props();
</script>

{#if mode !== 'new'}
  <div class={cn('flex flex-wrap items-center gap-2', className)}>
    {#if showStatus}
      <small class="field-hint"
        >{i18n.t(
          intent === 'clear'
            ? 'editor.willClear'
            : intent === 'replace'
              ? 'editor.willReplace'
              : present
                ? 'editor.preserved'
                : 'editor.notSet',
        )}</small
      >
    {:else if intent === 'clear'}
      <small class="field-hint">{i18n.t('editor.willClear')}</small>
    {/if}
    {#if canLoad && onLoad}
      <Button size="sm" variant="outline" disabled={busy || loadDisabled} aria-busy={sectionLoading} onclick={onLoad}
        >{i18n.t(sectionLoading ? 'common.loading' : 'editor.loadField', { field: label })}</Button
      >
    {/if}
    <Button
      size="sm"
      variant="ghost"
      disabled={busy || intent === 'clear'}
      aria-label={i18n.t('editor.clearField', { field: label })}
      onclick={onClear}
      >{i18n.t('editor.clearField', { field: label })}</Button
    >
    <Button size="sm" variant="ghost" disabled={busy || resetDisabled} onclick={onReset}
      >{i18n.t(mode === 'edit' ? 'editor.keepExisting' : 'editor.discardChanges')}</Button
    >
  </div>
  {#if sectionError}
    <p class="field-error" role="alert">{i18n.t('editor.sectionFailed')}</p>
  {/if}
{/if}
