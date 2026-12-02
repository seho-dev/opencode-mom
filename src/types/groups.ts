import type { GroupType, MappingKind } from '$src/utils/constants.js';
import type { ModelRef } from './models.js';

export type { GroupType, MappingKind };

export interface AgentModelBinding {
  agentName: string;
  modelRef: ModelRef;
  variant?: string;
}

export interface CategoryMapping {
  categoryName: string;
  modelRef: ModelRef;
  variant?: string;
}

export interface Group {
  id: string;
  name: string;
  description: string;
  type: GroupType;
  openCodeAgentOverrides: AgentModelBinding[];
  slimAgentOverrides: AgentModelBinding[] | null;
  omoAgentOverrides: AgentModelBinding[] | null;
  omoCategoryMappings: CategoryMapping[] | null;
  /** Per-agent Slim config overrides applied on top of model bindings. */
  slimAgentConfig?: Record<string, Record<string, unknown>>;
  isEnabled: boolean;
  updatedAt: string;
}

export interface SlimPreset {
  name: string;
  config: Record<string, unknown>;
}
