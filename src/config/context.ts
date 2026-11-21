import { getContext, setContext } from 'svelte';
import type { ConfigStore } from './store.svelte.js';
import type { BrowserCapabilities } from './transport.js';

const key = Symbol('config-store');
export const setConfig = (store: ConfigStore) => setContext(key, store);
export const getConfig = () => getContext<ConfigStore>(key);

const capabilitiesKey = Symbol('backend-capabilities');
export const setCapabilities = (capabilities: () => BrowserCapabilities) => setContext(capabilitiesKey, capabilities);
export const getCapabilities = () => getContext<() => BrowserCapabilities>(capabilitiesKey) ?? (() => ({}));
