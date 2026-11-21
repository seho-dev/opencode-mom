<script lang="ts">
import { goto } from '$app/navigation';
import { page } from '$app/state';
import { Button } from '$src/components/button/index.js';
import FormPage from '$src/components/FormPage.svelte';
import PageHead from '$src/components/PageHead.svelte';
import { getConfig } from '$src/config/context.js';
import { getI18n } from '$src/i18n/context.js';
import { isNotFound } from '$src/components/configuration/read-error.js';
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

async function update(_providerId: string, _id: string, fields: ModelFields) {
  if (!editor || !loadedRef || loadedRef !== ref) throw { outcome: { disposition: 'not_dispatched' } };
  return config.updateModel({ ref: loadedRef, expectedRevision: editor.revision, fields });
}

async function saved() {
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
