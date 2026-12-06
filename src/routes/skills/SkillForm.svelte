<script lang="ts">
import { onDestroy, untrack } from 'svelte';
import { goto } from '$app/navigation';
import { Button } from '$src/components/button/index.js';
import { readError } from '$src/components/configuration/read-error.js';
import FieldHelp from '$src/components/FieldHelp.svelte';
import FormActions from '$src/components/FormActions.svelte';
import GlobalDestination from '$src/components/GlobalDestination.svelte';
import { getConfig } from '$src/config/context.js';
import { getI18n } from '$src/i18n/context.js';
import type { SkillEntry } from '$src/types/skills.js';

let {
  source,
  onSaved,
  onCancel,
}: { source?: SkillEntry; onSaved?: (skill: SkillEntry) => void; onCancel?: () => void } = $props();
const config = getConfig();
const i18n = getI18n();
const initial = untrack(() => (source ? { ...source } : undefined));
let id = $state(initial?.id ?? '');
let content = $state(initial?.content ?? '---\nname: ""\ndescription: ""\n---\n\n');
let pending = $state(false);
let error = $state('');
let active = true;

onDestroy(() => {
  active = false;
});

async function save() {
  if (pending || (initial && initial.kind !== 'local')) return;

  error = '';

  if (!id.trim()) {
    error = i18n.t('skills.idRequired');
    return;
  }

  pending = true;

  try {
    const draft = { id: initial?.id ?? id.trim(), content };
    const result = initial
      ? await config.updateSkill({ ...draft, expectedContent: initial.content, expectedPath: initial.path })
      : await config.createSkill(draft);

    if (!active) return;

    if (onSaved) onSaved(result);
    else await goto(`/skills/${encodeURIComponent(result.id)}?saved=1`);
  } catch (cause) {
    if (active) error = readError(cause);
  } finally {
    if (active) pending = false;
  }
}
</script>

{#if initial && initial.kind !== 'local'}
  <p class="state-banner" role="status">{i18n.t('skills.remoteHint')}</p>
{:else}
  <form
    class="panel form-panel min-w-0"
    aria-label={i18n.t(initial ? 'skills.editTitle' : 'skills.newTitle')}
    aria-busy={pending}
    onsubmit={(event) => { event.preventDefault(); void save(); }}
  >
    <div class="form-body form-stack">
      <GlobalDestination />
      {#if !initial}
        <p class="form-hint">{i18n.t('skills.newDescription')}</p>
      {/if}
      {#if error}
        <p class="field-error break-words [overflow-wrap:anywhere]" role="alert">
          {i18n.t('configuration.draftKept')} {error}
        </p>
      {/if}
      <div class="field">
        <div class="label-with-help">
          <label for="skill-id">{i18n.t('configuration.id')}</label>
          <FieldHelp
            label={i18n.t('configuration.id')}
            tip={i18n.t(initial ? 'skills.idImmutable' : 'skills.idHint')}
          />
        </div>
        <input id="skill-id" bind:value={id} disabled={!!initial || pending} required autocomplete="off">
      </div>
      {#if initial}
        <div class="type-note break-words [overflow-wrap:anywhere]">
          <p class="m-0">{i18n.t('configuration.source')}: {initial.source}</p>
          <p class="mt-2 mb-0">{i18n.t('configuration.path')}: {initial.path}</p>
        </div>
      {/if}
      <div class="field min-w-0">
        <div class="label-with-help">
          <label for="skill-document">{i18n.t('skills.documentLabel')}</label>
          <FieldHelp label={i18n.t('skills.documentLabel')} tip={i18n.t('skills.documentManagementHint')} />
        </div>
        <textarea
          id="skill-document"
          class="!min-h-80 resize-y font-[var(--font-primary)] text-xs leading-6"
          bind:value={content}
          disabled={pending}
          autocomplete="off"
        ></textarea>
      </div>
      <p class="type-note m-0">{i18n.t('configuration.manualReload')}</p>
    </div>
    <FormActions>
      {#if onCancel}
        <Button variant="outline" disabled={pending} onclick={onCancel}>{i18n.t('common.cancel')}</Button>
      {:else}
        <Button href="/skills" variant="outline" disabled={pending}>{i18n.t('common.cancel')}</Button>
      {/if}
      <Button type="submit" disabled={pending}
        >{i18n.t(pending ? 'configuration.saving' : 'configuration.save')}</Button
      >
    </FormActions>
  </form>
{/if}
