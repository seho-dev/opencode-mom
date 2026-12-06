<script lang="ts">
import { Moon, RefreshCw, RotateCcw, Sun } from '@lucide/svelte';
import { Button } from '$src/components/button/index.js';
import * as Dialog from '$src/components/dialog/index.js';
import { getConfig } from '$src/config/context.js';
import { getI18n } from '$src/i18n/context.js';
import type { CommandError } from '$src/types/app.js';

const config = getConfig();
const i18n = getI18n();
let confirmingReload = $state(false);
let submitting = $state(false);
let readingPreferences = $state(false);
let preferencesReadFailed = $state(false);

async function refreshPreferences() {
  if (readingPreferences || !config.preferencesUncertain) return;
  readingPreferences = true;
  preferencesReadFailed = false;
  try {
    await config.refreshPreferences();
  } catch {
    preferencesReadFailed = true;
  } finally {
    readingPreferences = false;
  }
}
let reloadOutcome = $state<CommandError['outcome']>(undefined);
const reloadBlocked = $derived(
  reloadOutcome?.disposition === 'unknown' ||
    reloadOutcome?.disposition === 'partial' ||
    reloadOutcome?.disposition === 'applied',
);
const busy = $derived(
  submitting || config.splashLoading || config.loading || config.saving || config.switching || config.reloading,
);
const reloadLabel = $derived(i18n.t(submitting || config.reloading ? 'header.reloading' : 'header.reloadOpencode'));
const theme = $derived(config.preferences.theme);
const locale = $derived(config.preferences.locale);
const themeLabel = $derived(theme === 'dark' ? i18n.t('appearance.switchToLight') : i18n.t('appearance.switchToDark'));

function toggleTheme() {
  if (config.preferencesBlocked) return;
  config.setTheme(theme === 'dark' ? 'light' : 'dark');
}

async function reloadNow() {
  if (busy || reloadBlocked) return;

  submitting = true;

  try {
    await config.reloadOpencode();
    confirmingReload = false;
  } catch {
    reloadOutcome = config.error?.outcome;
  } finally {
    submitting = false;
  }
}
</script>

<!-- biome-ignore lint/a11y/useSemanticElements: labeled button group; a fieldset's default border/margin/padding would alter the layout -->
<div class="appearance" role="group" aria-label={i18n.t('appearance.group')}>
  <Dialog.Root
    open={confirmingReload}
    onOpenChange={(open) => { if (!busy) { if (open) reloadOutcome = undefined; confirmingReload = open; } }}
  >
    <Dialog.Trigger disabled={busy}>
      {#snippet child({ props })}
        <button
          {...props}
          type="button"
          class="appearance-button"
          aria-label={reloadLabel}
          title={reloadLabel}
          aria-busy={submitting || config.reloading}
          disabled={busy}
        >
          <RefreshCw
            size={14}
            class={submitting || config.reloading ? 'animate-spin motion-reduce:animate-none' : ''}
            aria-hidden="true"
          />
        </button>
      {/snippet}
    </Dialog.Trigger>
    <Dialog.Content
      aria-busy={busy}
      onEscapeKeydown={(event) => { if (busy) event.preventDefault(); }}
      onInteractOutside={(event) => { if (busy) event.preventDefault(); }}
    >
      <Dialog.Header>
        <Dialog.Title>{i18n.t('header.reloadTitle')}</Dialog.Title>
        <Dialog.Description>{i18n.t('header.reloadDescription')}</Dialog.Description>
        {#if reloadBlocked}
          <p class="text-sm text-[var(--status-error)]" role="alert">
            {i18n.t(reloadOutcome?.disposition === 'applied' ? 'feedback.mutationApplied' : reloadOutcome?.disposition === 'partial' ? 'feedback.mutationPartial' : 'feedback.mutationUnknown')}
            {i18n.t('header.reloadInspectBeforeRetry')}
          </p>
        {/if}
        {#if submitting || config.reloading}
          <span class="sr-only" role="status">{i18n.t('header.reloading')}</span>
        {/if}
      </Dialog.Header>
      <Dialog.Footer>
        <Button variant="outline" disabled={busy} onclick={() => (confirmingReload = false)}
          >{i18n.t('common.cancel')}</Button
        >
        <Button disabled={busy || reloadBlocked} onclick={reloadNow}>{reloadLabel}</Button>
      </Dialog.Footer>
    </Dialog.Content>
  </Dialog.Root>
  <button
    type="button"
    class="appearance-button"
    aria-label={themeLabel}
    title={themeLabel}
    disabled={config.preferencesBlocked}
    onclick={toggleTheme}
  >
    {#if theme === 'dark'}
      <Sun size={14} aria-hidden="true" />
    {:else}
      <Moon size={14} aria-hidden="true" />
    {/if}
  </button>
  <!-- biome-ignore lint/a11y/useSemanticElements: labeled button group; a fieldset's default border/margin/padding would alter the layout -->
  <div class="language" role="group" aria-label={i18n.t('appearance.language')}>
    <button
      type="button"
      class="language-option"
      aria-pressed={locale === 'en'}
      disabled={config.preferencesBlocked}
      aria-label={i18n.t('appearance.switchToEnglish')}
      onclick={() => config.setLocale('en')}
    >
      EN
    </button>
    <button
      type="button"
      class="language-option"
      aria-pressed={locale === 'zh'}
      disabled={config.preferencesBlocked}
      aria-label={i18n.t('appearance.switchToChinese')}
      onclick={() => config.setLocale('zh')}
    >
      中文
    </button>
  </div>
  {#if config.preferencesUncertain}
    <button
      type="button"
      class="appearance-button"
      aria-label={i18n.t(config.preferencesCanResolve ? 'feedback.refreshPreferences' : 'feedback.refreshPreferencesInspect')}
      title={i18n.t(config.preferencesCanResolve ? 'feedback.refreshPreferences' : 'feedback.refreshPreferencesInspect')}
      aria-busy={readingPreferences}
      aria-describedby={`preferences-uncertain-hint${preferencesReadFailed ? ' preferences-read-error' : ''}`}
      disabled={readingPreferences}
      onclick={refreshPreferences}
    >
      <RotateCcw
        size={14}
        class={readingPreferences ? 'animate-spin motion-reduce:animate-none' : ''}
        aria-hidden="true"
      />
    </button>
    <span id="preferences-uncertain-hint" class="text-xs text-[var(--text-secondary)]" role="status">
      {i18n.t('feedback.preferencesUncertainHint')}
    </span>
    {#if preferencesReadFailed}
      <span id="preferences-read-error" class="text-xs text-[var(--status-error)]" role="alert">
        {i18n.t('feedback.preferencesReadFailed')}
      </span>
    {/if}
  {/if}
</div>

<style>
.appearance {
  display: inline-flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px;
}
.appearance-button {
  width: var(--control-height-small);
  height: var(--control-height-small);
  display: inline-flex;
  align-items: center;
  justify-content: center;
  padding: 0;
  border: 1px solid var(--border-default);
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--text-secondary);
  transition:
    color 150ms ease,
    border-color 150ms ease,
    background-color 150ms ease;
}
.appearance-button:hover:not(:disabled) {
  border-color: var(--accent-primary);
  color: var(--accent-primary);
}
.appearance-button:active:not(:disabled) {
  background: var(--surface-active);
  color: var(--accent-primary);
}
.appearance-button:disabled {
  cursor: not-allowed;
  opacity: 0.45;
}
.language {
  display: inline-flex;
  align-items: center;
  border: 1px solid var(--border-default);
  border-radius: var(--radius-sm);
}
.language-option {
  height: 26px;
  padding: 0 8px;
  border: 0;
  background: transparent;
  color: var(--text-secondary);
  font-family: var(--font-primary);
  font-size: 11px;
  font-weight: 600;
  line-height: 1;
  letter-spacing: 0.04em;
  transition:
    color 150ms ease,
    background-color 150ms ease;
}
.language-option + .language-option {
  border-left: 1px solid var(--border-subtle);
}
.language-option:hover:not(:disabled) {
  background: var(--surface-hover);
  color: var(--accent-primary);
}
.language-option:disabled {
  cursor: not-allowed;
  opacity: var(--disabled-opacity);
}
.language-option[aria-pressed="true"] {
  background: var(--surface-active);
  color: var(--accent-primary);
}
/* Expand the tap area to ~44px on touch widths without changing visuals. */
@media (max-width: 1024px) {
  .appearance-button,
  .language-option {
    position: relative;
  }
  .appearance-button::after,
  .language-option::after {
    content: "";
    position: absolute;
    inset: -9px 0;
  }
}
</style>
