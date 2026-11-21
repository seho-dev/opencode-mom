import { getContext, setContext } from 'svelte';
import type { ConfigStore } from './store.svelte.js';
import type { BrowserCapabilities } from './transport.js';

const key = Symbol('config-store');
export const setConfig = (store: ConfigStore) => setContext(key, store);
export const getConfig = () => getContext<ConfigStore>(key);

const capabilitiesKey = Symbol('backend-capabilities');
export const setCapabilities = (capabilities: () => BrowserCapabilities) => setContext(capabilitiesKey, capabilities);
export const getCapabilities = () => getContext<() => BrowserCapabilities>(capabilitiesKey) ?? (() => ({}));

/**
 * Structured host affordances. Centralizes capability-driven UI gating so call
 * sites check behavior rather than raw capability flags scattered around.
 */
export interface HostCapabilities {
  /** True in the native desktop shell; false in the browser CLI. */
  isNative: boolean;
  /** openLogsDirectory available (native only); browser shows a manual path input instead. */
  canOpenLogsDirectory: boolean;
  /** openNotificationSettings available (native only). */
  canOpenNotificationSettings: boolean;
  /** queryLogs available on both hosts (browser keeps its manual path fallback). */
  canQueryLogs: boolean;
}

const hostKey = Symbol('host-capabilities');
export const setHostMode = (isNative: boolean) => {
  const host: HostCapabilities = {
    isNative,
    canOpenLogsDirectory: isNative,
    canOpenNotificationSettings: isNative,
    canQueryLogs: true,
  };
  setContext(hostKey, () => host);
};
export const getHostCapabilities = (): HostCapabilities =>
  getContext<() => HostCapabilities>(hostKey)?.() ?? {
    isNative: false,
    canOpenLogsDirectory: false,
    canOpenNotificationSettings: false,
    canQueryLogs: true,
  };
