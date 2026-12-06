<script lang="ts">
import { onDestroy, untrack } from 'svelte';
import { goto } from '$app/navigation';
import { Button } from '$src/components/button/index.js';
import { readError } from '$src/components/configuration/read-error.js';
import FieldHelp from '$src/components/FieldHelp.svelte';
import FormActions from '$src/components/FormActions.svelte';
import ResourceScopeNotice from '$src/components/ResourceScopeNotice.svelte';
import Select from '$src/components/Select.svelte';
import { getConfig } from '$src/config/context.js';
import { getI18n } from '$src/i18n/context.js';
import type { McpServer } from '$src/types/mcp.js';
import { prettyJson, safeParseJsonObject } from '$src/utils/index.js';

let {
  source,
  projectId = null,
  readonly = false,
  onSaved,
  onCancel,
}: {
  source?: McpServer;
  projectId?: string | null;
  readonly?: boolean;
  onSaved?: (server: McpServer) => void;
  onCancel?: () => void;
} = $props();
const config = getConfig();
const i18n = getI18n();
const initial = untrack(() =>
  source ? { ...source, config: JSON.parse(JSON.stringify(source.config)) as Record<string, unknown> } : undefined,
);
const scope = untrack(() => projectId);
const blocked = $derived(readonly || (!initial && scope !== null));
let name = $state(initial?.name ?? '');
let text = $state(prettyJson(initial?.config ?? { type: 'local', command: [''], environment: {}, disabled: false }));
let pending = $state(false);
let error = $state('');
let syntaxError = $state('');
let active = true;
const kind = $derived.by(() => (safeParseJsonObject(text)?.['type'] as string) ?? '');

onDestroy(() => {
  active = false;
});

function parse(): Record<string, unknown> | null {
  const value = safeParseJsonObject(text);

  if (!value) {
    syntaxError = i18n.t('mcp.jsonError');
    return null;
  }

  syntaxError = '';

  return value;
}

function selectType(type: string) {
  const value = parse();

  if (!value) return;

  value['type'] = type;

  if (type === 'local' && !('command' in value)) {
    value['command'] = [''];
    value['environment'] ??= {};
  }

  if (type === 'remote' && !('url' in value)) {
    value['url'] = '';
    value['headers'] ??= {};
  }

  text = prettyJson(value);
}

async function save() {
  if (pending || blocked) return;

  error = '';

  const value = parse();

  if (!value) return;

  if (!name.trim()) {
    error = i18n.t('mcp.nameRequired');
    return;
  }

  if (value['type'] !== 'local' && value['type'] !== 'remote') {
    syntaxError = i18n.t('mcp.typeRequired');
    return;
  }

  if (
    value['type'] === 'local' &&
    (!Array.isArray(value['command']) ||
      !value['command'].length ||
      value['command'].some((arg) => typeof arg !== 'string') ||
      !value['command'][0].trim())
  ) {
    syntaxError = i18n.t('mcp.commandRequired');
    return;
  }

  if (value['type'] === 'remote' && (typeof value['url'] !== 'string' || !value['url'].trim())) {
    syntaxError = i18n.t('mcp.urlRequired');
    return;
  }

  pending = true;

  try {
    const draft = { name: initial?.name ?? name.trim(), config: value };
    let result: McpServer;

    if (initial) {
      const update = {
        ...draft,
        expectedConfig: initial.config,
        expectedSourcePath: initial.sourcePath,
        expectedSourceSnapshot: initial.sourceSnapshot,
      };

      result = await (scope === null ? config.updateMcp(update) : config.updateMcp(update, scope));
    } else {
      result = await config.createMcp(draft);
    }

    if (!active) return;

    if (onSaved) onSaved(result);
    else {
      const params = new URLSearchParams({ saved: '1' });

      if (scope !== null) params.set('project', scope);
      await goto(`/mcp/${encodeURIComponent(result.name)}?${params}`);
    }
  } catch (cause) {
    if (active) error = readError(cause);
  } finally {
    if (active) pending = false;
  }
}
</script>

<form
  class="panel form-panel min-w-0"
  aria-label={i18n.t(initial ? 'mcp.editTitle' : 'mcp.newTitle')}
  aria-busy={pending}
  onsubmit={(event) => { event.preventDefault(); void save(); }}
>
  <div class="form-body form-grid">
    <ResourceScopeNotice projectId={scope} {readonly} writable />
    {#if !initial}
      <p class="form-hint">{i18n.t(scope === null ? 'mcp.newDescription' : 'mcp.projectEditOnly')}</p>
    {/if}
    {#if syntaxError || error}
      <p id="mcp-config-error" class="field-error break-words [overflow-wrap:anywhere]" role="alert">
        {syntaxError || `${i18n.t('configuration.draftKept')} ${error}`}
      </p>
    {/if}
    <div class="field">
      <div class="label-with-help">
        <label for="mcp-name">{i18n.t('common.name')}</label>
        <FieldHelp label={i18n.t('common.name')} tip={i18n.t('mcp.nameHint')} />
      </div>
      <input id="mcp-name" bind:value={name} disabled={!!initial || pending || blocked} required autocomplete="off">
    </div>
    <div class="field">
      <div class="label-with-help">
        <label for="mcp-type">{i18n.t('common.type')}</label>
        <FieldHelp label={i18n.t('common.type')} tip={i18n.t('mcp.typeHint')} />
      </div>
      <Select
        id="mcp-type"
        value={kind}
        disabled={pending || blocked}
        onchange={selectType}
        options={[{ value: 'local', label: i18n.t('mcp.local') }, { value: 'remote', label: i18n.t('mcp.remote') }]}
      />
    </div>
    {#if initial}
      <div class="type-note !border-l-[var(--status-warning)] break-words [overflow-wrap:anywhere]">
        <p class="m-0 text-[var(--status-warning)]">{i18n.t('mcp.editCredentials')}</p>
        <p class="mt-2 mb-0">{i18n.t('configuration.source')}: {initial.sourcePath}</p>
      </div>
    {/if}
    <div class="field full min-w-0">
      <div class="label-with-help">
        <label for="mcp-config">{i18n.t('mcp.jsonLabel')}</label>
        <FieldHelp label={i18n.t('mcp.jsonLabel')} tip={i18n.t('mcp.jsonFullHint')} />
      </div>
      <textarea
        id="mcp-config"
        class="!min-h-72 resize-y font-[var(--font-primary)] text-xs leading-6"
        bind:value={text}
        disabled={pending || blocked}
        spellcheck="false"
        autocomplete="off"
        aria-invalid={!!syntaxError}
        aria-describedby={syntaxError ? 'mcp-config-error' : undefined}
      ></textarea>
    </div>
    <p class="type-note m-0">{i18n.t('configuration.manualReload')}</p>
  </div>
  <FormActions>
    {#if onCancel}
      <Button variant="outline" disabled={pending} onclick={onCancel}>{i18n.t('common.cancel')}</Button>
    {:else}
      <Button href="/mcp" variant="outline" disabled={pending}>{i18n.t('common.cancel')}</Button>
    {/if}
    <Button type="submit" disabled={pending || blocked}
      >{i18n.t(pending ? 'configuration.saving' : 'configuration.save')}</Button
    >
  </FormActions>
</form>
