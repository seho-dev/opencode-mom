<script lang="ts">
import { page } from '$app/state';
import { Button } from '$src/components/button/index.js';
import FormPage from '$src/components/FormPage.svelte';
import PageHead from '$src/components/PageHead.svelte';
import { getConfig } from '$src/config/context.js';
import { getI18n } from '$src/i18n/context.js';
import { isNotFound } from '$src/components/configuration/read-error.js';
import ProviderForm from '$src/routes/providers/ProviderForm.svelte';
import type { ProviderEditor } from '$src/types/providers.js';

const config = getConfig();
const i18n = getI18n();
let source = $state.raw<ProviderEditor | null>(null);
let loading = $state(true);
let failed = $state(false);
let missing = $state(false);
let retry = $state(0);

$effect(() => {
  const id = page.params.id ?? '';
  void retry;
  let current = true;
  source = null;
  loading = true;
  failed = false;
  missing = false;
  void config
    .getProviderEditor(id)
    .then(
      (editor: ProviderEditor) => {
        if (current) source = editor;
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
</script>

<svelte:head><title>{i18n.t('providers.editMetaTitle')}</title></svelte:head>
<FormPage>
  <PageHead
    eyebrow={i18n.t('providers.eyebrow')}
    title={i18n.t('providers.editAria', { name: page.params.id ?? '' })}
  />
  {#if loading}
    <p class="state-banner" role="status">{i18n.t('common.loadingConfiguration')}</p>
  {:else if failed}
    <div class="state-banner error" role="alert">
      {i18n.t(missing ? 'providers.notFound' : 'editor.loadFailed')}
      <Button variant="outline" size="sm" onclick={() => retry += 1}>{i18n.t('configuration.retry')}</Button>
    </div>
  {:else if source}
    {#key source}
      <ProviderForm {source} />
    {/key}
  {/if}
</FormPage>
