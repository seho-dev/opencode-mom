import { invoke, isTauri } from '@tauri-apps/api/core';
import type { CommandError } from '$src/types/app.js';
import type { NotificationPermission, NotificationSettings } from '$src/types/platform.js';
import { type CommandAdapter, createTauriAdapter, groupTypeFromWire, groupTypeToWire } from './adapter.js';

export type BrowserCapabilities = Record<string, boolean>;

// Public plugin diagnostics are the only backend error.detail strings forwarded to the UI.
const PUBLIC_DETAIL =
  /^(?:plugin_update_timeout|plugin_update_connection|plugin_update_verification|plugin_update_runtime_http:[1-5][0-9]{2})$/;
const readPublicDetail = (value: unknown): string | undefined =>
  typeof value === 'string' && PUBLIC_DETAIL.test(value) ? value : undefined;

function readNotificationPermission(value: unknown): NotificationPermission {
  switch (value) {
    case 'prompt':
    case 'granted':
    case 'denied':
    case 'unavailable':
    case 'unsupported':
      return value;
    default:
      throw {
        code: 'configuration_failed',
        message: 'Notification permission could not be confirmed.',
      } satisfies CommandError;
  }
}
function readNotificationSettings(value: unknown): NotificationSettings {
  if (
    !value ||
    typeof value !== 'object' ||
    !('enabled' in value) ||
    typeof value.enabled !== 'boolean' ||
    !('agentCompleted' in value) ||
    typeof value.agentCompleted !== 'boolean' ||
    !('approvalRequired' in value) ||
    typeof value.approvalRequired !== 'boolean' ||
    !('agentError' in value) ||
    typeof value.agentError !== 'boolean'
  )
    throw {
      code: 'configuration_failed',
      message: 'Notification settings could not be confirmed.',
    } satisfies CommandError;
  return {
    enabled: value.enabled,
    agentCompleted: value.agentCompleted,
    approvalRequired: value.approvalRequired,
    agentError: value.agentError,
  };
}

// Paths where a non-GET method is a read, not a mutation.
const READ_EXEMPT = new Set([
  '/models/editor',
  '/models/section',
  '/plugins/removal-preview',
  '/logging/query',
  '/opencode/usage/snapshot',
  '/proxy/servers/import',
  '/notifications/settings',
  '/notifications/permission',
  '/island/state',
  '/island/refresh',
  '/island/messages',
  '/pairing',
]);
const isMutation = (method: string, path: string): boolean =>
  method !== 'GET' && !READ_EXEMPT.has(path) && !path.endsWith('/section');

function parseCapabilities(raw: unknown): BrowserCapabilities {
  if (
    !raw ||
    typeof raw !== 'object' ||
    Array.isArray(raw) ||
    !Object.values(raw).every((value) => typeof value === 'boolean')
  ) {
    throw { code: 'service_unavailable', message: 'Invalid management capabilities.' };
  }
  return raw as BrowserCapabilities;
}

// Strict loopback endpoint: http://127.0.0.1:<numeric-port>
const LOOPBACK_ENDPOINT = /^http:\/\/127\.0\.0\.1:\d+$/;

export function createTransportBootstrap() {
  const mode = isTauri() ? 'native' : 'browser';
  let endpoint = mode === 'browser' ? window.location.origin : '';
  let token = '';
  // Generation increments on each successful ready()/pair() so concurrent in-flight
  // requests from an old session cannot clear the token of a newer one (applies in both
  // bearer and cookie mode; replaces the token-equality guard for cookie sessions).
  let sessionGeneration = 0;
  const subscribers = new Set<() => void>();
  // Probe timeout for native ready(): race both invoke and /capabilities against this limit.
  // Applies only inside ready() via nativeProbeRace; ordinary requests are not bounded here.
  const PROBE_TIMEOUT_MS = 15_000;
  // Retry delays for GET-only network failures (fetch() throws, never on a response).
  // Writes (mutations and read-exempt POSTs) are never retried.
  const GET_RETRY_DELAYS = [200, 600] as const;

  const fetchOnce = (url: string, init: RequestInit): Promise<Response> => fetch(url, init);

  const request = async <T>(path: string, method = 'GET', body?: unknown): Promise<T> => {
    const requestToken = token;
    const requestGeneration = sessionGeneration;
    const mutation = isMutation(method, path);
    const init: RequestInit = {
      method,
      // Browser mode uses cookie-based sessions; native mode omits credentials (Bearer only).
      credentials: mode === 'browser' ? 'same-origin' : 'omit',
      cache: 'no-store',
      redirect: 'error',
      headers: {
        ...(requestToken ? { Authorization: `Bearer ${requestToken}` } : {}),
        ...(body === undefined ? {} : { 'Content-Type': 'application/json' }),
        ...(path === '/pairing' ? { 'x-mom-pairing': '1' } : {}),
        // All browser API requests carry this header so the server can distinguish
        // cookie-authenticated management sessions from unauthenticated browser requests.
        ...(mode === 'browser' ? { 'x-mom-session': '1' } : {}),
      },
      ...(body === undefined ? {} : { body: JSON.stringify(body) }),
    };
    const url = `${endpoint}/api/v1${path}`;
    let response!: Response;
    try {
      // Only GET requests (never mutations or read-exempt POSTs) get transient network retries.
      // A response arriving at any status is never retried; only fetch() throwing is retried.
      if (!mutation && method === 'GET') {
        let lastError: unknown;
        for (let attempt = 0; attempt <= GET_RETRY_DELAYS.length; attempt++) {
          if (attempt > 0) {
            await new Promise<void>((r) => setTimeout(r, GET_RETRY_DELAYS[attempt - 1]));
          }
          try {
            response = await fetchOnce(url, init);
            lastError = undefined;
            break;
          } catch (err) {
            lastError = err;
          }
        }
        if (lastError !== undefined) {
          throw { code: 'service_unavailable', message: 'Management connection unavailable.' };
        }
      } else {
        response = await fetchOnce(url, init);
      }
    } catch (err) {
      if (err && typeof err === 'object' && 'code' in err) throw err;
      throw {
        code: 'service_unavailable',
        message: 'Management connection unavailable.',
        ...(mutation ? { outcome: { disposition: 'unknown' } } : {}),
      };
    }
    // Fire subscribers only when the request's session generation still matches the current one.
    // This guards against stale concurrent requests (bearer or cookie mode) clearing a
    // freshly re-paired session. Generation 0 means no session was ever established, so an
    // initial unauthenticated ready() does not trigger the session-expired callback.
    if (response.status === 401) {
      if (requestGeneration > 0 && requestGeneration === sessionGeneration) {
        token = '';
        sessionGeneration = 0;
        for (const subscriber of subscribers) subscriber();
      }
    }
    let envelope: {
      ok?: boolean;
      data?: unknown;
      error?: { code?: string; message?: string; detail?: unknown };
      outcome?: unknown;
    };
    try {
      envelope = await response.json();
    } catch {
      throw {
        code: 'service_unavailable',
        message: 'Management response unavailable.',
        ...(mutation ? { outcome: { disposition: 'unknown' } } : {}),
      };
    }
    if (!response.ok || envelope?.ok !== true) {
      const detail = readPublicDetail(envelope?.error?.detail);
      throw {
        code: envelope?.error?.code ?? 'service_unavailable',
        message: envelope?.error?.message ?? 'Management request failed.',
        ...(envelope?.outcome
          ? { outcome: envelope.outcome }
          : mutation
            ? { outcome: { disposition: 'unknown' } }
            : {}),
        ...(detail ? { detail } : {}),
      };
    }
    return envelope.data as T;
  };
  const unsupported = async <T>(): Promise<T> => {
    throw {
      code: 'unsupported_capability',
      message: 'This operation is unavailable in this backend.',
    } satisfies CommandError;
  };
  const native = createTauriAdapter(mode === 'native' ? invoke : unsupported);
  const identity = (ref: string) => {
    const slash = ref.indexOf('/');
    if (slash <= 0 || slash === ref.length - 1) {
      throw {
        code: 'validation_failed',
        message: 'Invalid model identity.',
        outcome: { disposition: 'not_dispatched' },
      };
    }
    return { providerId: ref.slice(0, slash), modelId: ref.slice(slash + 1) };
  };
  const adapter: CommandAdapter = {
    ...native,
    getNotificationSettings: async () => readNotificationSettings(await request('/notifications/settings', 'POST', {})),
    getNotificationPermission: async () =>
      readNotificationPermission(await request('/notifications/permission', 'POST', {})),
    requestNotificationPermission: async () =>
      readNotificationPermission(await request('/notifications/request-permission', 'POST', {})),
    setNotificationSettings: (settings) => request('/notifications/set-settings', 'POST', { settings }),
    getIslandState: () => request('/island/state', 'POST', {}),
    setIslandEnabled: (enabled) => request('/island/enable', 'POST', { enabled }),
    refreshIsland: () => request('/island/refresh', 'POST', {}),
    setIslandView: (view) => request('/island/view', 'POST', { view }),
    islandMessages: (sessionId, expectedConnectionGeneration) =>
      request('/island/messages', 'POST', { sessionId, expectedConnectionGeneration }),
    islandSend: (sessionId, text, messageId, expectedConnectionGeneration) =>
      request('/island/send', 'POST', { sessionId, text, messageId, expectedConnectionGeneration }),
    islandReplyPermission: (sessionId, requestId, decision, expectedConnectionGeneration) =>
      request('/island/reply-permission', 'POST', { sessionId, requestId, decision, expectedConnectionGeneration }),
    islandReplyQuestion: (sessionId, formId, answer, expectedConnectionGeneration) =>
      request('/island/reply-question', 'POST', { sessionId, formId, answer, expectedConnectionGeneration }),
    islandCancelQuestion: (sessionId, formId, expectedConnectionGeneration) =>
      request('/island/cancel-question', 'POST', { sessionId, formId, expectedConnectionGeneration }),
    islandInterrupt: (sessionId, expectedConnectionGeneration) =>
      request('/island/interrupt', 'POST', { sessionId, expectedConnectionGeneration }),
    getMcpProxyState: () => request('/proxy/state'),
    listMcpProxyProcesses: () => request('/proxy/processes'),
    closeMcpProxyUnit: (draft) => request('/proxy/processes/close', 'POST', draft),
    importMcpProxyServer: (draft) => request('/proxy/servers/import', 'POST', draft),
    createMcpProxyServer: (server, expectedRevision) =>
      request('/proxy/servers/create', 'POST', { server, expectedRevision }),
    updateMcpProxyServer: (server, expectedRevision) =>
      request('/proxy/servers/update', 'POST', { server, expectedRevision }),
    deleteMcpProxyServer: (id, expectedRevision) => request('/proxy/servers/delete', 'POST', { id, expectedRevision }),
    getMomHttpSettings: () => request('/external-http/settings'),
    setMomHttpSettings: (settings) => request('/external-http/settings', 'PUT', settings),
    rotateMomHttpKey: () => request('/external-http/key/rotate', 'POST', {}),
    getMcpProxySettings: () => request('/proxy/settings'),
    saveMcpProxySettings: (settings, expectedRevision) =>
      request('/proxy/settings', 'PUT', { settings, expectedRevision }),
    getMcpProxyServer: (id) => request(`/proxy/servers/${encodeURIComponent(id)}`),
    getAppInfo: () => request('/app/info'),
    checkForUpdates: () => request('/app/update'),
    listAgents: (projectId) =>
      request(`/agents${projectId == null ? '' : `?projectId=${encodeURIComponent(projectId)}`}`),
    getAgent: (id, projectId) =>
      request(
        `/agents/${encodeURIComponent(id)}${projectId == null ? '' : `?projectId=${encodeURIComponent(projectId)}`}`,
      ),
    createAgent: (agent, projectId) => request('/agents/create', 'POST', { agent, projectId }),
    updateAgent: (agent, projectId) => request('/agents/update', 'POST', { agent, projectId }),
    deleteAgent: (id, storage, projectId) => request('/agents/delete', 'POST', { id, storage, projectId }),
    opencodeTokenUsageRecords: () => request('/opencode/usage/records'),
    opencodeTokenUsageSnapshot: (refresh, knownRevision) =>
      request('/opencode/usage/snapshot', 'POST', { refresh, knownRevision }),
    upgradeOpenCode: (expectedBinaryPath, expectedVersion, targetVersion) =>
      request('/opencode/upgrade', 'POST', { expectedBinaryPath, expectedVersion, targetVersion }),
    getLoggingState: () => request('/logging'),
    setLoggingEnabled: (enabled) => request('/logging', 'PUT', { enabled }),
    queryLogs: (query) => request('/logging/query', 'POST', query),
    clearLogs: () => request('/logging/clear', 'POST', {}),
    addProject: (path) => request('/projects', 'POST', { path }),
    removeProject: (id) => request('/projects/remove', 'POST', { id }),
    selectProject: (id) => request('/projects/select', 'POST', { id }),
    readPreferences: () => request('/preferences'),
    savePreferences: (preferences) => request('/preferences', 'PUT', preferences),
    setOpenCodeServiceTarget: (url, password) => request('/opencode/target', 'PUT', { url, password }),
    listPluginRuntime: () => request('/plugins/runtime'),
    updatePluginPackage: (target) => request('/plugins/update', 'POST', { target }),
    preparePluginRemoval: (target) => request('/plugins/removal-preview', 'POST', target),
    removePluginDeclaration: (plan) => request('/plugins/remove', 'POST', plan),
    getOpenCodeServiceStatus: () => request('/opencode/status'),
    getOpenCodeInstallation: () => request('/opencode/installation'),
    checkOpenCodeUpdate: () => request('/opencode/update'),
    opencodeReload: () => request('/opencode/reload', 'POST', {}),
    opencodeActiveSessions: () => request('/opencode/active-sessions'),
    opencodeListModels: (provider) =>
      request(`/opencode/models${provider === undefined ? '' : `?provider=${encodeURIComponent(provider)}`}`),
    generatePrompt: (body) => request('/prompt-generation', 'POST', body),
    loadAppState: async () => {
      const state = await request<Awaited<ReturnType<CommandAdapter['loadAppState']>>>('/state');
      return { ...state, groups: state.groups.map((group) => ({ ...group, type: groupTypeFromWire(group.type) })) };
    },
    saveGroup: async (group) => {
      const saved = await request<typeof group>('/groups/save', 'POST', {
        // Backend contract: slimAgentConfig must be null (not omitted) when the
        // group is non-Slim, so stale data is cleared. Explicit coercion here
        // keeps the Group type optional rather than nullable.
        group: {
          ...group,
          type: groupTypeToWire(group.type),
          slimAgentConfig: group.slimAgentConfig ?? null,
        },
      });
      return { ...saved, type: groupTypeFromWire(saved.type) };
    },
    deleteGroup: (id) => request('/groups/delete', 'POST', { id }),
    switchGroup: (id) => request('/groups/use', 'POST', { id }),
    listSlimPresets: () => request('/slim-presets'),
    saveSlimPreset: (name, config, originalName) =>
      request('/slim-presets', 'PUT', originalName != null ? { name, config, originalName } : { name, config }),
    deleteSlimPreset: (name) => request(`/slim-presets/${encodeURIComponent(name)}`, 'DELETE', {}),
    listMcps: (projectId) => request(`/mcp${projectId == null ? '' : `?projectId=${encodeURIComponent(projectId)}`}`),
    getMcp: (id, projectId) =>
      request(
        `/mcp/${encodeURIComponent(id)}${projectId == null ? '' : `?projectId=${encodeURIComponent(projectId)}`}`,
      ),
    listSkills: (projectId) =>
      request(`/skills${projectId == null ? '' : `?projectId=${encodeURIComponent(projectId)}`}`),
    getSkill: (id, projectId) =>
      request(
        `/skills/${encodeURIComponent(id)}${projectId == null ? '' : `?projectId=${encodeURIComponent(projectId)}`}`,
      ),
    listSlashCommands: (projectId) =>
      request(`/commands${projectId == null ? '' : `?projectId=${encodeURIComponent(projectId)}`}`),
    getSlashCommand: (id, projectId) =>
      request(
        `/commands/${encodeURIComponent(id)}${projectId == null ? '' : `?projectId=${encodeURIComponent(projectId)}`}`,
      ),
    getGlobalBehavior: () => request('/behavior'),
    saveGlobalBehavior: (draft) => request('/behavior', 'PUT', draft),
    createMcp: (draft, projectId) => request('/mcp/create', 'POST', { draft, projectId }),
    updateMcp: (draft, projectId) => request('/mcp/update', 'POST', { draft, projectId }),
    setMcpDisabled: (draft, projectId) => request('/mcp/disabled', 'POST', { draft, projectId }),
    deleteMcp: (name, projectId, expectedSourcePath, expectedSourceSnapshot) =>
      request('/mcp/delete', 'POST', { name, projectId, expectedSourcePath, expectedSourceSnapshot }),
    createSkill: (draft, projectId) => request('/skills/create', 'POST', { draft, projectId }),
    updateSkill: (draft, projectId) => request('/skills/update', 'POST', { draft, projectId }),
    createSlashCommand: (draft, projectId) => request('/commands/create', 'POST', { draft, projectId }),
    updateSlashCommand: (draft, projectId) => request('/commands/update', 'POST', { draft, projectId }),
    deleteSlashCommand: (draft, projectId) => request('/commands/delete', 'POST', { draft, projectId }),
    getProviderEditor: (id) => request(`/providers/${encodeURIComponent(id)}/editor`),
    getProviderSection: (id, expectedRevision, section) =>
      request(`/providers/${encodeURIComponent(id)}/section`, 'POST', { expectedRevision, section }),
    createProviderFields: ({ name, fields }) => request('/providers', 'POST', { id: name, fields }),
    updateProviderFields: ({ id, ...body }) => request(`/providers/${encodeURIComponent(id)}`, 'PUT', body),
    deleteProvider: (id) => request(`/providers/${encodeURIComponent(id)}`, 'DELETE', {}),
    getModelEditor: (ref) => request('/models/editor', 'POST', identity(ref)),
    getModelSection: (ref, expectedRevision, section) =>
      request('/models/section', 'POST', { ...identity(ref), expectedRevision, section }),
    createModelFields: ({ providerId, id, fields }) => request('/models', 'POST', { providerId, modelId: id, fields }),
    updateModelFields: ({ ref, ...body }) => request('/models', 'PUT', { ...identity(ref), ...body }),
    deleteModel: (ref) => request('/models', 'DELETE', identity(ref)),
  };
  return {
    mode,
    adapter,
    async ready(): Promise<BrowserCapabilities> {
      if (mode === 'native') {
        // Race the invoke + capabilities GET against a probe timeout so a hung native
        // backend never blocks the gate indefinitely (hung probe bound).
        const probeTimeout: Promise<never> = new Promise((_, reject) =>
          setTimeout(
            () => reject({ code: 'service_unavailable', message: 'Management probe timed out.' }),
            PROBE_TIMEOUT_MS,
          ),
        );
        const bootstrap = await Promise.race([
          invoke<{ endpoint: string; token: string }>('management_bootstrap'),
          probeTimeout,
        ]);
        if (
          typeof bootstrap.endpoint !== 'string' ||
          !LOOPBACK_ENDPOINT.test(bootstrap.endpoint) ||
          typeof bootstrap.token !== 'string'
        )
          throw new Error('Invalid management bootstrap');
        endpoint = bootstrap.endpoint;
        token = bootstrap.token;
        try {
          const caps = parseCapabilities(await Promise.race([request<unknown>('/capabilities'), probeTimeout]));
          sessionGeneration += 1;
          return caps;
        } catch (cause) {
          token = '';
          throw cause;
        }
      }
      try {
        const caps = parseCapabilities(await request<unknown>('/capabilities'));
        sessionGeneration += 1;
        return caps;
      } catch (cause) {
        token = '';
        throw cause;
      }
    },
    async pair(code: string): Promise<BrowserCapabilities> {
      // Browser mode authenticates via Set-Cookie; no bearer token is returned.
      await request<Record<string, never>>('/pairing', 'POST', { code });
      try {
        const caps = parseCapabilities(await request<unknown>('/capabilities'));
        sessionGeneration += 1;
        return caps;
      } catch (cause) {
        token = '';
        throw cause;
      }
    },
    async logout(): Promise<void> {
      const requestToken = token;
      const requestGeneration = sessionGeneration;
      // Cookie mode: always POST to clear the server-side cookie even when local bearer is ''.
      // Bearer mode: no-op when there is no session token to revoke.
      if (mode === 'native' && !requestToken) return;
      try {
        await request('/session', 'POST', {});
      } catch (cause) {
        if (!(cause && typeof cause === 'object' && 'code' in cause && cause.code === 'unauthenticated')) throw cause;
      }
      // Only clear the local session if no newer pair()/ready() superseded us while the
      // /session POST was in flight (guards against a late logout clearing a re-paired session).
      if (requestGeneration > 0 && requestGeneration === sessionGeneration) {
        token = '';
        sessionGeneration = 0;
        for (const subscriber of subscribers) subscriber();
      }
    },
    onUnauthorized(callback: () => void) {
      subscribers.add(callback);
      return () => {
        subscribers.delete(callback);
      };
    },
  };
}
