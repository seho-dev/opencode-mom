<script lang="ts">
import { createForm } from '@tanstack/svelte-form';
import { untrack } from 'svelte';
import { z } from 'zod';
import { goto } from '$app/navigation';
import { Button } from '$src/components/button/index.js';
import FieldHelp from '$src/components/FieldHelp.svelte';
import FormActions from '$src/components/FormActions.svelte';
import Select from '$src/components/Select.svelte';
import { Switch } from '$src/components/switch/index.js';
import { getConfig } from '$src/config/context.js';
import { getI18n } from '$src/i18n/context.js';
import { toast } from '$src/shell/toast.svelte.js';
import type { CommandError } from '$src/types/app.js';
import type { AgentModelBinding, CategoryMapping, Group } from '$src/types/groups.js';
import {
  BUILTIN_CATEGORIES,
  GROUP_TYPE_NATIVE,
  GROUP_TYPE_OMO,
  GROUP_TYPE_OPTIONS,
  GROUP_TYPE_SLIM,
  type GroupType,
  type MappingKind,
} from '$src/utils/constants.js';
import { BUILTIN_AGENTS, buildModelVariants, prettyJson, safeParseJsonObject } from '$src/utils/index.js';
import { buildSlimPreview, mergeSlimLayers, serializeSlimPreview } from '$src/utils/slimPreviewHelper.js';
import GroupExtrasDialog from './GroupExtrasDialog.svelte';
import GroupMappingsPanel from './GroupMappingsPanel.svelte';
import GroupTypeDialog from './GroupTypeDialog.svelte';
import { buildModelOptions, buildVariantOptions, defaultTab } from './groupForm.js';

const config = getConfig();
const i18n = getI18n();
let { group, initialGroup }: { group?: Group; initialGroup?: Omit<Group, 'id' | 'updatedAt'> } = $props();
const source = $derived(group ?? initialGroup);
let writeWarning = $state<'applied' | 'partial' | 'unknown' | null>(null);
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
const allEntries = $derived([...native, ...slim, ...omo, ...categories]);
const modelOptions = $derived(
  buildModelOptions(config, allEntries, (name) => i18n.t('agents.optionUnavailable', { name })),
);

function variantOptions(ref: string, current?: string) {
  return buildVariantOptions(config, ref, current, i18n.t('agents.optionNone'), (name) =>
    i18n.t('agents.optionUnavailable', { name }),
  );
}

const copySourceGroup = $derived(copySource ? (config.groups?.find((g) => g.id === copySource) ?? null) : null);

// Binding layer only — baseline for extras diffing.
const slimDefaults = $derived(buildSlimPreview({ bindings: slim }));

// Merged previews — source as base, form overrides on top.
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

  // Baseline = binding layer only. Diff edited config against it; only persist intentional overrides.
  const baseline = slimDefaults.agents[agentName]?.config ?? {};
  const overrides: Record<string, unknown> = {};
  if (parsed) {
    for (const [k, v] of Object.entries(parsed)) {
      if (JSON.stringify(v) !== JSON.stringify(baseline[k])) overrides[k] = v;
    }
  }

  const next = { ...slimAgentConfig };
  if (Object.keys(overrides).length === 0) delete next[agentName];
  else next[agentName] = overrides;
  form.setFieldValue('slimAgentConfig', next);
  extrasOpen = false;
}

function discardExtras() {
  extrasError = '';
  extrasOpen = false;
}

// Agents in slimAgentConfig with no binding row — editable via extras dialog only.
const extrasOnlyAgents = $derived.by(() => {
  if (type !== GROUP_TYPE_SLIM) return [] as string[];
  const bound = new Set(slim.map((b) => b.agentName).filter(Boolean));
  return Object.keys(slimAgentConfig).filter((n) => !bound.has(n));
});

const copySourceOptions = $derived(
  (config.groups ?? []).filter((g) => g.id !== group?.id).map((g) => ({ value: g.id, label: g.name, hint: g.type })),
);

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
  // Clear selection so the preview uses the form's own fields after fill.
  copySource = null;
}

function updateSlimAgentConfigKey(oldName: string, newName: string) {
  if (!oldName || oldName === newName) return;
  const existing = slimAgentConfig[oldName];
  if (!existing) return;
  const next = { ...slimAgentConfig };
  delete next[oldName];
  if (newName) next[newName] = existing;
  form.setFieldValue('slimAgentConfig', next);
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
    toast({ variant: 'error', description: i18n.t('groupForm.noModelCatalog') });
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
  if (kind === GROUP_TYPE_SLIM)
    form.setFieldValue(
      'slim',
      slim.filter((_, i) => i !== index),
    );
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
          <Switch
            id="group-enabled"
            name={field.name}
            checked={field.state.value}
            onCheckedChange={(checked) => field.handleChange(checked)}
            onblur={field.handleBlur}
          />
          <label for="group-enabled">{i18n.t('common.enabled')}</label>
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
                    // Re-assert controlled state so checked always matches `type`.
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
      <div class="label-with-help">
        <label for="group-copy-source" class="field-label-text">{i18n.t('groupForm.copyFromGroup')}</label>
        <FieldHelp label={i18n.t('groupForm.copyFromGroup')} tip={i18n.t('groupForm.copyFromGroupHint')} />
      </div>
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
    </div>
    {#if config.providers.length === 0}
      <div class="state-banner error full" role="alert">
        {i18n.t('groupForm.noModels')}
      </div>
    {:else}
      <GroupMappingsPanel
        {type}
        {tab}
        {native}
        {slim}
        {omo}
        {categories}
        {extrasOnlyAgents}
        {modelOptions}
        {mappingOptions}
        {mappingPlaceholder}
        catalogLoading={config.catalogLoading}
        {mergedPreviewJson}
        {slimPreview}
        onTabChange={(t) => (tab = t)}
        onAdd={add}
        onUpdate={update}
        onRemove={remove}
        onOpenExtras={openExtras}
        {variantOptions}
      />
    {/if}
  </div>
  <FormActions
    ><Button href="/groups" variant="outline">{i18n.t('common.cancel')}</Button
    ><Button type="submit" disabled={config.saving || writeWarning !== null}>{i18n.t('groupForm.save')}</Button>
  </FormActions>
</form>

<GroupTypeDialog {pending} onResolve={resolve} />

<GroupExtrasDialog
  open={extrasOpen}
  agentName={extrasAgent}
  bind:text={extrasText}
  bind:error={extrasError}
  onApply={applyExtras}
  onDiscard={discardExtras}
/>
