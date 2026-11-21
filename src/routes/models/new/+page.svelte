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
import ModelForm from '../ModelForm.svelte';

const config = getConfig();
const i18n = getI18n();
const copyFrom = $derived(page.url.searchParams.get('copyFrom'));
let copy = $state.raw<{ sourceRef: ModelRef; providerId: string; editor: ModelEditor; id: string } | null>(null);
let loading = $state(false);
let failed = $state(false);
let missing = $state(false);
let retry = $state(0);

$effect(() => {
  const sourceRef = copyFrom as ModelRef | null;
  void retry;
  let current = true;
  copy = null;
  failed = false;
  missing = false;
  loading = sourceRef !== null;
  if (sourceRef === null) return;
  void config
    .getModelEditor(sourceRef)
    .then(
      (editor: ModelEditor) => {
        if (!current) return;
        const providerId = sourceRef.slice(0, sourceRef.indexOf('/'));
        const ids = new Set(
          config
            .models()
            .filter((model) => model.providerId === providerId)
            .map((model) => model.id),
        );
        const baseId = `${editor.summary.id}-copy`;
        let id = baseId;
        for (let suffix = 2; ids.has(id); suffix += 1) id = `${baseId}-${suffix}`;
        copy = { sourceRef, providerId, editor, id };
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

async function create(providerId: string, id: string, fields: ModelFields) {
  return config.createModel({ providerId, id, fields });
}

async function saved() {
  await goto('/models');
}
</script>

<svelte:head><title>{i18n.t(copyFrom === null ? 'models.newMetaTitle' : 'models.copyMetaTitle')}</title></svelte:head>
<FormPage>
  <PageHead
    eyebrow={i18n.t('models.eyebrow')}
    title={i18n.t(copyFrom === null ? 'models.newTitle' : 'models.copyTitle')}
  />
  {#if copyFrom !== null}
    {#if loading}
      <p class="muted" role="status">{i18n.t('models.loadingConfiguration')}</p>
    {:else if copy?.sourceRef === copyFrom}
      {#key copy}
        <ModelForm
          mode="copy"
          editor={copy.editor}
          sourceRef={copy.sourceRef}
          initialId={copy.id}
          defaultProviderId={copy.providerId}
          providers={config.providers}
          saving={config.saving}
          onSave={create}
          onSaved={saved}
        />
      {/key}
    {:else if failed}
      <div class="state-banner error" role="alert">{i18n.t(missing ? 'models.copyNotFound' : 'editor.loadFailed')}</div>
      <Button variant="outline" onclick={() => retry += 1}>{i18n.t('configuration.retry')}</Button>
      <Button href="/models" variant="outline">{i18n.t('models.directoryButton')}</Button>
    {/if}
  {:else if !config.loading && config.providers.length === 0}
    <div class="state-banner error" role="alert">
      {i18n.t('models.noProvider')}
    </div>
  {:else}
    <ModelForm mode="new" providers={config.providers} saving={config.saving} onSave={create} onSaved={saved} />
  {/if}
</FormPage>
