import type { AgentModelBinding } from '$src/types/groups.js';
import { isJsonObject } from '$src/utils/index.js';

export interface SlimPreviewAgent {
  source: 'group';
  config: Record<string, unknown>;
}

export interface SlimPreviewResult {
  agents: Record<string, SlimPreviewAgent>;
  flat: Record<string, unknown>;
  errors: string[];
}

export interface SlimPreviewInput {
  bindings: AgentModelBinding[];
  extras?: Record<string, Record<string, unknown>>;
  // Optional source group layer merged in before the form's own bindings/extras.
  sourceBindings?: AgentModelBinding[];
  sourceExtras?: Record<string, Record<string, unknown>>;
}

export interface SlimMergeResult {
  bindings: AgentModelBinding[];
  extras: Record<string, Record<string, unknown>>;
}

function applyBindings(agents: Record<string, SlimPreviewAgent>, bindings: AgentModelBinding[]): void {
  for (const binding of bindings) {
    if (!binding.agentName.trim()) continue;
    const override: Record<string, unknown> = {};
    if (binding.modelRef.trim()) override['model'] = binding.modelRef;
    if (binding.variant?.trim()) override['variant'] = binding.variant;
    agents[binding.agentName] = {
      source: 'group',
      config: { ...(agents[binding.agentName]?.config ?? {}), ...override },
    };
  }
}

function applyExtras(agents: Record<string, SlimPreviewAgent>, extras: Record<string, Record<string, unknown>>): void {
  for (const [agentName, extraConfig] of Object.entries(extras)) {
    if (!isJsonObject(extraConfig)) continue;
    const existing = agents[agentName]?.config ?? {};
    agents[agentName] = { source: 'group', config: { ...existing, ...extraConfig } };
  }
}

// Build the merged preview from an optional source group layer plus the group's own bindings and extras.
// Layer order: source bindings → source extras → form bindings → form extras (each layer wins over prior).
// Preset inheritance is removed: a Slim group's agent config is fully explicit.
export function buildSlimPreview(input: SlimPreviewInput): SlimPreviewResult {
  const agents: Record<string, SlimPreviewAgent> = {};

  if (input.sourceBindings) applyBindings(agents, input.sourceBindings);
  if (input.sourceExtras) applyExtras(agents, input.sourceExtras);
  applyBindings(agents, input.bindings);
  if (input.extras) applyExtras(agents, input.extras);

  return { agents, flat: {}, errors: [] };
}

// Flatten source + form into concrete bindings/extras for persistence.
// The form's rows win over source rows of the same agent name.
export function mergeSlimLayers(input: SlimPreviewInput): SlimMergeResult {
  // Merge bindings: source first, form rows override by agentName.
  const bindingMap = new Map<string, AgentModelBinding>();
  for (const b of input.sourceBindings ?? []) {
    if (b.agentName.trim()) bindingMap.set(b.agentName, b);
  }
  for (const b of input.bindings) {
    if (b.agentName.trim()) bindingMap.set(b.agentName, b);
  }
  const bindings = [...bindingMap.values()];

  // Merge extras: source first, form extras override by agentName.
  const extras: Record<string, Record<string, unknown>> = {
    ...(input.sourceExtras ?? {}),
    ...input.extras,
  };

  return { bindings, extras };
}

// Serialize the preview into a stable pretty-printed string for the read-only preview block.
export function serializeSlimPreview(result: SlimPreviewResult): string {
  const out: Record<string, unknown> = { ...result.flat };
  const agentsObj: Record<string, unknown> = {};
  for (const [name, agent] of Object.entries(result.agents)) {
    agentsObj[name] = agent.config;
  }
  if (Object.keys(agentsObj).length) out['agents'] = agentsObj;
  return JSON.stringify(out, null, 2);
}
