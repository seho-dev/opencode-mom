import type { ConfigStore } from '$src/config/store.svelte.js';
import type { AgentModelBinding, CategoryMapping, Group } from '$src/types/groups.js';
import {
  GROUP_TYPE_NATIVE,
  GROUP_TYPE_OMO,
  GROUP_TYPE_SLIM,
  type GroupType,
  type MappingKind,
} from '$src/utils/constants.js';
import { buildModelVariants } from '$src/utils/index.js';

export type { GroupType, MappingKind };

export function defaultTab(value: GroupType): MappingKind {
  if (value === GROUP_TYPE_SLIM) return GROUP_TYPE_SLIM;
  if (value === GROUP_TYPE_OMO) return GROUP_TYPE_OMO;
  return GROUP_TYPE_NATIVE;
}

/** Variant choices for a model ref; keeps out-of-catalog current value selectable-but-flagged. */
export function buildVariantOptions(
  config: ConfigStore,
  ref: string,
  current: string | undefined,
  noneLabel: string,
  unavailableLabel: (name: string) => string,
): { value: string; label: string; disabled?: boolean }[] {
  const names = buildModelVariants(config.catalogModels(), config.models(), ref);
  const options: { value: string; label: string; disabled?: boolean }[] = [
    { value: '', label: noneLabel },
    ...names.map((name) => ({ value: name, label: name })),
  ];
  if (current && !names.includes(current)) {
    options.push({ value: current, label: unavailableLabel(current), disabled: true });
  }
  return options;
}

/** Merged model options: catalog refs + any already-bound refs missing from a stale catalog. */
export function buildModelOptions(
  config: ConfigStore,
  entries: (AgentModelBinding | CategoryMapping)[],
  unavailableLabel: (name: string) => string,
): { value: string; label?: string }[] {
  const options: { value: string; label?: string }[] = config.catalogModels().map((entry) => ({ value: entry.ref }));
  const known = new Set(options.map((o) => o.value));
  for (const entry of entries) {
    if (entry.modelRef && !known.has(entry.modelRef)) {
      known.add(entry.modelRef);
      options.push({ value: entry.modelRef, label: unavailableLabel(entry.modelRef) });
    }
  }
  return options;
}
