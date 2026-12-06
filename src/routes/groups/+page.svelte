<script lang="ts">
import { Copy, Pencil, Play, Plus, RefreshCw, Trash2 } from '@lucide/svelte';
import { Button } from '$src/components/button/index.js';
import DataTable from '$src/components/DataTable.svelte';
import * as Dialog from '$src/components/dialog/index.js';
import EmptyTableRow from '$src/components/EmptyTableRow.svelte';
import PageHead from '$src/components/PageHead.svelte';
import { createPagination } from '$src/components/pagination.svelte.js';
import { Switch } from '$src/components/switch/index.js';
import { getConfig } from '$src/config/context.js';
import { getI18n } from '$src/i18n/context.js';
import type { CommandError } from '$src/types/app.js';
import {
  GROUP_TYPE_LABELS,
  GROUP_TYPE_NATIVE,
  GROUP_TYPE_OMO,
  GROUP_TYPE_SLIM,
  GROUP_TYPES,
  type GroupType,
} from '$src/utils/constants.js';

const config = getConfig();
const i18n = getI18n();
const defaultPlugin = $derived<GroupType>(config.preferences.defaultPlugin ?? GROUP_TYPE_NATIVE);
const tabOrder = $derived<GroupType[]>([defaultPlugin, ...GROUP_TYPES.filter((type) => type !== defaultPlugin)]);
let query = $state('');
let deleting = $state<string | null>(null);
let refreshing = $state(false);
let changingGroup = $state<string | null>(null);
let writeWarning = $state<'applied' | 'partial' | 'unknown' | null>(null);
let switchedGroup = $state<string | null>(null);
let userSelectedTab = $state(false);
let activeTab = $state<GroupType>(config.preferences.defaultPlugin ?? GROUP_TYPE_NATIVE);

$effect(() => {
  if (!userSelectedTab && config.preferences.defaultPlugin) {
    activeTab = config.preferences.defaultPlugin;
  }
});

const tabLabels = { native: 'groups.tabNative', slim: 'groups.tabSlim', omo: 'groups.tabOmo' } as const;
let tabElements = $state<Record<GroupType, HTMLButtonElement | null>>({ native: null, slim: null, omo: null });
const pageSize = 5;
const pagination = createPagination(config, {
  key: () => JSON.stringify(['groups', activeTab]),
  query: () => query,
  total: () => groups.length,
  ready: () => !config.loading,
  pageSize,
});
const nativeCount = $derived(config.groups.filter((group) => group.type === GROUP_TYPE_NATIVE).length);
const slimCount = $derived(config.groups.filter((group) => group.type === GROUP_TYPE_SLIM).length);
const omoCount = $derived(config.groups.filter((group) => group.type === GROUP_TYPE_OMO).length);
const groups = $derived(
  config.groups.filter(
    (group) => group.type === activeTab && group.name.toLowerCase().includes(query.trim().toLowerCase()),
  ),
);
const maxPage = $derived(Math.max(1, Math.ceil(groups.length / pageSize)));
const currentPage = $derived(Math.min(pagination.page, maxPage));
const pagedGroups = $derived(groups.slice((currentPage - 1) * pageSize, currentPage * pageSize));
const busy = $derived(
  refreshing || changingGroup !== null || config.loading || config.saving || config.switching || config.reloading,
);

$effect(() => {
  const recovery = config.draftRecovery;
  if (recovery?.operation === 'saveGroup' || recovery?.operation === 'switchGroup') recordWriteWarning(recovery.error);
});

function selectTab(tab: GroupType) {
  userSelectedTab = true;
  activeTab = tab;
}

function onTabKeys(event: KeyboardEvent) {
  const index = tabOrder.indexOf(activeTab);
  let next: GroupType | undefined;

  if (event.key === 'ArrowRight') next = tabOrder[(index + 1) % tabOrder.length];
  else if (event.key === 'ArrowLeft') next = tabOrder[(index - 1 + tabOrder.length) % tabOrder.length];
  else if (event.key === 'Home') next = tabOrder[0];
  else if (event.key === 'End') next = tabOrder[tabOrder.length - 1];
  else return;

  if (!next) return;

  event.preventDefault();
  selectTab(next);
  tabElements[next]?.focus();
}

async function refresh() {
  if (busy) return;

  refreshing = true;

  try {
    await config.refresh(true);
  } finally {
    refreshing = false;
  }
}

async function toggleEnabled(id: string) {
  if (busy || writeWarning) return;

  const group = config.groups.find((group) => group.id === id);

  if (!group || group.id === config.selectedGroupId) return;

  changingGroup = id;

  try {
    await config.saveGroup({ ...$state.snapshot(group), isEnabled: !group.isEnabled });
  } catch (cause) {
    recordWriteWarning(cause);
  } finally {
    changingGroup = null;
  }
}

async function remove() {
  if (!deleting || busy || writeWarning) return;

  changingGroup = deleting;

  try {
    await config.deleteGroup(deleting);
    deleting = null;
  } catch {
    /* global feedback */
  } finally {
    changingGroup = null;
  }
}

async function activate(id: string, name: string, type: GroupType) {
  if (busy || writeWarning || !config.groups.find((group) => group.id === id)?.isEnabled) return;

  changingGroup = id;

  try {
    await config.switchGroup(id);
    if (type === GROUP_TYPE_SLIM || type === GROUP_TYPE_OMO) switchedGroup = name;
  } catch (cause) {
    recordWriteWarning(cause);
  } finally {
    changingGroup = null;
  }
}

async function reloadNow() {
  if (busy || writeWarning) return;

  try {
    await config.reloadOpencode();
    switchedGroup = null;
  } catch {
    /* global feedback; keep the prompt open for retry */
  }
}

function recordWriteWarning(cause: unknown) {
  const disposition = (cause as CommandError)?.outcome?.disposition;
  if (disposition === 'applied' || disposition === 'partial') writeWarning = disposition;
  else if (disposition === 'unknown' || !disposition) writeWarning = 'unknown';
}
</script>

<svelte:head><title>{i18n.t('groups.metaTitle')}</title></svelte:head>
<PageHead eyebrow={i18n.t('groups.eyebrow')} title={i18n.t('groups.title')}
  >{#snippet children()}
    <div class="flex flex-wrap justify-end gap-2">
      <Button variant="outline" size="sm" disabled={busy} aria-busy={refreshing} onclick={refresh}>
        <RefreshCw size={14} class={refreshing ? 'animate-spin motion-reduce:animate-none' : ''} aria-hidden="true" />
        {i18n.t('configuration.refresh')}
      </Button>
      <Button size="sm" href="/groups/new" disabled={busy}><Plus size={14} /> {i18n.t('groups.new')}</Button>
    </div>
  {/snippet}</PageHead
>
{#if writeWarning}
  <div class="state-banner error" role="alert">
    <p>{i18n.t('groups.writesFenced')}</p>
    <Button variant="outline" size="sm" disabled={busy} onclick={refresh}>
      {i18n.t('groups.refreshConfiguration')}
    </Button>
  </div>
{/if}
<div class="search-toolbar">
  <input aria-label={i18n.t('groups.searchLabel')} bind:value={query} placeholder={i18n.t('groups.searchPlaceholder')}>
</div>
{#snippet tabButton(type: GroupType)}
  <Button
    bind:ref={tabElements[type]}
    id={`groups-tab-${type}`}
    role="tab"
    variant={activeTab === type ? 'default' : 'outline'}
    size="sm"
    aria-selected={activeTab === type}
    aria-controls={`groups-tabpanel-${type}`}
    tabindex={activeTab === type ? 0 : -1}
    onclick={() => selectTab(type)}
    onkeydown={onTabKeys}
  >
    {i18n.t(tabLabels[type], { count: type === GROUP_TYPE_NATIVE ? nativeCount : type === GROUP_TYPE_SLIM ? slimCount : omoCount })}
  </Button>
{/snippet}

<div class="mb-3 flex flex-wrap gap-2" role="tablist" aria-label={i18n.t('groups.title')}>
  {#each tabOrder as type (type)}
    {@render tabButton(type)}
  {/each}
</div>
<div id={`groups-tabpanel-${activeTab}`} role="tabpanel" aria-labelledby={`groups-tab-${activeTab}`}>
  <DataTable label={i18n.t('groups.tableLabel')} total={groups.length} bind:page={pagination.page} {pageSize}
    ><thead>
      <tr>
        <th>{i18n.t('groups.colName')}</th>
        <th>{i18n.t('groups.colType')}</th>
        <th>{i18n.t('groups.colMappings')}</th>
        <th>{i18n.t('groups.colStatus')}</th>
        <th class="th-actions">{i18n.t('groups.colActions')}</th>
      </tr>
    </thead>
    <tbody>
      {#if config.loading && !groups.length}
        <EmptyTableRow colspan={5} message={i18n.t('groups.loading')} />
      {:else if !groups.length}
        <EmptyTableRow colspan={5} message={i18n.t('empty.groups')} />
      {:else}
        {#each pagedGroups as group (group.id)}
          <tr>
            <td>
              <span class="model-name block max-w-64 break-words [overflow-wrap:anywhere]">{group.name}</span>
              {#if group.description}
                <p
                  class="mt-0.5 mb-0 line-clamp-2 max-w-md break-words text-[11px] text-[var(--text-secondary)] [overflow-wrap:anywhere]"
                  title={group.description}
                >
                  {group.description}
                </p>
              {/if}
            </td>
            <td class="w-[1%] whitespace-nowrap">{i18n.t(GROUP_TYPE_LABELS[group.type])}</td>
            <td class="w-[1%] whitespace-nowrap tabular-nums">
              {group.openCodeAgentOverrides.length +
                (group.slimAgentOverrides?.length ?? 0) +
                (group.omoAgentOverrides?.length ?? 0) +
                (group.omoCategoryMappings?.length ?? 0)}
            </td>
            <td class="w-[1%] whitespace-nowrap">
              <div class="flex items-center">
                <Switch
                  checked={group.isEnabled}
                  disabled={busy || writeWarning !== null || group.id === config.selectedGroupId}
                  aria-label={i18n.t('groups.enabledAria', { name: group.name })}
                  aria-busy={changingGroup === group.id}
                  title={group.id === config.selectedGroupId ? i18n.t('dashboard.selected') : undefined}
                  onclick={(event) => {
                    event.preventDefault();
                    void toggleEnabled(group.id);
                  }}
                />
              </div>
            </td>
            <td class="row-actions">
              <Button
                variant="ghost"
                size="icon-sm"
                aria-label={i18n.t('groups.switchTo', { name: group.name })}
                title={i18n.t('groups.switchTitle')}
                onclick={() => activate(group.id, group.name, group.type)}
                disabled={busy || writeWarning !== null || !group.isEnabled}
                ><Play size={14} /></Button
              ><Button
                href={`/groups/${encodeURIComponent(group.id)}/edit`}
                variant="ghost"
                size="icon-sm"
                disabled={busy}
                aria-label={i18n.t('groups.editAria', { name: group.name })}
                ><Pencil size={14} /></Button
              ><Button
                href={`/groups/new?copyFrom=${encodeURIComponent(group.id)}`}
                variant="ghost"
                size="icon-sm"
                disabled={busy}
                aria-label={i18n.t('groups.copyAria', { name: group.name })}
                title={i18n.t('groups.copyTitle')}
                ><Copy size={14} aria-hidden="true" /></Button
              ><Button
                variant="ghost"
                size="icon-sm"
                disabled={busy || writeWarning !== null}
                aria-label={i18n.t('groups.deleteAria', { name: group.name })}
                onclick={() => { if (!busy && !writeWarning) deleting = group.id; }}
                ><Trash2 size={14} /></Button
              >
            </td>
          </tr>
        {/each}
      {/if}
    </tbody></DataTable
  >
</div>
<Dialog.Root
  open={deleting !== null}
  onOpenChange={(open) => {
    if (!open && !busy) deleting = null;
  }}
>
  <Dialog.Content
    aria-busy={busy}
    onEscapeKeydown={(event) => { if (busy) event.preventDefault(); }}
    onInteractOutside={(event) => { if (busy) event.preventDefault(); }}
  >
    <Dialog.Header>
      <Dialog.Title>{i18n.t('groups.deleteTitle')}</Dialog.Title>
      <Dialog.Description>{i18n.t('groups.deleteConfirm', { name: deleting ?? '' })}</Dialog.Description>
    </Dialog.Header>
    <Dialog.Footer>
      <Button variant="outline" disabled={busy} onclick={() => (deleting = null)}>{i18n.t('common.cancel')}</Button>
      <Button variant="destructive" disabled={busy || writeWarning !== null} onclick={remove}
        >{i18n.t('common.delete')}</Button
      >
    </Dialog.Footer>
  </Dialog.Content>
</Dialog.Root>
<Dialog.Root
  open={switchedGroup !== null}
  onOpenChange={(open) => {
    if (!open && !busy) switchedGroup = null;
  }}
>
  <Dialog.Content
    aria-busy={config.reloading}
    onEscapeKeydown={(event) => { if (busy) event.preventDefault(); }}
    onInteractOutside={(event) => { if (busy) event.preventDefault(); }}
  >
    <Dialog.Header>
      <Dialog.Title>{i18n.t('groups.reloadTitle')}</Dialog.Title>
      <Dialog.Description>
        <span class="block">{i18n.t('groups.reloadDescription', { name: switchedGroup ?? '' })}</span>
        <span class="mt-2 block">{i18n.t('groups.reloadWarning')}</span>
      </Dialog.Description>
      {#if config.reloading}
        <span class="sr-only" role="status">{i18n.t('groups.reloading')}</span>
      {/if}
    </Dialog.Header>
    <Dialog.Footer>
      <Button variant="ghost" disabled={busy} onclick={() => (switchedGroup = null)}>{i18n.t('common.cancel')}</Button>
      <Button variant="outline" disabled={busy} onclick={() => (switchedGroup = null)}
        >{i18n.t('groups.reloadLater')}</Button
      >
      <Button disabled={busy || writeWarning !== null} onclick={reloadNow}
        >{i18n.t(config.reloading ? 'groups.reloading' : 'groups.reloadNow')}</Button
      >
    </Dialog.Footer>
  </Dialog.Content>
</Dialog.Root>
