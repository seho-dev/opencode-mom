import type { AgentDefinition } from '$src/types/agents.js';
import type {
  AppInfo,
  AppPreferences,
  AppState,
  CommandError,
  LocalePreference,
  OpenCodeInstallation,
  OpenCodeServiceStatus,
  OpenCodeUpdateCheck,
  ProjectFolder,
  ProjectPage,
  ThemePreference,
  UpdateCheck,
} from '$src/types/app.js';
import type { BehaviorDocument, BehaviorUpdate } from '$src/types/behavior.js';
import type {
  SlashCommandDelete,
  SlashCommandDraft,
  SlashCommandEntry,
  SlashCommandList,
  SlashCommandUpdate,
} from '$src/types/commands.js';
import type { Group, SlimPreset } from '$src/types/groups.js';
import type {
  IslandAnswer,
  IslandMessage,
  IslandPermissionDecision,
  IslandState,
  IslandView,
} from '$src/types/island.js';
import type { LoggingState, LogPage, LogQuery } from '$src/types/logging.js';
import type { McpDisabledUpdate, McpDraft, McpList, McpServer, McpUpdate } from '$src/types/mcp.js';
import type {
  CloseMcpProxyUnitRequest,
  ImportMcpProxyServerRequest,
  McpProxyServerDto,
  McpProxySettingsDto,
  McpProxyStateDto,
  MomHttpSettings,
} from '$src/types/mcp-proxy.js';
import type { ModelCatalogEntry, ModelFields, ModelRef, ModelSection } from '$src/types/models.js';
import type { NotificationPermission, NotificationSettings } from '$src/types/notifications.js';
import type { PluginRemovalPlan, PluginRemovalTarget, PluginRuntime } from '$src/types/plugins.js';
import type { LidState } from '$src/types/power.js';
import type { PromptGenerationRequest } from '$src/types/prompt-generation.js';
import type { ProviderFields, ProviderSection, ProviderSummary } from '$src/types/providers.js';
import type { SkillDraft, SkillEntry, SkillList, SkillUpdate } from '$src/types/skills.js';
import type { TokenUsageRecord, TokenUsageSnapshot } from '$src/types/stats.js';
import { GROUP_TYPE_NATIVE, type GroupType } from '$src/utils/constants.js';
import type { CommandAdapter } from './adapter.js';

type DraftRecovery = { operation: string; payload: unknown; error: CommandError; conflict: boolean };

const errorCodes = new Set<CommandError['code']>([
  'not_found',
  'references_blocked',
  'validation_failed',
  'configuration_failed',
  'busy',
  'service_unavailable',
  'conflict',
  'ipc_error',
]);
const serializeError = (value: unknown): CommandError => {
  if (value && typeof value === 'object') {
    const record = value as {
      code?: unknown;
      message?: unknown;
      detail?: unknown;
      outcome?: { disposition?: unknown };
    };
    const code =
      typeof record.code === 'string' && errorCodes.has(record.code as CommandError['code'])
        ? (record.code as CommandError['code'])
        : 'ipc_error';
    const message =
      typeof record.message === 'string'
        ? record.message
        : value instanceof Error
          ? value.message
          : 'Configuration operation failed. Review the draft in the original form and retry.';

    const disposition = record.outcome?.disposition;
    const outcome: CommandError['outcome'] =
      disposition === 'not_dispatched' ||
      disposition === 'not_applied' ||
      disposition === 'applied' ||
      disposition === 'partial' ||
      disposition === 'unknown'
        ? { disposition }
        : undefined;
    return {
      code,
      message,
      detail: record.detail ?? (code === 'ipc_error' ? value : undefined),
      ...(outcome ? { outcome } : {}),
    };
  }

  return {
    code: 'ipc_error',

    message:
      typeof value === 'string'
        ? value
        : 'Configuration operation failed. Review the draft in the original form and retry.',

    detail: value,
  };
};
const snapshot = <T>(value: T): T => structuredClone(value);

async function readResource<T>(action: () => Promise<T>): Promise<T> {
  try {
    return await action();
  } catch (cause) {
    throw {
      code: serializeError(cause).code,
      message: 'Configuration could not be loaded. Refresh and retry.',
    } satisfies CommandError;
  }
}

export function createConfigStore(adapter: CommandAdapter, catalogOnRefresh = true, initialize = true) {
  let providers = $state<ProviderSummary[]>([]);
  let agents = $state<AgentDefinition[]>([]);
  let groups = $state<Group[]>([]);
  let slimPresets = $state<SlimPreset[]>([]);
  let slimPresetsLoading = $state(false);
  let slimPresetsError = $state<CommandError | null>(null);
  let slimPresetRequestSeq = 0;
  let selectedGroupId = $state<string | null>(null);
  let projects = $state<ProjectFolder[]>([]);
  let selectedProjectId = $state<string | null>(null);
  let projectSaving = $state(false);
  let projectVersion = 0;
  // ponytail: cross-window preferences remain last-writer-wins; add revisions if concurrent editing is supported.
  let preferencesBusy = $state(false);
  let preferencesUncertain = $state(false);
  let preferencesCanResolve = false;
  let preferencesVersion = 0;
  let loading = $state(initialize);
  let splashLoading = $state(initialize);
  let initializing = initialize;
  let stateRequests = 0;
  let stateRequestSeq = 0;
  let saving = $state(false);
  let switching = $state(false);
  let reloading = $state(false);
  let updateCheck = $state<UpdateCheck | null>(null);
  let updateRequest: Promise<UpdateCheck> | null = null;
  let error = $state<CommandError | null>(null);
  let notice = $state<string | null>(null);
  let draftRecovery = $state<DraftRecovery | null>(null);
  let formResetVersion = $state(0);
  // OpenCode service model catalog, fetched through the command adapter.
  let catalog = $state<ModelCatalogEntry[]>([]);
  let catalogLoading = $state(false);
  let catalogError = $state<CommandError | null>(null);
  // Guards against out-of-order catalog responses when loads overlap (startup prefetch, group switch, manual refresh).
  let catalogRequestSeq = 0;
  let serviceTargetVersion = $state(0);
  let serviceTargetRequests = 0;

  function assertServiceTarget(version: number) {
    if (version !== serviceTargetVersion || serviceTargetRequests > 0)
      throw {
        code: 'conflict',
        message: 'The OpenCode service target changed. Refresh to read the current target.',
      } satisfies CommandError;
  }

  async function runForServiceTarget<T>(action: () => Promise<T>, committedMutation = false): Promise<T> {
    const targetVersion = serviceTargetVersion;

    assertServiceTarget(targetVersion);

    const result = await action();

    if (!committedMutation) assertServiceTarget(targetVersion);

    return result;
  }

  let preferences = $state<AppPreferences>({ theme: 'dark', locale: 'en', defaultPlugin: GROUP_TYPE_NATIVE });

  function syncPreferencesToDom() {
    if (typeof document === 'undefined') return;

    document.documentElement.setAttribute('data-theme', preferences.theme);
    document.documentElement.lang = preferences.locale;
    if (preferences.nativeSpellcheck == null) {
      document.documentElement.removeAttribute('spellcheck');
    } else {
      document.documentElement.spellcheck = preferences.nativeSpellcheck;
    }
  }

  const apply = (
    state: AppState,
    resetForms = false,
    readProjectVersion = projectVersion,
    readPreferencesVersion = preferencesVersion,
  ) => {
    providers = state.providers;
    agents = state.agents;
    groups = state.groups;
    selectedGroupId = state.selectedGroupId ?? null;

    // Older global reads must not revert a completed project persistence operation.
    if (readProjectVersion === projectVersion) {
      projects = state.projects ?? [];
      selectedProjectId = projects.some((project) => project.id === state.selectedProjectId)
        ? (state.selectedProjectId ?? null)
        : null;
    }

    if (!preferencesBusy && !preferencesUncertain && readPreferencesVersion === preferencesVersion) {
      preferences = state.preferences;
      syncPreferencesToDom();
    }
    if (resetForms) formResetVersion += 1;
  };

  async function persistPreferences(next: AppPreferences) {
    if (preferencesBusy || preferencesUncertain) {
      throw {
        code: 'busy',
        message: 'Check saved preferences before changing them.',
        outcome: { disposition: 'not_dispatched' },
      } satisfies CommandError;
    }
    const previous = preferences;
    preferencesBusy = true;
    preferencesVersion += 1;
    preferences = next;
    syncPreferencesToDom();

    try {
      await adapter.savePreferences(next);
    } catch (cause) {
      error = serializeError(cause);
      if (
        error.outcome?.disposition === 'not_dispatched' ||
        error.outcome?.disposition === 'not_applied' ||
        !error.outcome
      ) {
        preferences = previous;
        syncPreferencesToDom();
      } else {
        preferencesUncertain = true;
        preferencesCanResolve = error.outcome?.disposition === 'applied';
      }
      throw error;
    } finally {
      preferencesVersion += 1;
      preferencesBusy = false;
    }
  }

  async function refreshPreferences() {
    if (preferencesBusy) {
      throw { code: 'busy', message: 'A preference operation is already in progress.' } satisfies CommandError;
    }
    preferencesBusy = true;
    preferencesVersion += 1;
    const previousError = error;
    try {
      preferences = await adapter.readPreferences();
      syncPreferencesToDom();
      // A request lost before admission can still arrive after this read.
      if (preferencesCanResolve) {
        preferencesUncertain = false;
        preferencesCanResolve = false;
      }
      if (!preferencesUncertain && error === previousError) error = null;
    } catch (cause) {
      preferencesUncertain = true;
      throw serializeError(cause);
    } finally {
      preferencesVersion += 1;
      preferencesBusy = false;
    }
  }

  const run = async <T>(operation: string, payload: unknown, action: () => Promise<T>) => {
    error = null;
    saving = true;

    try {
      const result = await action();

      draftRecovery = null;
      notice = operation;

      return result;
    } catch (cause) {
      const secretDraft = [
        'createProvider',
        'updateProvider',
        'createModel',
        'updateModel',
        'createMcp',
        'updateMcp',
        'setMcpDisabled',
        'createSkill',
        'updateSkill',
        'createSlashCommand',
        'updateSlashCommand',
        'deleteSlashCommand',
        'saveGlobalBehavior',
      ].includes(operation);
      const failure = serializeError(cause);
      const normalized = secretDraft
        ? {
            code: failure.code,
            ...(failure.outcome ? { outcome: failure.outcome } : {}),
            message: 'Configuration operation failed. Review the draft in the original form and retry.',
          }
        : failure;

      error = normalized;
      draftRecovery = {
        operation,
        payload: secretDraft ? null : snapshot(payload),
        error: normalized,
        conflict: normalized.code === 'conflict',
      };

      throw normalized;
    } finally {
      saving = false;
    }
  };
  const runProject = async <T>(action: () => Promise<T>, commit: (result: T) => void): Promise<T> => {
    if (projectSaving)
      throw { code: 'busy', message: 'A project operation is already in progress.' } satisfies CommandError;

    projectSaving = true;

    try {
      const result = await action();

      projectVersion += 1;
      commit(result);

      return result;
    } finally {
      projectSaving = false;
    }
  };

  async function refresh(keepDraft = false, rejectErrors = false) {
    loading = true;
    stateRequests += 1;

    const request = ++stateRequestSeq;
    const readProjectVersion = projectVersion;
    const readPreferencesVersion = preferencesVersion;
    const readDraftRecovery = draftRecovery;

    if (!keepDraft) error = null;

    const catalogResult = (catalogOnRefresh ? loadCatalog(undefined, !rejectErrors) : Promise.resolve()).then(
      () => null,
      (cause: unknown) => serializeError(cause),
    );
    const catalogRequest = catalogRequestSeq;
    const targetVersion = serviceTargetVersion;
    let stateFailure: CommandError | null = null;

    try {
      const state = await adapter.loadAppState();

      if (request === stateRequestSeq) {
        const resetForms = !keepDraft && draftRecovery === readDraftRecovery;

        apply(state, resetForms, readProjectVersion, readPreferencesVersion);
        if (resetForms) draftRecovery = null;
      }
    } catch (cause) {
      stateFailure = serializeError(cause);
      if (request === stateRequestSeq) error = stateFailure;
    } finally {
      if (--stateRequests === 0) loading = false;
    }

    const catalogFailure = await catalogResult;

    if (rejectErrors) {
      if (stateFailure) throw stateFailure;

      if (catalogFailure) {
        if (
          request === stateRequestSeq &&
          catalogRequest === catalogRequestSeq &&
          targetVersion === serviceTargetVersion &&
          serviceTargetRequests === 0
        )
          error = catalogFailure;

        throw catalogFailure;
      }
    }
  }

  async function refreshAll() {
    await refresh(false, true);
  }

  function checkForUpdates(): Promise<UpdateCheck> {
    if (!updateRequest) {
      updateRequest = adapter
        .checkForUpdates()
        .then((result) => {
          updateCheck = result;
          return result;
        })
        .finally(() => {
          updateRequest = null;
        });
    }

    return updateRequest;
  }

  async function reloadOpencode() {
    if (reloading) return;

    reloading = true;
    splashLoading = true;
    error = null;

    try {
      try {
        await adapter.opencodeReload();
      } catch (cause) {
        const failure = serializeError(cause);

        error = failure;

        throw failure;
      }

      try {
        await refreshAll();
      } catch (cause) {
        const failure: CommandError = { ...serializeError(cause), outcome: { disposition: 'applied' } };
        error = failure;
        throw failure;
      }
    } finally {
      reloading = false;
      if (!initializing) splashLoading = false;
    }
  }

  async function reloadKeepingDraft() {
    await refresh(true);
  }

  async function discardDraftAndRefresh() {
    draftRecovery = null;
    error = null;
    await refresh();
  }

  function continueEditing() {
    error = null;
  }

  async function loadCatalog(provider?: string, reportError = true) {
    const targetVersion = serviceTargetVersion;

    assertServiceTarget(targetVersion);

    const seq = ++catalogRequestSeq;

    catalogLoading = true;
    catalogError = null;

    try {
      const result = await adapter.opencodeListModels(provider);

      assertServiceTarget(targetVersion);
      if (seq === catalogRequestSeq) catalog = result;

      return result;
    } catch (cause) {
      const err = serializeError(cause);

      if (
        reportError &&
        seq === catalogRequestSeq &&
        targetVersion === serviceTargetVersion &&
        serviceTargetRequests === 0
      )
        catalogError = err;

      throw err;
    } finally {
      if (seq === catalogRequestSeq) catalogLoading = false;
    }
  }

  const finishInitialization = () => {
    initializing = false;
    if (!reloading) splashLoading = false;
  };

  if (initialize) void refresh().then(finishInitialization, finishInitialization);

  return {
    get providers() {
      return providers;
    },

    get agents() {
      return agents;
    },

    get groups() {
      return groups;
    },

    get slimPresets() {
      return slimPresets;
    },

    get slimPresetsLoading() {
      return slimPresetsLoading;
    },

    get slimPresetsError() {
      return slimPresetsError;
    },

    get selectedGroupId() {
      return selectedGroupId;
    },

    get projects() {
      return projects;
    },

    get selectedProjectId() {
      return selectedProjectId;
    },

    get projectSaving() {
      return projectSaving;
    },

    get preferences() {
      return preferences;
    },

    get preferencesBlocked() {
      return preferencesBusy || preferencesUncertain;
    },

    get preferencesUncertain() {
      return preferencesUncertain;
    },

    get preferencesCanResolve() {
      return preferencesCanResolve;
    },

    get loading() {
      return loading;
    },

    get splashLoading() {
      return splashLoading;
    },

    get saving() {
      return saving;
    },

    get switching() {
      return switching;
    },

    get reloading() {
      return reloading;
    },

    get updateCheck() {
      return updateCheck;
    },

    get error() {
      return error;
    },

    get notice() {
      return notice;
    },

    get draftRecovery() {
      return draftRecovery;
    },

    get formResetVersion() {
      return formResetVersion;
    },

    get serviceTargetVersion() {
      return serviceTargetVersion;
    },

    get catalog() {
      return catalog;
    },

    get catalogLoading() {
      return catalogLoading;
    },

    get catalogError() {
      return catalogError;
    },

    clearNotice() {
      notice = null;
    },

    setTheme(theme: ThemePreference) {
      return persistPreferences({ ...preferences, theme }).catch(() => {});
    },

    setLocale(locale: LocalePreference) {
      return persistPreferences({ ...preferences, locale }).catch(() => {});
    },

    setDefaultPlugin(defaultPlugin: GroupType) {
      return persistPreferences({ ...preferences, defaultPlugin });
    },

    setNativeSpellcheck(nativeSpellcheck: boolean) {
      return persistPreferences({ ...preferences, nativeSpellcheck });
    },

    applyPreferences(next: AppPreferences) {
      if (preferencesBusy || preferencesUncertain) return;
      preferencesVersion += 1;
      preferences = next;
      syncPreferencesToDom();
    },

    refresh,
    refreshPreferences,
    refreshAll,
    reloadOpencode,
    reloadKeepingDraft,
    discardDraftAndRefresh,
    continueEditing,
    getAppInfo: (): Promise<AppInfo> => adapter.getAppInfo(),
    checkForUpdates,
    getOpenCodeInstallation: (): Promise<OpenCodeInstallation> => adapter.getOpenCodeInstallation(),
    getOpenCodeServiceStatus: (): Promise<OpenCodeServiceStatus> => adapter.getOpenCodeServiceStatus(),

    generatePrompt(request: PromptGenerationRequest): Promise<string> {
      return runForServiceTarget(() => adapter.generatePrompt(request));
    },

    async setOpenCodeServiceTarget(url: string | null, password?: string | null): Promise<OpenCodeServiceStatus> {
      serviceTargetRequests += 1;

      try {
        const status = await adapter.setOpenCodeServiceTarget(url, password);

        serviceTargetVersion += 1;
        catalogRequestSeq += 1;
        catalog = [];
        catalogError = null;
        catalogLoading = false;

        return status;
      } finally {
        serviceTargetRequests -= 1;
      }
    },

    checkOpenCodeUpdate: (): Promise<OpenCodeUpdateCheck> => adapter.checkOpenCodeUpdate(),

    upgradeOpenCode: (
      expectedBinaryPath: string,
      expectedVersion: string,
      targetVersion: string,
    ): Promise<OpenCodeInstallation> => adapter.upgradeOpenCode(expectedBinaryPath, expectedVersion, targetVersion),

    openProjectPage: (page: ProjectPage): Promise<void> => adapter.openProjectPage(page),
    pickProjectFolder: (): Promise<string | null> => adapter.pickProjectFolder(),

    addProject(path: string): Promise<ProjectFolder> {
      return runProject(
        () => adapter.addProject(path),
        (project) => {
          projects = [...projects.filter((entry) => entry.id !== project.id && entry.path !== project.path), project];
          selectedProjectId = project.id;
        },
      );
    },

    removeProject(id: string): Promise<void> {
      return runProject(
        () => adapter.removeProject(id),
        () => {
          projects = projects.filter((project) => project.id !== id);
          if (selectedProjectId === id) selectedProjectId = null;
        },
      );
    },

    selectProject(id: string | null): Promise<void> {
      return runProject(
        async () => {
          if (id !== null && !projects.some((project) => project.id === id))
            throw { code: 'not_found', message: 'Project not found.' } satisfies CommandError;
          await adapter.selectProject(id);
        },
        () => {
          selectedProjectId = id;
        },
      );
    },

    getProviderEditor: (id: string) => adapter.getProviderEditor(id),
    getProviderSection: (id: string, expectedRevision: string, section: ProviderSection) =>
      adapter.getProviderSection(id, expectedRevision, section),
    getModelEditor: (ref: ModelRef) => adapter.getModelEditor(ref),
    getModelSection: (ref: ModelRef, expectedRevision: string, section: ModelSection) =>
      adapter.getModelSection(ref, expectedRevision, section),
    async createProvider(value: { name: string; fields: ProviderFields }) {
      const result = await run('createProvider', null, () => adapter.createProviderFields(value));
      await refresh();
      return result;
    },

    async updateProvider(value: { id: string; expectedRevision: string; fields: ProviderFields }) {
      const result = await run('updateProvider', null, () => adapter.updateProviderFields(value));
      await refresh();
      return result;
    },

    async deleteProvider(id: string) {
      await run('deleteProvider', { id }, () => adapter.deleteProvider(id));
      await refresh();
    },

    async createModel(value: { providerId: string; id: string; fields: ModelFields }) {
      const result = await run('createModel', null, () => adapter.createModelFields(value));
      await refresh();
      return result;
    },

    async updateModel(value: { ref: ModelRef; expectedRevision: string; fields: ModelFields & { modelId?: string } }) {
      const result = await run('updateModel', null, () => adapter.updateModelFields(value));
      await refresh();
      return result;
    },

    async deleteModel(ref: ModelRef) {
      await run('deleteModel', { ref }, () => adapter.deleteModel(ref));
      await refresh();
    },

    listAgents: (projectId?: string | null): Promise<AgentDefinition[]> => adapter.listAgents(projectId),
    getAgent: (id: string, projectId?: string | null): Promise<AgentDefinition> => adapter.getAgent(id, projectId),

    async createAgent(value: AgentDefinition, projectId?: string | null) {
      await run('createAgent', value, () => adapter.createAgent(value, projectId));
      await refresh();
    },

    async updateAgent(value: AgentDefinition, projectId?: string | null) {
      await run('updateAgent', value, () => adapter.updateAgent(value, projectId));
      await refresh();
    },

    async deleteAgent(id: string, storage?: AgentDefinition['storage'], projectId?: string | null) {
      await run('deleteAgent', { id, storage }, () => adapter.deleteAgent(id, storage, projectId));
      await refresh();
    },

    listMcps: (projectId?: string | null): Promise<McpList> => adapter.listMcps(projectId),
    getMcp: (name: string, projectId?: string | null): Promise<McpServer> => adapter.getMcp(name, projectId),

    createMcp(draft: McpDraft, projectId?: string | null): Promise<McpServer> {
      return run('createMcp', draft, () => adapter.createMcp(draft, projectId));
    },

    updateMcp(draft: McpUpdate, projectId?: string | null): Promise<McpServer> {
      return run('updateMcp', draft, () => adapter.updateMcp(draft, projectId));
    },

    setMcpDisabled(draft: McpDisabledUpdate, projectId?: string | null): Promise<McpServer> {
      return run('setMcpDisabled', null, () => adapter.setMcpDisabled(draft, projectId));
    },

    async deleteMcp(
      name: string,
      projectId?: string | null,
      expectedSourcePath?: string,
      expectedSourceSnapshot?: string,
    ): Promise<void> {
      await run('deleteMcp', { name }, () =>
        expectedSourcePath === undefined && expectedSourceSnapshot === undefined
          ? adapter.deleteMcp(name, projectId)
          : adapter.deleteMcp(name, projectId, expectedSourcePath, expectedSourceSnapshot),
      );
    },

    listSkills: (projectId?: string | null): Promise<SkillList> => adapter.listSkills(projectId),
    getSkill: (id: string, projectId?: string | null): Promise<SkillEntry> => adapter.getSkill(id, projectId),

    createSkill(draft: SkillDraft, projectId?: string | null): Promise<SkillEntry> {
      return run('createSkill', draft, () => adapter.createSkill(draft, projectId));
    },

    updateSkill(draft: SkillUpdate, projectId?: string | null): Promise<SkillEntry> {
      return run('updateSkill', draft, () => adapter.updateSkill(draft, projectId));
    },

    listPluginRuntime(): Promise<PluginRuntime> {
      return runForServiceTarget(() => adapter.listPluginRuntime());
    },

    updatePluginPackage(target: string): Promise<void> {
      return runForServiceTarget(() => adapter.updatePluginPackage(target), true);
    },

    preparePluginRemoval(target: PluginRemovalTarget): Promise<PluginRemovalPlan> {
      return runForServiceTarget(() => adapter.preparePluginRemoval(target));
    },

    removePluginDeclaration(plan: PluginRemovalPlan): Promise<void> {
      return runForServiceTarget(() => adapter.removePluginDeclaration(plan), true);
    },

    listSlashCommands(projectId?: string | null): Promise<SlashCommandList> {
      return readResource(() => adapter.listSlashCommands(projectId));
    },

    getSlashCommand(id: string, projectId?: string | null): Promise<SlashCommandEntry> {
      return readResource(() => adapter.getSlashCommand(id, projectId));
    },

    createSlashCommand(draft: SlashCommandDraft, projectId?: string | null): Promise<SlashCommandEntry> {
      return run('createSlashCommand', draft, () => adapter.createSlashCommand(draft, projectId));
    },

    updateSlashCommand(draft: SlashCommandUpdate, projectId?: string | null): Promise<SlashCommandEntry> {
      return run('updateSlashCommand', draft, () => adapter.updateSlashCommand(draft, projectId));
    },

    deleteSlashCommand(draft: SlashCommandDelete, projectId?: string | null): Promise<void> {
      return run('deleteSlashCommand', draft, () => adapter.deleteSlashCommand(draft, projectId));
    },

    getGlobalBehavior(): Promise<BehaviorDocument> {
      return readResource(() => adapter.getGlobalBehavior());
    },

    saveGlobalBehavior(draft: BehaviorUpdate): Promise<BehaviorDocument> {
      return run('saveGlobalBehavior', draft, () => adapter.saveGlobalBehavior(draft));
    },

    getAutostart: (): Promise<boolean> => adapter.getAutostart(),
    setAutostart: (enabled: boolean): Promise<boolean> => adapter.setAutostart(enabled),
    getLidProtection: (): Promise<LidState> => adapter.getLidProtection(),
    setLidProtection: (enabled: boolean): Promise<LidState> => adapter.setLidProtection(enabled),
    getNotificationSettings: (): Promise<NotificationSettings> => adapter.getNotificationSettings(),
    getNotificationPermission: (): Promise<NotificationPermission> => adapter.getNotificationPermission(),
    requestNotificationPermission: (): Promise<NotificationPermission> => adapter.requestNotificationPermission(),
    openNotificationSettings: (): Promise<void> => adapter.openNotificationSettings(),

    setNotificationSettings: (settings: NotificationSettings): Promise<NotificationSettings> =>
      adapter.setNotificationSettings(settings),

    getLoggingState: (): Promise<LoggingState> => adapter.getLoggingState(),
    setLoggingEnabled: (enabled: boolean): Promise<LoggingState> => adapter.setLoggingEnabled(enabled),
    queryLogs: (query: LogQuery): Promise<LogPage> => adapter.queryLogs(query),
    openLogsDirectory: (): Promise<void> => adapter.openLogsDirectory(),
    hideTrayWindow: (): Promise<void> => adapter.hideTrayWindow(),
    openMainWindow: (section: string | null): Promise<void> => adapter.openMainWindow(section),
    quitApp: (): Promise<void> => adapter.quitApp(),
    clearLogs: (): Promise<LoggingState> => adapter.clearLogs(),
    getIslandState: (): Promise<IslandState> => adapter.getIslandState(),
    setIslandEnabled: (enabled: boolean): Promise<IslandState> => adapter.setIslandEnabled(enabled),
    refreshIsland: (): Promise<IslandState> => adapter.refreshIsland(),
    setIslandView: (view: IslandView): Promise<void> => adapter.setIslandView(view),

    islandMessages: (sessionId: string, expectedConnectionGeneration: number): Promise<IslandMessage[]> =>
      adapter.islandMessages(sessionId, expectedConnectionGeneration),

    islandSend: (
      sessionId: string,
      text: string,
      messageId: string,
      expectedConnectionGeneration: number,
    ): Promise<void> => adapter.islandSend(sessionId, text, messageId, expectedConnectionGeneration),

    islandReplyPermission: (
      sessionId: string,
      requestId: string,
      decision: IslandPermissionDecision,
      expectedConnectionGeneration: number,
    ): Promise<void> => adapter.islandReplyPermission(sessionId, requestId, decision, expectedConnectionGeneration),

    islandReplyQuestion: (
      sessionId: string,
      formId: string,
      answer: IslandAnswer,
      expectedConnectionGeneration: number,
    ): Promise<void> => adapter.islandReplyQuestion(sessionId, formId, answer, expectedConnectionGeneration),

    islandCancelQuestion: (sessionId: string, formId: string, expectedConnectionGeneration: number): Promise<void> =>
      adapter.islandCancelQuestion(sessionId, formId, expectedConnectionGeneration),

    islandInterrupt: (sessionId: string, expectedConnectionGeneration: number): Promise<void> =>
      adapter.islandInterrupt(sessionId, expectedConnectionGeneration),

    getMcpProxyState: (): Promise<McpProxyStateDto> => adapter.getMcpProxyState(),
    getMomHttpSettings: (): Promise<MomHttpSettings> => adapter.getMomHttpSettings(),
    setMomHttpSettings: (settings: MomHttpSettings): Promise<void> => adapter.setMomHttpSettings(settings),
    rotateMomHttpKey: (): Promise<string> => adapter.rotateMomHttpKey(),
    getMcpProxySettings: (): Promise<McpProxySettingsDto> => adapter.getMcpProxySettings(),

    saveMcpProxySettings: (settings: McpProxySettingsDto, expectedRevision: number): Promise<void> =>
      adapter.saveMcpProxySettings(settings, expectedRevision),

    getMcpProxyServer: (id: string): Promise<McpProxyServerDto> => adapter.getMcpProxyServer(id),

    createMcpProxyServer: (server: McpProxyServerDto, expectedRevision: number): Promise<McpProxyServerDto> =>
      adapter.createMcpProxyServer(server, expectedRevision),

    updateMcpProxyServer: (server: McpProxyServerDto, expectedRevision: number): Promise<McpProxyServerDto> =>
      adapter.updateMcpProxyServer(server, expectedRevision),

    deleteMcpProxyServer: (id: string, expectedRevision: number): Promise<void> =>
      adapter.deleteMcpProxyServer(id, expectedRevision),

    importMcpProxyServer: (request: ImportMcpProxyServerRequest): Promise<McpProxyServerDto> =>
      adapter.importMcpProxyServer(request),

    closeMcpProxyUnit: (request: CloseMcpProxyUnitRequest): Promise<void> => adapter.closeMcpProxyUnit(request),
    listMcpProxyProcesses: () => adapter.listMcpProxyProcesses(),

    async saveGroup(value: Group) {
      await run('saveGroup', value, () => adapter.saveGroup(value));
      await refresh();
    },

    async loadSlimPresets() {
      const seq = ++slimPresetRequestSeq;
      slimPresetsLoading = true;
      slimPresetsError = null;
      try {
        const result = await adapter.listSlimPresets();
        if (seq === slimPresetRequestSeq) slimPresets = result;
      } catch (err) {
        if (seq === slimPresetRequestSeq) slimPresetsError = err as CommandError;
      } finally {
        if (seq === slimPresetRequestSeq) slimPresetsLoading = false;
      }
    },

    async saveSlimPreset(name: string, cfg: Record<string, unknown>, originalName?: string) {
      await run('saveSlimPreset', { name }, () => adapter.saveSlimPreset(name, cfg, originalName));
      const seq = ++slimPresetRequestSeq;
      slimPresetsLoading = true;
      slimPresetsError = null;
      try {
        const result = await adapter.listSlimPresets();
        if (seq === slimPresetRequestSeq) slimPresets = result;
      } catch (err) {
        if (seq === slimPresetRequestSeq) slimPresetsError = err as CommandError;
      } finally {
        if (seq === slimPresetRequestSeq) slimPresetsLoading = false;
      }
    },

    async deleteSlimPreset(name: string) {
      await run('deleteSlimPreset', { name }, () => adapter.deleteSlimPreset(name));
      slimPresets = slimPresets.filter((p) => p.name !== name);
    },

    async deleteGroup(id: string) {
      await run('deleteGroup', { id }, () => adapter.deleteGroup(id));
      await refresh();
    },

    async switchGroup(id: string) {
      switching = true;

      try {
        await run('switchGroup', { id }, () => adapter.switchGroup(id));
        await refresh();
      } finally {
        switching = false;
      }
    },

    loadCatalog(provider?: string) {
      return loadCatalog(provider);
    },

    async loadTokenUsageRecords(): Promise<TokenUsageRecord[]> {
      return runForServiceTarget(() => adapter.opencodeTokenUsageRecords());
    },

    async loadActiveSessions(): Promise<number> {
      return runForServiceTarget(() => adapter.opencodeActiveSessions());
    },

    loadTokenUsageSnapshot(refresh = false, knownRevision?: number): Promise<TokenUsageSnapshot> {
      return runForServiceTarget(() => adapter.opencodeTokenUsageSnapshot(refresh, knownRevision));
    },

    async refreshCatalog(provider?: string) {
      return loadCatalog(provider);
    },

    models() {
      return providers.flatMap((provider) =>
        Object.values(provider.models).map((model) => ({
          ...model,
          ref: `${provider.name}/${model.id}` as ModelRef,
          providerId: provider.name,
        })),
      );
    },

    catalogModels() {
      return catalog;
    },
  };
}

export type ConfigStore = ReturnType<typeof createConfigStore>;
