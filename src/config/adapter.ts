import type { AgentDefinition } from '$src/types/agents.js';
import type {
  AppInfo,
  AppPreferences,
  AppState,
  CommandError,
  OpenCodeInstallation,
  OpenCodeServiceStatus,
  OpenCodeUpdateCheck,
  ProjectFolder,
  ProjectPage,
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
import type { Group, GroupType } from '$src/types/groups.js';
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
import type { ModelCatalogEntry, ModelEditor, ModelFields, ModelRef, ModelSection } from '$src/types/models.js';
import type { NotificationPermission, NotificationSettings } from '$src/types/notifications.js';
import type { PluginRemovalPlan, PluginRemovalTarget, PluginRuntime } from '$src/types/plugins.js';
import type { LidState } from '$src/types/power.js';
import type { PromptGenerationRequest } from '$src/types/prompt-generation.js';
import type { ProviderEditor, ProviderFields, ProviderSection } from '$src/types/providers.js';
import type { SkillDraft, SkillEntry, SkillList, SkillUpdate } from '$src/types/skills.js';
import type { TokenUsageRecord, TokenUsageSnapshot } from '$src/types/stats.js';
import { GROUP_TYPE_NATIVE, GROUP_TYPE_OMO, GROUP_TYPE_SLIM } from '$src/utils/constants.js';

type Result<T> = Promise<T>;

// Persisted config schema values are frozen for backward compatibility.
const GROUP_TYPE_WIRE: Record<GroupType, string> = {
  native: 'opencode',
  slim: 'slim',
  omo: 'oh-my-openagent',
};
export const groupTypeToWire = (type: GroupType): string => GROUP_TYPE_WIRE[type];
export const groupTypeFromWire = (value: unknown): GroupType => {
  switch (value) {
    case 'opencode':
      return GROUP_TYPE_NATIVE;
    case 'slim':
      return GROUP_TYPE_SLIM;
    case 'oh-my-openagent':
      return GROUP_TYPE_OMO;
    default:
      throw {
        code: 'configuration_failed',
        message: 'Configuration contains an unsupported group type.',
      } satisfies CommandError;
  }
};

// Domain operations: business commands served by the authenticated management HTTP API.
export interface DomainAdapter {
  loadAppState(): Result<AppState>;
  getAppInfo(): Result<AppInfo>;
  checkForUpdates(): Result<UpdateCheck>;
  getOpenCodeInstallation(): Result<OpenCodeInstallation>;
  getOpenCodeServiceStatus(): Result<OpenCodeServiceStatus>;
  setOpenCodeServiceTarget(url: string | null, password?: string | null): Result<OpenCodeServiceStatus>;
  checkOpenCodeUpdate(): Result<OpenCodeUpdateCheck>;

  upgradeOpenCode(
    expectedBinaryPath: string,
    expectedVersion: string,
    targetVersion: string,
  ): Result<OpenCodeInstallation>;

  addProject(path: string): Result<ProjectFolder>;
  removeProject(id: string): Result<void>;
  selectProject(id: string | null): Result<void>;
  opencodeListModels(provider?: string): Result<ModelCatalogEntry[]>;
  generatePrompt(request: PromptGenerationRequest): Result<string>;
  opencodeReload(): Result<void>;
  opencodeActiveSessions(): Result<number>;
  opencodeTokenUsageRecords(): Result<TokenUsageRecord[]>;
  opencodeTokenUsageSnapshot(refresh: boolean, knownRevision?: number): Result<TokenUsageSnapshot>;
  getProviderEditor(id: string): Result<ProviderEditor>;
  getProviderSection(id: string, expectedRevision: string, section: ProviderSection): Result<unknown>;
  getModelEditor(ref: ModelRef): Result<ModelEditor>;
  getModelSection(ref: ModelRef, expectedRevision: string, section: ModelSection): Result<unknown>;
  createProviderFields(value: { name: string; fields: ProviderFields }): Result<ProviderEditor>;
  updateProviderFields(value: { id: string; expectedRevision: string; fields: ProviderFields }): Result<ProviderEditor>;
  createModelFields(value: { providerId: string; id: string; fields: ModelFields }): Result<ModelEditor>;
  updateModelFields(value: {
    ref: ModelRef;
    expectedRevision: string;
    fields: ModelFields & { modelId?: string };
  }): Result<ModelEditor>;
  deleteProvider(id: string): Result<void>;
  deleteModel(ref: ModelRef): Result<void>;
  listAgents(projectId?: string | null): Result<AgentDefinition[]>;
  getAgent(id: string, projectId?: string | null): Result<AgentDefinition>;
  createAgent(value: AgentDefinition, projectId?: string | null): Result<AgentDefinition>;
  updateAgent(value: AgentDefinition, projectId?: string | null): Result<AgentDefinition>;
  deleteAgent(id: string, storage?: AgentDefinition['storage'], projectId?: string | null): Result<void>;
  listMcps(projectId?: string | null): Result<McpList>;
  getMcp(name: string, projectId?: string | null): Result<McpServer>;
  createMcp(draft: McpDraft, projectId?: string | null): Result<McpServer>;
  updateMcp(draft: McpUpdate, projectId?: string | null): Result<McpServer>;
  setMcpDisabled(draft: McpDisabledUpdate, projectId?: string | null): Result<McpServer>;
  deleteMcp(
    name: string,
    projectId?: string | null,
    expectedSourcePath?: string,
    expectedSourceSnapshot?: string,
  ): Result<void>;
  listSkills(projectId?: string | null): Result<SkillList>;
  getSkill(id: string, projectId?: string | null): Result<SkillEntry>;
  createSkill(draft: SkillDraft, projectId?: string | null): Result<SkillEntry>;
  updateSkill(draft: SkillUpdate, projectId?: string | null): Result<SkillEntry>;
  listPluginRuntime(): Result<PluginRuntime>;
  updatePluginPackage(target: string): Result<void>;
  preparePluginRemoval(target: PluginRemovalTarget): Result<PluginRemovalPlan>;
  removePluginDeclaration(plan: PluginRemovalPlan): Result<void>;
  listSlashCommands(projectId?: string | null): Result<SlashCommandList>;
  getSlashCommand(id: string, projectId?: string | null): Result<SlashCommandEntry>;
  createSlashCommand(draft: SlashCommandDraft, projectId?: string | null): Result<SlashCommandEntry>;
  updateSlashCommand(draft: SlashCommandUpdate, projectId?: string | null): Result<SlashCommandEntry>;
  deleteSlashCommand(draft: SlashCommandDelete, projectId?: string | null): Result<void>;
  getGlobalBehavior(): Result<BehaviorDocument>;
  saveGlobalBehavior(draft: BehaviorUpdate): Result<BehaviorDocument>;
  getNotificationSettings(): Result<NotificationSettings>;
  getNotificationPermission(): Result<NotificationPermission>;
  requestNotificationPermission(): Result<NotificationPermission>;
  setNotificationSettings(settings: NotificationSettings): Result<NotificationSettings>;
  getLoggingState(): Result<LoggingState>;
  setLoggingEnabled(enabled: boolean): Result<LoggingState>;
  queryLogs(query: LogQuery): Result<LogPage>;
  clearLogs(): Result<LoggingState>;
  getIslandState(): Result<IslandState>;
  setIslandEnabled(enabled: boolean): Result<IslandState>;
  refreshIsland(): Result<IslandState>;
  setIslandView(view: IslandView): Result<void>;
  islandMessages(sessionId: string, expectedConnectionGeneration: number): Result<IslandMessage[]>;
  islandSend(sessionId: string, text: string, messageId: string, expectedConnectionGeneration: number): Result<void>;

  islandReplyPermission(
    sessionId: string,
    requestId: string,
    decision: IslandPermissionDecision,
    expectedConnectionGeneration: number,
  ): Result<void>;

  islandReplyQuestion(
    sessionId: string,
    formId: string,
    answer: IslandAnswer,
    expectedConnectionGeneration: number,
  ): Result<void>;

  islandCancelQuestion(sessionId: string, formId: string, expectedConnectionGeneration: number): Result<void>;
  islandInterrupt(sessionId: string, expectedConnectionGeneration: number): Result<void>;
  getMcpProxyState(): Result<McpProxyStateDto>;
  getMomHttpSettings(): Result<MomHttpSettings>;
  setMomHttpSettings(settings: MomHttpSettings): Result<void>;
  rotateMomHttpKey(): Result<string>;
  getMcpProxySettings(): Result<McpProxySettingsDto>;
  saveMcpProxySettings(settings: McpProxySettingsDto, expectedRevision: number): Result<void>;
  getMcpProxyServer(id: string): Result<McpProxyServerDto>;
  createMcpProxyServer(server: McpProxyServerDto, expectedRevision: number): Result<McpProxyServerDto>;
  updateMcpProxyServer(server: McpProxyServerDto, expectedRevision: number): Result<McpProxyServerDto>;
  deleteMcpProxyServer(id: string, expectedRevision: number): Result<void>;
  importMcpProxyServer(request: ImportMcpProxyServerRequest): Result<McpProxyServerDto>;
  closeMcpProxyUnit(request: CloseMcpProxyUnitRequest): Result<void>;
  listMcpProxyProcesses(): Result<{
    generation: number;
    processes: { id: string; serviceId: string; pid: number | null; uptime: number }[];
  }>;
  saveGroup(value: Group): Result<Group>;
  deleteGroup(id: string): Result<void>;
  switchGroup(id: string): Result<void>;
  readPreferences(): Result<AppPreferences>;
  savePreferences(preferences: AppPreferences): Result<void>;
}

// Platform operations: the native-only desktop capabilities served by Tauri IPC.
export interface PlatformAdapter {
  openProjectPage(page: ProjectPage): Result<void>;
  pickProjectFolder(): Result<string | null>;
  openNotificationSettings(): Result<void>;
  openLogsDirectory(): Result<void>;
  getAutostart(): Result<boolean>;
  setAutostart(enabled: boolean): Result<boolean>;
  getLidProtection(): Result<LidState>;
  setLidProtection(enabled: boolean): Result<LidState>;
  /** Hide the tray popup window (tray window only). */
  hideTrayWindow(): Result<void>;
  /** Open the main window, optionally scrolled to a named section. */
  openMainWindow(section: string | null): Result<void>;
  /** Quit the application. */
  quitApp(): Result<void>;
}

// Composed adapter consumed by the store and UI; keeps existing imports working.
export type CommandAdapter = DomainAdapter & PlatformAdapter;

export type TauriInvoke = <T>(command: string, args?: Record<string, unknown>) => Promise<T>;

// Only platform capabilities stay on the native adapter; all business commands
// are overridden by the HTTP transport (see transport.ts).
export type NativeAdapter = PlatformAdapter;

// Persisted group.type uses frozen wire values; canonicalize at the IPC boundary only.
const readGroup = (group: Group): Group => ({ ...group, type: groupTypeFromWire(group.type) });
const writeGroup = (group: Group): Group => ({ ...group, type: groupTypeToWire(group.type) as GroupType });
const projectScope = (projectId?: string | null) => (projectId == null ? {} : { projectId });

export function createTauriAdapter(invoke: TauriInvoke): NativeAdapter {
  return {
    openProjectPage: (page) => invoke('open_project_page', { page }),
    pickProjectFolder: () => invoke('pick_project_folder'),
    getAutostart: () => invoke('get_autostart'),
    setAutostart: (enabled) => invoke('set_autostart', { enabled }),
    getLidProtection: () => invoke('get_lid_protection'),
    setLidProtection: (enabled) => invoke('set_lid_protection', { enabled }),
    openNotificationSettings: () => invoke('open_notification_settings'),
    openLogsDirectory: () => invoke('open_logs_directory'),
    hideTrayWindow: () => invoke('hide_tray_window'),
    openMainWindow: (section) => invoke('open_main_window', { section }),
    quitApp: () => invoke('quit_app'),
  };
}
