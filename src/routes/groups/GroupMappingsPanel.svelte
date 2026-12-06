<script lang="ts">
import { SlidersHorizontal, Trash2 } from '@lucide/svelte';
import { Button } from '$src/components/button/index.js';
import { Combobox } from '$src/components/combobox/index.js';
import Select from '$src/components/Select.svelte';
import { getI18n } from '$src/i18n/context.js';
import type { AgentModelBinding, CategoryMapping } from '$src/types/groups.js';
import { GROUP_TYPE_NATIVE, GROUP_TYPE_OMO, GROUP_TYPE_SLIM, type MappingKind } from '$src/utils/constants.js';
import type { SlimPreviewResult } from '$src/utils/slimPreviewHelper.js';

const i18n = getI18n();

let {
  type,
  tab,
  native,
  slim,
  omo,
  categories,
  extrasOnlyAgents,
  modelOptions,
  mappingOptions,
  mappingPlaceholder,
  catalogLoading,
  mergedPreviewJson,
  slimPreview,
  onTabChange,
  onAdd,
  onUpdate,
  onRemove,
  onOpenExtras,
  variantOptions,
}: {
  type: string;
  tab: MappingKind;
  native: AgentModelBinding[];
  slim: AgentModelBinding[];
  omo: AgentModelBinding[];
  categories: CategoryMapping[];
  extrasOnlyAgents: string[];
  modelOptions: { value: string; label?: string }[];
  mappingOptions: { value: string; hint?: string }[];
  mappingPlaceholder: string;
  catalogLoading: boolean;
  mergedPreviewJson: string;
  slimPreview: SlimPreviewResult | null;
  onTabChange: (tab: MappingKind) => void;
  onAdd: (kind: MappingKind) => void;
  onUpdate: (kind: MappingKind, index: number, field: string, value: string) => void;
  onRemove: (kind: MappingKind, index: number) => void;
  onOpenExtras: (agentName: string) => void;
  variantOptions: (ref: string, current?: string) => { value: string; label: string; disabled?: boolean }[];
} = $props();

const activeEntries = $derived(
  tab === GROUP_TYPE_NATIVE ? native : tab === GROUP_TYPE_SLIM ? slim : tab === GROUP_TYPE_OMO ? omo : categories,
);
</script>

<div class="field full">
  <div class="mappings-header">
    <div class="flex flex-wrap gap-2" role="tablist" aria-label={i18n.t('groupForm.mappings')}>
      {#if type === GROUP_TYPE_NATIVE}
        <Button
          type="button"
          size="sm"
          variant={tab === GROUP_TYPE_NATIVE ? 'default' : 'outline'}
          role="tab"
          aria-selected={tab === GROUP_TYPE_NATIVE}
          onclick={() => onTabChange(GROUP_TYPE_NATIVE)}
        >
          {i18n.t('groupForm.tabNative')}
        </Button>
      {/if}
      {#if type === GROUP_TYPE_SLIM}
        <Button
          type="button"
          size="sm"
          variant={tab === GROUP_TYPE_SLIM ? 'default' : 'outline'}
          role="tab"
          aria-selected={tab === GROUP_TYPE_SLIM}
          onclick={() => onTabChange(GROUP_TYPE_SLIM)}
        >
          {i18n.t('groupForm.tabSlim')}
        </Button>
      {/if}
      {#if type === GROUP_TYPE_OMO}
        <Button
          type="button"
          size="sm"
          variant={tab === GROUP_TYPE_OMO ? 'default' : 'outline'}
          role="tab"
          aria-selected={tab === GROUP_TYPE_OMO}
          onclick={() => onTabChange(GROUP_TYPE_OMO)}
        >
          {i18n.t('groupForm.tabOmo')}
        </Button>
        <Button
          type="button"
          size="sm"
          variant={tab === 'category' ? 'default' : 'outline'}
          role="tab"
          aria-selected={tab === 'category'}
          onclick={() => onTabChange('category')}
        >
          {i18n.t('groupForm.tabCategories')}
        </Button>
      {/if}
    </div>
    <Button type="button" size="sm" variant="outline" onclick={() => onAdd(tab)}
      >{i18n.t('groupForm.addMapping')}</Button
    >
  </div>

  {#each activeEntries as entry, index (`${tab}:${index}`)}
    <div class="mapping-row" class:mapping-row-slim={tab === GROUP_TYPE_SLIM}>
      <Combobox
        aria-label={i18n.t('groupForm.mappingName')}
        value={'agentName' in entry ? entry.agentName : entry.categoryName}
        options={mappingOptions}
        placeholder={mappingPlaceholder}
        onchange={(value) => onUpdate(tab, index, 'agentName' in entry ? 'agentName' : 'categoryName', value)}
      /><Select
        ariaLabel={i18n.t('groupForm.modelRef')}
        value={entry.modelRef}
        onchange={(value) => onUpdate(tab, index, 'modelRef', value)}
        options={modelOptions}
      /><Select
        ariaLabel={i18n.t('groupForm.mappingVariant')}
        value={entry.variant ?? ''}
        disabled={!entry.modelRef || catalogLoading}
        options={variantOptions(entry.modelRef, entry.variant)}
        onchange={(value) => onUpdate(tab, index, 'variant', value)}
      />
      {#if tab === GROUP_TYPE_SLIM}
        <Button
          type="button"
          size="icon-sm"
          variant="ghost"
          aria-label={i18n.t('groupForm.agentExtras')}
          onclick={() => onOpenExtras('agentName' in entry ? entry.agentName : '')}
          ><SlidersHorizontal size={14} /></Button
        >
      {/if}
      <Button
        type="button"
        size="icon-sm"
        variant="ghost"
        aria-label={i18n.t('groupForm.removeMapping')}
        onclick={() => onRemove(tab, index)}
        ><Trash2 size={14} /></Button
      >
    </div>
  {/each}

  {#if type === GROUP_TYPE_SLIM && extrasOnlyAgents.length}
    <div class="extras-only-agents">
      {#each extrasOnlyAgents as agentName (agentName)}
        <div class="mapping-row mapping-row-extras">
          <span class="extras-agent-name">{agentName}</span>
          <Button
            type="button"
            size="icon-sm"
            variant="ghost"
            aria-label={i18n.t('groupForm.agentExtras')}
            onclick={() => onOpenExtras(agentName)}
            ><SlidersHorizontal size={14} /></Button
          >
        </div>
      {/each}
    </div>
  {/if}

  {#if mergedPreviewJson && mergedPreviewJson !== '{}'}
    <div class="mt-4 rounded border border-[var(--border-default)]/50 bg-[var(--surface-input)]/40 p-3">
      <p class="mb-1 text-[11px] font-medium">{i18n.t('groupForm.mergedPreview')}</p>
      {#if type === GROUP_TYPE_SLIM && slimPreview?.errors.length}
        <p class="mb-2 text-[11px] font-medium text-[var(--status-error)]">{i18n.t('groupForm.slimPreviewErrors')}</p>
        <ul class="mb-2 list-inside list-disc text-[11px] text-[var(--status-error)]">
          {#each slimPreview.errors as err}
            <li>{err}</li>
          {/each}
        </ul>
      {/if}
      <pre
        class="overflow-x-auto whitespace-pre-wrap break-all font-[var(--font-mono)] text-[11px] leading-5"
      >{mergedPreviewJson}</pre>
    </div>
  {/if}
</div>
