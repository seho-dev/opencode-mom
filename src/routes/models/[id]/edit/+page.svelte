<script lang="ts">
import { goto } from '$app/navigation';
import { page } from '$app/state';
import { Button } from '$src/components/button/index.js';
import { isNotFound } from '$src/components/configuration/read-error.js';
import * as Dialog from '$src/components/dialog/index.js';
import FormPage from '$src/components/FormPage.svelte';
import PageHead from '$src/components/PageHead.svelte';
import { getConfig } from '$src/config/context.js';
import { getI18n } from '$src/i18n/context.js';
import type { CommandError } from '$src/types/app.js';
import type { ModelEditor, ModelFields, ModelRef } from '$src/types/models.js';
import ModelForm from '../../ModelForm.svelte';

const config = getConfig();
const i18n = getI18n();
const ref = $derived((page.params.id ?? '') as ModelRef);
let editor = $state.raw<ModelEditor | null>(null);
let loadedRef = $state<ModelRef | null>(null);
let loading = $state(true);
let failed = $state(false);
let missing = $state(false);
let retry = $state(0);

// reload-prompt state (shown after a successful save when backend flags the active group was affected)
let savedEditor = $state<ModelEditor | null>(null); // stash onSave result; onSaved() reads it
let promptingReload = $state(false);
let reloading = $state(false);
let reloadOutcome = $state<CommandError['outcome']>(undefined);
const reloadBlocked = $derived(
  reloadOutcome?.disposition === 'unknown' ||
    reloadOutcome?.disposition === 'partial' ||
    reloadOutcome?.disposition === 'applied',
);
const reloadBusy = $derived(reloading || config.reloading);

$effect(() => {
  const identity = ref;
  void retry;
  let current = true;
  editor = null;
  loadedRef = null;
  loading = true;
  failed = false;
  missing = false;
  void config
    .getModelEditor(identity)
    .then(
      (value: ModelEditor) => {
        if (!current) return;
        loadedRef = identity;
        editor = value;
      },
      (error: unknown) => {
        if (!current) return;
        failed = true;
        missing = isNotFound(error);
      },
    )
    .finally(() => {
      if (current) loading = false;
    });
  return () => {
    current = false;
  };
});

async function update(_providerId: string, newId: string, fields: ModelFields) {
  if (!editor || !loadedRef || loadedRef !== ref) throw { outcome: { disposition: 'not_dispatched' } };
  const currentModelId = loadedRef.slice(loadedRef.indexOf('/') + 1);
  const result = await config.updateModel({
    ref: loadedRef,
    expectedRevision: editor.revision,
    fields: { ...fields, modelId: newId !== currentModelId ? newId : undefined },
  });
  savedEditor = result; // stash so saved() can read reloadRecommended
  return result;
}

async function saved() {
  if (savedEditor?.reloadRecommended) {
    promptingReload = true;
    return;
  }
  await goto('/models');
}

async function reloadNow() {
  if (reloadBusy || reloadBlocked) return;
  reloading = true;
  try {
    await config.reloadOpencode();
    promptingReload = false;
    await goto('/models');
  } catch {
    reloadOutcome = config.error?.outcome;
  } finally {
    reloading = false;
  }
}

async function reloadLater() {
  if (reloadBusy) return;
  promptingReload = false;
  await goto('/models');
}
</script>

<svelte:head><title>{i18n.t('models.editMetaTitle')}</title></svelte:head>
<FormPage>
  <PageHead eyebrow={i18n.t('models.eyebrow')} title={i18n.t('models.editTitle')} />
  {#if loading}
    <p class="state-banner" role="status">{i18n.t('common.loadingConfiguration')}</p>
  {:else if failed}
    <div class="state-banner error" role="alert">
      {i18n.t(missing ? 'models.notFound' : 'editor.loadFailed')}
      <Button variant="outline" size="sm" onclick={() => retry += 1}>{i18n.t('configuration.retry')}</Button>
    </div>
  {:else if editor && loadedRef}
    {#key editor}
      <ModelForm
        mode="edit"
        {editor}
        sourceRef={loadedRef}
        defaultProviderId={loadedRef.slice(0, loadedRef.indexOf('/'))}
        saving={config.saving}
        submitLabel={i18n.t('modelForm.saveChanges')}
        onSave={update}
        onSaved={saved}
      />
    {/key}
  {/if}
</FormPage>

<Dialog.Root
  open={promptingReload}
  onOpenChange={(open) => { if (!reloadBusy) { if (open) reloadOutcome = undefined; promptingReload = open; } }}
>
  <Dialog.Content
    aria-busy={reloadBusy}
    onEscapeKeydown={(event) => { if (reloadBusy) event.preventDefault(); }}
    onInteractOutside={(event) => { if (reloadBusy) event.preventDefault(); }}
  >
    <Dialog.Header>
      <Dialog.Title>{i18n.t('models.reloadTitle')}</Dialog.Title>
      <Dialog.Description>{i18n.t('models.reloadDescription')}</Dialog.Description>
      {#if reloadBlocked}
        <p class="text-sm text-[var(--status-error)]" role="alert">
          {i18n.t(reloadOutcome?.disposition === 'applied' ? 'feedback.mutationApplied' : reloadOutcome?.disposition === 'partial' ? 'feedback.mutationPartial' : 'feedback.mutationUnknown')}
          {i18n.t('header.reloadInspectBeforeRetry')}
        </p>
      {/if}
      {#if reloadBusy}
        <span class="sr-only" role="status">{i18n.t('groups.reloading')}</span>
      {/if}
    </Dialog.Header>
    <Dialog.Footer>
      <Button variant="outline" disabled={reloadBusy} onclick={reloadLater}>{i18n.t('groups.reloadLater')}</Button>
      <Button disabled={reloadBusy || reloadBlocked} onclick={reloadNow}
        >{i18n.t(reloadBusy ? 'groups.reloading' : 'groups.reloadNow')}</Button
      >
    </Dialog.Footer>
  </Dialog.Content>
</Dialog.Root>
