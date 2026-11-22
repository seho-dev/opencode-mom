import type { ModelDef, ModelSummary } from './models.js';

export type FieldOp<T> = { op: 'preserve' } | { op: 'replace'; value: T } | { op: 'clear' };

export interface Editor<T> {
  summary: T;
  revision: string;
  reloadRecommended?: boolean;
}

export interface ProviderSummary {
  name: string;
  package: string | null;
  hasPackage: boolean;
  hasApiKey: boolean;
  hasBaseUrl: boolean;
  hasHeaders: boolean;
  models: Record<string, ModelSummary>;
}

export interface ProviderFields {
  package?: FieldOp<string>;
  apiKey?: FieldOp<string>;
  baseUrl?: FieldOp<string>;
  headers?: FieldOp<Record<string, string>>;
}

export type ProviderSection = 'package' | 'api_key' | 'base_url' | 'headers';
export type ProviderEditor = Editor<ProviderSummary>;

export interface ProviderSettings {
  apiKey?: string;
  baseURL?: string;
}

export interface ProviderDef {
  name: string;
  package?: string;
  settings?: ProviderSettings;
  headers?: Record<string, string>;
  models: Record<string, ModelDef>;
}
