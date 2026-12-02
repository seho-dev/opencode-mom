import type { AgentDefinition } from '$src/types/agents.js';
import type {
  AppInfo,
  OpenCodeInstallation,
  OpenCodeServiceStatus,
  OpenCodeUpdateCheck,
  ProjectPage,
} from '$src/types/app.js';
import type { BehaviorDocument } from '$src/types/behavior.js';
import type { SlashCommandEntry, SlashCommandList } from '$src/types/commands.js';
import type {
  IslandAnswer,
  IslandMessage,
  IslandPermissionDecision,
  IslandState,
  IslandView,
} from '$src/types/island.js';
import type { LoggingState, LogPage, LogQuery } from '$src/types/logging.js';
import type { McpList, McpServer } from '$src/types/mcp.js';
import type {
  CloseMcpProxyUnitRequest,
  ImportMcpProxyServerRequest,
  McpProxyServerDto,
  McpProxySettingsDto,
  McpProxyStateDto,
  MomHttpSettings,
} from '$src/types/mcp-proxy.js';
import type { ModelRef, ModelSection } from '$src/types/models.js';
import type { NotificationPermission, NotificationSettings } from '$src/types/notifications.js';
import type { LidState } from '$src/types/power.js';
import type { ProviderSection } from '$src/types/providers.js';
import type { SkillEntry, SkillList } from '$src/types/skills.js';
import type { CommandAdapter } from './adapter.js';
import { readResource } from './errors.js';

export function makeFacade(adapter: CommandAdapter) {
  return {
    // --- providers / models (read-only editors) ---
    getProviderEditor: (id: string) => adapter.getProviderEditor(id),
    getProviderSection: (id: string, expectedRevision: string, section: ProviderSection) =>
      adapter.getProviderSection(id, expectedRevision, section),
    getModelEditor: (ref: ModelRef) => adapter.getModelEditor(ref),
    getModelSection: (ref: ModelRef, expectedRevision: string, section: ModelSection) =>
      adapter.getModelSection(ref, expectedRevision, section),

    // --- agents (read-only) ---
    listAgents: (projectId?: string | null): Promise<AgentDefinition[]> => adapter.listAgents(projectId),
    getAgent: (id: string, projectId?: string | null): Promise<AgentDefinition> => adapter.getAgent(id, projectId),

    // --- mcp (read-only) ---
    listMcps: (projectId?: string | null): Promise<McpList> => adapter.listMcps(projectId),
    getMcp: (name: string, projectId?: string | null): Promise<McpServer> => adapter.getMcp(name, projectId),

    // --- skills (read-only) ---
    listSkills: (projectId?: string | null): Promise<SkillList> => adapter.listSkills(projectId),
    getSkill: (id: string, projectId?: string | null): Promise<SkillEntry> => adapter.getSkill(id, projectId),

    // --- slash commands (read-only via readResource) ---
    listSlashCommands(projectId?: string | null): Promise<SlashCommandList> {
      return readResource(() => adapter.listSlashCommands(projectId));
    },
    getSlashCommand(id: string, projectId?: string | null): Promise<SlashCommandEntry> {
      return readResource(() => adapter.getSlashCommand(id, projectId));
    },

    // --- behavior (read-only via readResource) ---
    getGlobalBehavior(): Promise<BehaviorDocument> {
      return readResource(() => adapter.getGlobalBehavior());
    },

    // --- app info / updates ---
    getAppInfo: (): Promise<AppInfo> => adapter.getAppInfo(),
    checkOpenCodeUpdate: (): Promise<OpenCodeUpdateCheck> => adapter.checkOpenCodeUpdate(),
    upgradeOpenCode: (
      expectedBinaryPath: string,
      expectedVersion: string,
      targetVersion: string,
    ): Promise<OpenCodeInstallation> => adapter.upgradeOpenCode(expectedBinaryPath, expectedVersion, targetVersion),
    getOpenCodeInstallation: (): Promise<OpenCodeInstallation> => adapter.getOpenCodeInstallation(),
    getOpenCodeServiceStatus: (): Promise<OpenCodeServiceStatus> => adapter.getOpenCodeServiceStatus(),

    // --- project helpers ---
    openProjectPage: (page: ProjectPage): Promise<void> => adapter.openProjectPage(page),
    pickProjectFolder: (): Promise<string | null> => adapter.pickProjectFolder(),

    // --- autostart / lid ---
    getAutostart: (): Promise<boolean> => adapter.getAutostart(),
    setAutostart: (enabled: boolean): Promise<boolean> => adapter.setAutostart(enabled),
    getLidProtection: (): Promise<LidState> => adapter.getLidProtection(),
    setLidProtection: (enabled: boolean): Promise<LidState> => adapter.setLidProtection(enabled),

    // --- notifications ---
    getNotificationSettings: (): Promise<NotificationSettings> => adapter.getNotificationSettings(),
    getNotificationPermission: (): Promise<NotificationPermission> => adapter.getNotificationPermission(),
    requestNotificationPermission: (): Promise<NotificationPermission> => adapter.requestNotificationPermission(),
    openNotificationSettings: (): Promise<void> => adapter.openNotificationSettings(),
    setNotificationSettings: (settings: NotificationSettings): Promise<NotificationSettings> =>
      adapter.setNotificationSettings(settings),

    // --- logging ---
    getLoggingState: (): Promise<LoggingState> => adapter.getLoggingState(),
    setLoggingEnabled: (enabled: boolean): Promise<LoggingState> => adapter.setLoggingEnabled(enabled),
    queryLogs: (query: LogQuery): Promise<LogPage> => adapter.queryLogs(query),
    openLogsDirectory: (): Promise<void> => adapter.openLogsDirectory(),
    clearLogs: (): Promise<LoggingState> => adapter.clearLogs(),

    // --- tray / window ---
    hideTrayWindow: (): Promise<void> => adapter.hideTrayWindow(),
    openMainWindow: (section: string | null): Promise<void> => adapter.openMainWindow(section),
    quitApp: (): Promise<void> => adapter.quitApp(),

    // --- island ---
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

    // --- mcp proxy ---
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
  };
}
