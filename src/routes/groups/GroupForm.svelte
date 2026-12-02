<script lang="ts">
import { SlidersHorizontal, Trash2 } from '@lucide/svelte';
import { createForm } from '@tanstack/svelte-form';
import { untrack } from 'svelte';
import { z } from 'zod';
import { goto } from '$app/navigation';
import { Button } from '$src/components/button/index.js';
import { Combobox } from '$src/components/combobox/index.js';
import * as Dialog from '$src/components/dialog/index.js';
import FormActions from '$src/components/FormActions.svelte';
import Select from '$src/components/Select.svelte';
import { getConfig } from '$src/config/context.js';
import { getI18n } from '$src/i18n/context.js';
import { toast } from '$src/shell/toast.svelte.js';
import type { CommandError } from '$src/types/app.js';
import type { AgentModelBinding, CategoryMapping, Group } from '$src/types/groups.js';
import {
  BUILTIN_CATEGORIES,
  GROUP_TYPE_LABELS,
  GROUP_TYPE_NATIVE,
  GROUP_TYPE_OMO,
  GROUP_TYPE_OPTIONS,
  GROUP_TYPE_SLIM,
  type GroupType,
  type MappingKind,
} from '$src/utils/constants.js';
import { BUILTIN_AGENTS, buildModelVariants, prettyJson, safeParseJsonObject } from '$src/utils/index.js';
import { buildSlimPreview, mergeSlimLayers, serializeSlimPreview } from '$src/utils/slimPreviewHelper.js';

const config = getConfig();
const i18n = getI18n();
let { group, initialGroup }: { group?: Group; initialGroup?: Omit<Group, 'id' | 'updatedAt'> } = $props();
const source = $derived(group ?? initialGroup);
let writeWarning = $state<'applied' | 'partial' | 'unknown' | null>(null);
// ID of the selected copy source.
let copySource = $state<string | null>(null);
// extras mini-dialog state
let extrasOpen = $state(false);
let extrasAgent = $state('');
let extrasText = $state('');
let extrasError = $state('');
const defaultValues = $derived({
  name: source?.name ?? '',
  description: source?.description ?? '',
  type: source?.type ?? config.preferences.defaultPlugin ?? GROUP_TYPE_NATIVE,
  native: source?.openCodeAgentOverrides ?? ([] as AgentModelBinding[]),
  slim: source?.slimAgentOverrides ?? ([] as AgentModelBinding[]),
  omo: source?.omoAgentOverrides ?? ([] as AgentModelBinding[]),
  categories: source?.omoCategoryMappings ?? ([] as CategoryMapping[]),
  isEnabled: source?.isEnabled ?? false,
  slimAgentConfig: source?.slimAgentConfig ?? ({} as Record<string, Record<string, unknown>>),
});
const form = createForm(() => ({
  defaultValues,

  validators: {
    onChange: z.object({
      name: z.string().trim().min(1, i18n.t('groupForm.nameRequired')),
      description: z.string(),
      type: z.enum(GROUP_TYPE_OPTIONS.map((option) => option.value)),
      native: z.array(z.custom<AgentModelBinding>()),
      slim: z.array(z.custom<AgentModelBinding>()),
      omo: z.array(z.custom<AgentModelBinding>()),
      categories: z.array(z.custom<CategoryMapping>()),
      isEnabled: z.boolean(),
      slimAgentConfig: z.custom<Record<string, Record<string, unknown>>>(),
    }),
  },

  onSubmit: async ({ value }) => {
    if (config.saving || writeWarning) return;
    let id = group?.id;
    const updatedAt = group?.updatedAt ?? new Date().toISOString();

    if (!id) {
      if (!globalThis.crypto?.randomUUID) {
        toast({ variant: 'error', description: i18n.t('groupForm.noRandomUuid') });
        return;
      }

      id = globalThis.crypto.randomUUID();
    }

    try {
      // Merge source group's layers into saved values so the new group is fully self-contained.
      let savedNative = value.native;
      let savedSlim = value.slim;
      let savedOmo = value.omo;
      let savedCategories = value.categories;
      let savedSlimConfig = value.slimAgentConfig;
      if (copySourceGroup) {
        const src = copySourceGroup;
        if (value.type === GROUP_TYPE_NATIVE) {
          const map = new Map(
            (src.openCodeAgentOverrides ?? []).filter((b) => b.agentName.trim()).map((b) => [b.agentName, b]),
          );
          for (const b of value.native) if (b.agentName.trim()) map.set(b.agentName, b);
          savedNative = [...map.values()];
        }
        if (value.type === GROUP_TYPE_SLIM && src.type === GROUP_TYPE_SLIM) {
          const merged = mergeSlimLayers({
            sourceBindings: src.slimAgentOverrides ?? [],
            sourceExtras: src.slimAgentConfig ?? {},
            bindings: value.slim,
            extras: value.slimAgentConfig,
          });
          savedSlim = merged.bindings;
          savedSlimConfig = merged.extras;
        }
        if (value.type === GROUP_TYPE_OMO) {
          const omoMap = new Map(
            (src.omoAgentOverrides ?? []).filter((b) => b.agentName.trim()).map((b) => [b.agentName, b]),
          );
          for (const b of value.omo) if (b.agentName.trim()) omoMap.set(b.agentName, b);
          savedOmo = [...omoMap.values()];
          const catMap = new Map(
            (src.omoCategoryMappings ?? []).filter((b) => b.categoryName.trim()).map((b) => [b.categoryName, b]),
          );
          for (const b of value.categories) if (b.categoryName.trim()) catMap.set(b.categoryName, b);
          savedCategories = [...catMap.values()];
        }
      }
      await config.saveGroup({
        id,
        name: value.name.trim(),
        description: value.description,
        type: value.type,
        openCodeAgentOverrides: savedNative,
        slimAgentOverrides: savedSlim.length ? savedSlim : null,
        omoAgentOverrides: savedOmo.length ? savedOmo : null,
        omoCategoryMappings: savedCategories.length ? savedCategories : null,
        slimAgentConfig:
          value.type === GROUP_TYPE_SLIM && Object.keys(savedSlimConfig).length ? savedSlimConfig : undefined,
        isEnabled: value.isEnabled,
        updatedAt,
      });
    } catch (cause) {
      const disposition = (cause as CommandError)?.outcome?.disposition;
      if (disposition === 'applied' || disposition === 'partial') writeWarning = disposition;
      else if (disposition === 'unknown' || !disposition) writeWarning = 'unknown';
      return;
    }
    void goto('/groups').catch(() => toast({ variant: 'error', description: i18n.t('editor.savedNavigationFailed') }));
  },
}));
const values = form.useSelector((state) => state.values);
const type = $derived(values.current.type);
const native = $derived(values.current.native);
const slim = $derived(values.current.slim);
const omo = $derived(values.current.omo);
const categories = $derived(values.current.categories);
const slimAgentConfig = $derived(values.current.slimAgentConfig);
let initialized = $state('');
let seenReset = $state(-1);
let tab = $state<MappingKind>(
  defaultTab(untrack(() => initialGroup?.type ?? config.preferences.defaultPlugin ?? GROUP_TYPE_NATIVE)),
);
let pending = $state<GroupType | null>(null);
$effect(() => {
  const recovery = config.draftRecovery;
  if (recovery?.operation !== 'saveGroup' && recovery?.operation !== 'switchGroup') return;
  const disposition = recovery.error.outcome?.disposition;
  if (disposition === 'applied' || disposition === 'partial') writeWarning = disposition;
  else if (disposition === 'unknown' || !disposition) writeWarning = 'unknown';
});
const builtinSystem = $derived(tab === GROUP_TYPE_SLIM || tab === GROUP_TYPE_OMO ? tab : null);
const mappingOptions = $derived(
  tab === GROUP_TYPE_NATIVE
    ? config.agents.map((agent) => ({ value: agent.id, hint: agent.description ?? agent.mode }))
    : builtinSystem
      ? BUILTIN_AGENTS.filter((agent) => agent.system === builtinSystem).map((agent) => ({
          value: agent.id,
          hint: agent.description,
        }))
      : BUILTIN_CATEGORIES.map((category) => ({ value: category })),
);
const mappingPlaceholder = $derived(
  tab === 'category' ? i18n.t('groupForm.selectCategory') : i18n.t('groupForm.selectAgent'),
);
// Model refs come from the CLI catalog plus already-bound refs missing from a stale catalog.
const modelOptions = $derived.by(() => {
  const options: { value: string; label?: string }[] = config.catalogModels().map((entry) => ({ value: entry.ref }));
  const known = new Set(options.map((option) => option.value));

  for (const entry of [...native, ...slim, ...omo, ...categories]) {
    if (entry.modelRef && !known.has(entry.modelRef)) {
      known.add(entry.modelRef);
      options.push({ value: entry.modelRef, label: i18n.t('agents.optionUnavailable', { name: entry.modelRef }) });
    }
  }

  return options;
});

// Variant choices come from the selected model's catalog entry; keep an out-of-catalog value selectable-but-flagged.
function variantOptions(ref: string, current?: string): { value: string; label: string; disabled?: boolean }[] {
  const names = buildModelVariants(config.catalogModels(), config.models(), ref);
  const options: { value: string; label: string; disabled?: boolean }[] = [
    { value: '', label: i18n.t('agents.optionNone') },
    ...names.map((name) => ({ value: name, label: name })),
  ];

  if (current && !names.includes(current)) {
    options.push({ value: current, label: i18n.t('agents.optionUnavailable', { name: current }), disabled: true });
  }

  return options;
}

// Source group selected via the copy-from combobox
const copySourceGroup = $derived(copySource ? (config.groups?.find((g) => g.id === copySource) ?? null) : null);

// Binding layer only — the form's own values. Baseline for extras diffing.
const slimDefaults = $derived(buildSlimPreview({ bindings: slim }));

// Merged preview rows — source as base, form overrides on top (by agent/category name).
// Valid for all group types; shown whenever there is something to display.
const mergedNative = $derived.by(() => {
  const map = new Map<string, (typeof native)[0]>();
  for (const b of copySourceGroup?.openCodeAgentOverrides ?? []) if (b.agentName.trim()) map.set(b.agentName, b);
  for (const b of native) if (b.agentName.trim()) map.set(b.agentName, b);
  return [...map.values()];
});
const mergedOmo = $derived.by(() => {
  const map = new Map<string, (typeof omo)[0]>();
  for (const b of copySourceGroup?.omoAgentOverrides ?? []) if (b.agentName.trim()) map.set(b.agentName, b);
  for (const b of omo) if (b.agentName.trim()) map.set(b.agentName, b);
  return [...map.values()];
});
const mergedCategories = $derived.by(() => {
  const map = new Map<string, (typeof categories)[0]>();
  for (const b of copySourceGroup?.omoCategoryMappings ?? []) if (b.categoryName.trim()) map.set(b.categoryName, b);
  for (const b of categories) if (b.categoryName.trim()) map.set(b.categoryName, b);
  return [...map.values()];
});

// Slim preview: source layer + form bindings/extras.
const slimPreview = $derived(
  buildSlimPreview({
    sourceBindings: copySourceGroup?.type === GROUP_TYPE_SLIM ? (copySourceGroup.slimAgentOverrides ?? []) : undefined,
    sourceExtras: copySourceGroup?.type === GROUP_TYPE_SLIM ? (copySourceGroup.slimAgentConfig ?? {}) : undefined,
    bindings: slim,
    extras: slimAgentConfig,
  }),
);
const slimPreviewText = $derived(serializeSlimPreview(slimPreview));

// Flat rows for the universal preview block: { key, label, model, variant? }
// Merged preview JSON for all group types — shown as a read-only <pre> block.
const mergedPreviewJson = $derived.by(() => {
  if (type === GROUP_TYPE_SLIM) return slimPreviewText;
  const out: Record<string, unknown> = {};
  if (type === GROUP_TYPE_NATIVE) {
    for (const b of mergedNative) {
      const v: Record<string, unknown> = { model: b.modelRef };
      if (b.variant) v['variant'] = b.variant;
      out[b.agentName] = v;
    }
  } else if (type === GROUP_TYPE_OMO) {
    for (const b of mergedOmo) {
      const v: Record<string, unknown> = { model: b.modelRef };
      if (b.variant) v['variant'] = b.variant;
      out[b.agentName] = v;
    }
    for (const b of mergedCategories) {
      const v: Record<string, unknown> = { model: b.modelRef };
      if (b.variant) v['variant'] = b.variant;
      out[b.categoryName] = v;
    }
  }
  return JSON.stringify(out, null, 2);
});

function openExtras(agentName: string) {
  extrasAgent = agentName;
  // Pre-populate with the full merged config (binding + existing extras).
  const mergedEntry = slimPreview?.agents[agentName];
  const mergedConfig = mergedEntry ? mergedEntry.config : (slimAgentConfig[agentName] ?? {});
  extrasText = prettyJson(mergedConfig);
  extrasError = '';
  extrasOpen = true;
}

function applyExtras() {
  const agentName = extrasAgent;
  if (!agentName) {
    extrasOpen = false;
    return;
  }
  const parsed = safeParseJsonObject(extrasText);
  if (extrasText.trim() && extrasText.trim() !== '{}' && parsed === null) {
    extrasError = i18n.t('groupForm.agentExtrasInvalid');
    return;
  }
  extrasError = '';

  // Baseline = binding layer only (no extras). Diff edited config against it;
  // only persist keys that differ — intentional overrides. Keys matching the
  // binding baseline are dropped so they can be cleared later without stale extras.
  const baseline = slimDefaults.agents[agentName]?.config ?? {};

  const overrides: Record<string, unknown> = {};
  if (parsed) {
    for (const [k, v] of Object.entries(parsed)) {
      // Keep key if value differs from baseline (deep comparison via JSON for simplicity).
      if (JSON.stringify(v) !== JSON.stringify(baseline[k])) {
        overrides[k] = v;
      }
    }
  }

  const next = { ...slimAgentConfig };
  if (Object.keys(overrides).length === 0) {
    delete next[agentName];
  } else {
    next[agentName] = overrides;
  }
  form.setFieldValue('slimAgentConfig', next);
  extrasOpen = false;
}

function discardExtras() {
  extrasError = '';
  extrasOpen = false;
}

// Agents in slimAgentConfig with no binding row — editable via the extras dialog
const extrasOnlyAgents = $derived.by(() => {
  if (type !== GROUP_TYPE_SLIM) return [] as string[];
  const bound = new Set(slim.map((b) => b.agentName).filter(Boolean));
  return Object.keys(slimAgentConfig).filter((n) => !bound.has(n));
});

// Groups available as copy sources: all groups excluding the one being edited
const copySourceOptions = $derived(
  (config.groups ?? []).filter((g) => g.id !== group?.id).map((g) => ({ value: g.id, label: g.name, hint: g.type })),
);

// Fill draft: copies config fields from the selected source into form; identity fields untouched
function fillDraft() {
  if (!copySourceGroup) return;
  const src = structuredClone($state.snapshot(copySourceGroup));
  form.setFieldValue('type', src.type);
  form.setFieldValue('native', src.openCodeAgentOverrides ?? []);
  form.setFieldValue('slim', src.slimAgentOverrides ?? []);
  form.setFieldValue('omo', src.omoAgentOverrides ?? []);
  form.setFieldValue('categories', src.omoCategoryMappings ?? []);
  form.setFieldValue('slimAgentConfig', src.slimAgentConfig ?? {});
  tab = defaultTab(src.type);
  toast({ variant: 'success', description: i18n.t('groupForm.fillDraftDone', { name: src.name }) });
  // Clear selection so the preview uses the form's own fields after fill,
  // preventing a resurrected baseline from overriding deliberate deletions.
  copySource = null;
}

// Rename slimAgentConfig key when an agent binding's name changes
function updateSlimAgentConfigKey(oldName: string, newName: string) {
  if (!oldName || oldName === newName) return;
  const existing = slimAgentConfig[oldName];
  if (!existing) return;
  const next = { ...slimAgentConfig };
  delete next[oldName];
  if (newName) next[newName] = existing;
  form.setFieldValue('slimAgentConfig', next);
}

function defaultTab(value: GroupType): MappingKind {
  if (value === GROUP_TYPE_SLIM) return GROUP_TYPE_SLIM;

  if (value === GROUP_TYPE_OMO) return GROUP_TYPE_OMO;

  return GROUP_TYPE_NATIVE;
}

function loadGroup() {
  if (!group) return;

  initialized = group.id;
  form.reset(defaultValues);
  tab = defaultTab(group.type);
  pending = null;
}

$effect(() => {
  if (!group) return;

  if (initialized !== group.id) {
    seenReset = config.formResetVersion;
    loadGroup();
  } else if (seenReset !== config.formResetVersion) {
    seenReset = config.formResetVersion;
    loadGroup();
  }
});

function changeType(next: GroupType) {
  const has =
    (type === GROUP_TYPE_NATIVE && native.length > 0) ||
    (type === GROUP_TYPE_SLIM && slim.length > 0) ||
    (type === GROUP_TYPE_OMO && omo.length + categories.length > 0);

  if (next !== type && has) {
    pending = next;
    return;
  }

  form.setFieldValue('type', next);
  tab = defaultTab(next);
}

function resolve(choice: 'confirm' | 'cancel') {
  if (choice === 'confirm' && pending) {
    form.setFieldValue('type', pending);
    tab = defaultTab(pending);
  }

  pending = null;
}

function add(kind: MappingKind) {
  const model = config.catalogModels()[0]?.ref;

  if (!model) {
    toast({
      variant: 'error',
      description: i18n.t('groupForm.noModelCatalog'),
    });
    return;
  }

  if (kind === GROUP_TYPE_NATIVE) form.setFieldValue('native', [...native, { agentName: '', modelRef: model }]);
  if (kind === GROUP_TYPE_SLIM) form.setFieldValue('slim', [...slim, { agentName: '', modelRef: model }]);
  if (kind === GROUP_TYPE_OMO) form.setFieldValue('omo', [...omo, { agentName: '', modelRef: model }]);
  if (kind === 'category') form.setFieldValue('categories', [...categories, { categoryName: '', modelRef: model }]);
}

function update(kind: MappingKind, index: number, field: string, value: string) {
  const list =
    kind === GROUP_TYPE_NATIVE ? native : kind === GROUP_TYPE_SLIM ? slim : kind === GROUP_TYPE_OMO ? omo : categories;
  const prevEntry = list[index];
  const next = list.map((entry, i) => {
    if (i !== index) return entry;

    if (
      field === 'modelRef' &&
      entry.variant &&
      !buildModelVariants(config.catalogModels(), config.models(), value).includes(entry.variant)
    ) {
      return { ...entry, modelRef: value, variant: '' };
    }

    return { ...entry, [field]: value };
  });

  if (kind === GROUP_TYPE_NATIVE) form.setFieldValue('native', next as AgentModelBinding[]);
  if (kind === GROUP_TYPE_SLIM) {
    form.setFieldValue('slim', next as AgentModelBinding[]);
    // keep slimAgentConfig key in sync when the agent name changes
    if (field === 'agentName' && prevEntry && 'agentName' in prevEntry) {
      updateSlimAgentConfigKey(prevEntry.agentName, value);
    }
  }
  if (kind === GROUP_TYPE_OMO) form.setFieldValue('omo', next as AgentModelBinding[]);
  if (kind === 'category') form.setFieldValue('categories', next as CategoryMapping[]);
}

function remove(kind: MappingKind, index: number) {
  if (kind === GROUP_TYPE_NATIVE)
    form.setFieldValue(
      'native',
      native.filter((_, i) => i !== index),
    );

  if (kind === GROUP_TYPE_SLIM) {
    form.setFieldValue(
      'slim',
      slim.filter((_, i) => i !== index),
    );
    // extras are keyed independently; removing a binding row leaves them intact
  }

  if (kind === GROUP_TYPE_OMO)
    form.setFieldValue(
      'omo',
      omo.filter((_, i) => i !== index),
    );

  if (kind === 'category')
    form.setFieldValue(
      'categories',
      categories.filter((_, i) => i !== index),
    );
}
</script>

<form
  class="panel form-panel"
  novalidate
  onsubmit={(event) => {
    event.preventDefault();
    form.handleSubmit();
  }}
>
  <div class="form-body form-grid">
    {#if writeWarning}
      <div class="state-banner error" role="alert">
        <p>{i18n.t('groups.writesFenced')}</p>
        <Button
          variant="outline"
          size="sm"
          disabled={config.loading || config.saving}
          onclick={() => config.refresh(true)}
        >
          {i18n.t('groups.refreshConfiguration')}
        </Button>
      </div>
    {/if}
    <div class="field">
      <form.Field name="name">
        {#snippet children(field)}
          <label for="group-name"
            >{i18n.t('groupForm.groupName')}<span class="field-required" aria-hidden="true">*</span></label
          ><input
            id="group-name"
            name={field.name}
            value={field.state.value}
            required
            aria-invalid={field.state.meta.errors.length ? 'true' : undefined}
            aria-describedby={field.state.meta.errors.length ? 'group-name-error' : undefined}
            oninput={(event) => field.handleChange(event.currentTarget.value)}
            onblur={field.handleBlur}
          >
          {#if field.state.meta.errors.length}
            <p id="group-name-error" class="field-error" role="alert">{field.state.meta.errors[0]?.message}</p>
          {/if}
        {/snippet}
      </form.Field>
    </div>
    <div class="field">
      <form.Field name="description">
        {#snippet children(field)}
          <label for="group-description">{i18n.t('groupForm.description')}</label>
          <input
            id="group-description"
            name={field.name}
            value={field.state.value}
            oninput={(event) => field.handleChange(event.currentTarget.value)}
            onblur={field.handleBlur}
          >
        {/snippet}
      </form.Field>
    </div>
    <form.Field name="isEnabled">
      {#snippet children(field)}
        <div class="check-row full">
          <input
            type="checkbox"
            id="group-enabled"
            name={field.name}
            checked={field.state.value}
            onchange={(event) => field.handleChange(event.currentTarget.checked)}
            onblur={field.handleBlur}
            class="cursor-pointer"
          >
          <label for="group-enabled" class="cursor-pointer text-[11px] text-[var(--text-secondary)]"
            >{i18n.t('groupForm.enable')}</label
          >
        </div>
      {/snippet}
    </form.Field>
    <fieldset class="group-fieldset full">
      <legend>{i18n.t('groupForm.groupType')}</legend>
      <div class="architecture-grid" role="radiogroup" aria-label={i18n.t('groupForm.groupType')}>
        <form.Field name="type">
          {#snippet children(field)}
            {#each GROUP_TYPE_OPTIONS as option}
              <label class:active={field.state.value === option.value} class="architecture-card"
                ><input
                  type="radio"
                  name="group-type"
                  value={option.value}
                  checked={field.state.value === option.value}
                  onchange={(event) => {
                    changeType(option.value);
                    // Native radios toggle before the type switch is confirmed; re-assert the
                    // controlled state so the checked input always matches `type`.
                    for (const input of event.currentTarget.closest('.architecture-grid')?.querySelectorAll('input') ??
                      []) {
                      input.checked = input.value === form.state.values.type;
                    }
                  }}
                ><span>{i18n.t(option.label)}</span></label
              >
            {/each}
          {/snippet}
        </form.Field>
      </div>
    </fieldset>
    <div class="field full">
      <div class="copy-row">
        <label for="group-copy-source" class="field-label-text flex-none whitespace-nowrap"
          >{i18n.t('groupForm.copyFromGroup')}</label
        >
        <Select
          id="group-copy-source"
          ariaLabel={i18n.t('groupForm.copyFromGroup')}
          value={copySource ?? ''}
          options={copySourceOptions}
          placeholder={i18n.t('groupForm.copyFromGroup')}
          alwaysSearch
          stacked
          onchange={(value) => {
            copySource = value || null;
            if (copySource) fillDraft();
          }}
        />
        <Button
          type="button"
          size="sm"
          variant="outline"
          class="flex-none"
          disabled={!copySourceGroup}
          onclick={fillDraft}
          >{i18n.t('groupForm.fillDraft')}</Button
        >
      </div>
    </div>
    {#if config.providers.length === 0}
      <div class="state-banner error full" role="alert">
        {i18n.t('groupForm.noModels')}
      </div>
    {:else}
      <div class="field full">
        <div class="mappings-header">
          <div class="tabs" role="tablist" aria-label={i18n.t('groupForm.mappings')}>
            {#if type === GROUP_TYPE_NATIVE}
              <button
                type="button"
                role="tab"
                aria-selected={tab === GROUP_TYPE_NATIVE}
                onclick={() => (tab = GROUP_TYPE_NATIVE)}
              >
                {i18n.t('groupForm.tabNative')}
              </button>
            {/if}
            {#if type === GROUP_TYPE_SLIM}
              <button
                type="button"
                role="tab"
                aria-selected={tab === GROUP_TYPE_SLIM}
                onclick={() => (tab = GROUP_TYPE_SLIM)}
              >
                {i18n.t('groupForm.tabSlim')}
              </button>
            {/if}
            {#if type === GROUP_TYPE_OMO}
              <button
                type="button"
                role="tab"
                aria-selected={tab === GROUP_TYPE_OMO}
                onclick={() => (tab = GROUP_TYPE_OMO)}
              >
                {i18n.t('groupForm.tabOmo')}
              </button><button
                type="button"
                role="tab"
                aria-selected={tab === 'category'}
                onclick={() => (tab = 'category')}
              >
                {i18n.t('groupForm.tabCategories')}
              </button>
            {/if}
          </div>
          <Button type="button" size="sm" variant="outline" onclick={() => add(tab)}
            >{i18n.t('groupForm.addMapping')}</Button
          >
        </div>
        {#each tab === GROUP_TYPE_NATIVE ? native : tab === GROUP_TYPE_SLIM ? slim : tab === GROUP_TYPE_OMO ? omo : categories as entry, index (`${tab}:${index}`)}
          <div class="mapping-row" class:mapping-row-slim={tab === GROUP_TYPE_SLIM}>
            <Combobox
              aria-label={i18n.t('groupForm.mappingName')}
              value={'agentName' in entry ? entry.agentName : entry.categoryName}
              options={mappingOptions}
              placeholder={mappingPlaceholder}
              onchange={(value) => update(tab, index, 'agentName' in entry ? 'agentName' : 'categoryName', value)}
            /><Select
              ariaLabel={i18n.t('groupForm.modelRef')}
              value={entry.modelRef}
              onchange={(value) => update(tab, index, 'modelRef', value)}
              options={modelOptions}
            /><Select
              ariaLabel={i18n.t('groupForm.mappingVariant')}
              value={entry.variant ?? ''}
              disabled={!entry.modelRef || config.catalogLoading}
              options={variantOptions(entry.modelRef, entry.variant)}
              onchange={(value) => update(tab, index, 'variant', value)}
            />
            {#if tab === GROUP_TYPE_SLIM}
              <Button
                type="button"
                size="icon-sm"
                variant="ghost"
                aria-label={i18n.t('groupForm.agentExtras')}
                onclick={() => openExtras('agentName' in entry ? entry.agentName : '')}
                ><SlidersHorizontal size={14} /></Button
              >
            {/if}
            <Button
              type="button"
              size="icon-sm"
              variant="ghost"
              aria-label={i18n.t('groupForm.removeMapping')}
              onclick={() => remove(tab, index)}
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
                  onclick={() => openExtras(agentName)}
                  ><SlidersHorizontal size={14} /></Button
                >
              </div>
            {/each}
          </div>
        {/if}
        {#if mergedPreviewJson && mergedPreviewJson !== '{}'}
          <div class="mt-4 rounded border border-[var(--border-default)]/50 bg-[var(--surface-input)]/40 p-3">
            <p class="mb-1 text-[11px] font-medium">{i18n.t('groupForm.mergedPreview')}</p>
            {#if type === GROUP_TYPE_SLIM && slimPreview.errors.length}
              <p class="mb-2 text-[11px] font-medium text-[var(--error)]">{i18n.t('groupForm.slimPreviewErrors')}</p>
              <ul class="mb-2 list-inside list-disc text-[11px] text-[var(--error)]">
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
    {/if}
  </div>
  <FormActions
    ><Button href="/groups" variant="outline">{i18n.t('common.cancel')}</Button
    ><Button type="submit" disabled={config.saving || writeWarning !== null}>{i18n.t('groupForm.save')}</Button>
  </FormActions>
</form>

<Dialog.Root
  open={pending !== null}
  onOpenChange={(open) => {
    if (!open) resolve('cancel');
  }}
>
  <Dialog.Content class="max-h-[calc(100vh-64px)] max-w-[560px] overflow-y-auto">
    <Dialog.Header>
      <Dialog.Title>{i18n.t('groupForm.switchTitle')}</Dialog.Title>
      <Dialog.Description
        >{i18n.t('groupForm.switchDescription', {
          type: pending ? i18n.t(GROUP_TYPE_LABELS[pending]) : '',
        })}</Dialog.Description
      >
    </Dialog.Header>
    <Dialog.Footer>
      <Button variant="outline" onclick={() => resolve('cancel')}>{i18n.t('common.cancel')}</Button
      ><Button onclick={() => resolve('confirm')}>{i18n.t('common.confirm')}</Button>
    </Dialog.Footer>
  </Dialog.Content>
</Dialog.Root>

<!-- per-agent extras JSON editor -->
<Dialog.Root
  open={extrasOpen}
  onOpenChange={(open) => {
    if (!open) extrasOpen = false;
  }}
>
  <Dialog.Content class="max-w-[480px]">
    <Dialog.Header>
      <Dialog.Title>{i18n.t('groupForm.agentExtrasTitle', { name: extrasAgent || '?' })}</Dialog.Title>
      <Dialog.Description>{i18n.t('groupForm.agentExtrasHint')}</Dialog.Description>
    </Dialog.Header>
    <div class="flex flex-col gap-2 px-1 py-2">
      {#if extrasError}
        <p class="field-error" role="alert">{extrasError}</p>
      {/if}
      <textarea
        class="!min-h-40 resize-y font-[var(--font-mono)] text-xs leading-6"
        bind:value={extrasText}
        autocomplete="off"
        spellcheck="false"
        oninput={() => { extrasError = ''; }}
      ></textarea>
    </div>
    <Dialog.Footer>
      <Button type="button" variant="ghost" onclick={discardExtras}>{i18n.t('common.close')}</Button>
      <Button type="button" onclick={applyExtras}>{i18n.t('groupForm.agentExtrasApply')}</Button>
    </Dialog.Footer>
  </Dialog.Content>
</Dialog.Root>
