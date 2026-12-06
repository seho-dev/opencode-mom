export type ModelRef = `${string}/${string}`;

// Shared editor envelope and field operations (editor.ts merged here;
// providers.ts and model consumers import these from models.js)
export type FieldOp<T> = { op: 'preserve' } | { op: 'replace'; value: T } | { op: 'clear' };

export interface Editor<T> {
  summary: T;
  revision: string;
  reloadRecommended?: boolean;
}

export type ModelModality = 'text' | 'audio' | 'image' | 'video' | 'pdf';

export interface ModelCapabilities {
  tools?: boolean;
  input?: ModelModality[];
  output?: ModelModality[];
}

export interface ModelCost {
  input?: number | null;
  output?: number | null;
  cache?: { read?: number | null; write?: number | null } | null;
}

export interface ModelLimit {
  context?: number | null;
  output?: number | null;
  input?: number | null;
}

export interface ModelVariant {
  id: string;
  settings?: Record<string, unknown>;
  headers?: Record<string, string>;
  body?: unknown;
}

export interface ModelDef {
  id: string;
  name?: string;
  family?: string;
  disabled?: boolean;
  capabilities?: ModelCapabilities;
  cost?: ModelCost | null;
  limit?: ModelLimit | null;
  settings?: Record<string, unknown>;
  headers?: Record<string, string>;
  variants?: ModelVariant[];
}

export interface ModelCatalogEntry {
  providerId: string;
  modelId: string;
  ref: ModelRef;
  name: string;
  isCustom: boolean;
  limit?: { context?: number; input?: number; output?: number } | null;
  variants?: Pick<ModelVariant, 'id'>[] | null;
}

export interface ModelSummary {
  id: string;
  name: string | null;
  family: string | null;
  disabled: boolean | null;
  capabilities: ModelCapabilities | null;
  cost: ModelCost | null;
  limit: ModelLimit | null;
  has_settings: boolean;
  has_headers: boolean;
  has_variants: boolean;
  variants: Pick<ModelVariant, 'id'>[];
}

export interface ModelFields {
  name?: FieldOp<string>;
  family?: FieldOp<string>;
  disabled?: FieldOp<boolean>;
  capabilities?: FieldOp<ModelCapabilities>;
  cost?: FieldOp<ModelCost>;
  limit?: FieldOp<ModelLimit>;
  settings?: FieldOp<Record<string, unknown>>;
  headers?: FieldOp<Record<string, string>>;
  variants?: FieldOp<ModelVariant[]>;
}

export type ModelSection = 'settings' | 'headers' | 'variants';
export type ModelEditor = Editor<ModelSummary>;
