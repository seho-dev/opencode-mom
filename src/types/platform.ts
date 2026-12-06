// Platform-managed OS state: lid protection and notification authorization.
// power.ts + notifications.ts merged here.

export type LidPhase = 'disabled' | 'idle' | 'checking' | 'protected' | 'unknown' | 'error';

export interface LidState {
  enabled: boolean;
  phase: LidPhase;
  activeSessions?: number;
  error?: string;
}

export type NotificationPermission = 'prompt' | 'granted' | 'denied' | 'unavailable' | 'unsupported';

export interface NotificationSettings {
  enabled: boolean;
  agentCompleted: boolean;
  approvalRequired: boolean;
  agentError: boolean;
}
