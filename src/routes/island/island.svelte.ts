import { tick, untrack } from 'svelte';
import { readError } from '$src/components/configuration/read-error.js';
import type { ConfigStore } from '$src/config/store.svelte.js';
import type { I18n } from '$src/i18n/i18n.svelte.js';
import type {
  IslandAnswer,
  IslandMessage,
  IslandPermission,
  IslandPermissionDecision,
  IslandSession,
  IslandState,
  IslandView,
} from '$src/types/island.js';

export class IslandStore {
  // --- raw state ---
  snapshot = $state.raw<IslandState | null>(null);
  view = $state<IslandView>('compact');
  resizing = $state(false);
  selectedId = $state('');
  messages = $state.raw<IslandMessage[]>([]);
  messageSession = $state('');
  reading = $state(false);
  messagesLoading = $state(false);
  stateAvailable = $state(false);
  queryError = $state('');
  operationError = $state('');
  listenerError = $state('');
  busy = $state(false);
  compactPermissionKey = $state('');
  domHovered = $state(false);
  nativeHovered = $state(false);
  compactFocused = $state(false);
  detailsOpen = $state(false);
  permissionMenuKey = $state('');
  permissionAttempt = $state<{
    sessionId: string;
    id: string;
    status: 'replying' | 'checking' | 'pending' | 'uncertain';
    error: string;
  } | null>(null);
  drafts = $state<
    Record<string, { text: string; id: string; uncertain: boolean; conflict: boolean; refreshed: boolean }>
  >({});
  connectionGeneration = $state(0);
  completion = $state<number | null>(null);
  completionCount = $state(0);

  // --- non-reactive bookkeeping ---
  mounted = false;
  queued = false;
  manualQueued = false;
  refreshQueued = false;
  viewVersion = 0;
  stateVersion = 0;
  messageRequest = 0;
  messagesReading = false;
  messagesQueued = false;
  manualMessagesQueued = false;
  resizeVersion = 0;
  resizeRequest: { view: IslandView; version: number; collapsed: boolean } | null = null;
  resizingTo: IslandView | null = null;
  nativeView: IslandView = 'compact';
  timer: ReturnType<typeof setTimeout> | undefined;
  peekTimer: ReturnType<typeof setTimeout> | undefined;
  entryTimer: ReturnType<typeof setTimeout> | undefined;
  completionTimer: ReturnType<typeof setTimeout> | undefined;
  seenCompletionSequence: number | null = null;
  completionSerial = 0;
  completionRemaining = 3600;
  completionStartedAt = 0;

  // --- derived ---
  readonly expanded = $derived(this.view === 'expanded');
  readonly peeking = $derived(this.view === 'peek');
  readonly compactHovered = $derived(this.domHovered || this.nativeHovered);
  readonly pendingIds = $derived(
    new Set(
      [...(this.snapshot?.permissions ?? []), ...(this.snapshot?.questions ?? [])].map((entry) => entry.sessionId),
    ),
  );
  readonly pendingCount = $derived((this.snapshot?.permissions.length ?? 0) + (this.snapshot?.questions.length ?? 0));
  readonly sessions = $derived.by(() => {
    const entries = this.snapshot?.sessions ?? [];
    return entries
      .filter((entry) => !entry.parentId || this.pendingIds.has(entry.id) || entry.status === 'running')
      .sort((a, b) => this.priority(a) - this.priority(b) || b.updatedAt - a.updatedAt);
  });
  readonly selected = $derived(this.sessions.find((entry) => entry.id === this.selectedId));
  readonly permissions = $derived(
    this.snapshot?.permissions.filter((entry) => entry.sessionId === this.selectedId) ?? [],
  );
  readonly questions = $derived(this.snapshot?.questions.filter((entry) => entry.sessionId === this.selectedId) ?? []);
  readonly draft = $derived(this.drafts[this.selectedId]);
  readonly connection = $derived(
    this.snapshot?.enabled === false
      ? 'disabled'
      : !this.stateAvailable && this.queryError
        ? 'error'
        : (this.snapshot?.connection ?? 'connecting'),
  );
  readonly runningCount = $derived(
    this.connection === 'connected'
      ? (this.snapshot?.sessions.filter((session) => session.status === 'running').length ?? 0)
      : null,
  );
  readonly canWrite = $derived(
    this.snapshot?.enabled === true && this.connection === 'connected' && !!this.selected && !this.busy,
  );
  readonly geometryKnown = $derived(
    !!this.snapshot &&
      Number.isFinite(this.snapshot.topInset) &&
      this.snapshot.topInset >= 0 &&
      Number.isFinite(this.snapshot.notchWidth) &&
      this.snapshot.notchWidth >= 0,
  );
  readonly topInset = $derived(
    Number.isFinite(this.snapshot?.topInset) ? Math.max(0, this.snapshot?.topInset ?? 0) : 0,
  );
  readonly notchWidth = $derived(
    Number.isFinite(this.snapshot?.notchWidth) ? Math.max(0, this.snapshot?.notchWidth ?? 0) : 0,
  );
  readonly hasNotch = $derived(this.topInset > 0 && this.notchWidth > 0);
  readonly idleWidth = $derived(this.hasNotch ? Math.max(this.notchWidth + 112, 200) : 320);
  readonly notchedCompact = $derived(this.view === 'compact' && this.hasNotch);
  readonly hasCompactAttention = $derived(
    this.snapshot?.enabled === true && this.connection === 'connected' && !!this.snapshot?.permissions.length,
  );
  readonly compactAttention = $derived(this.peeking && this.hasCompactAttention);
  readonly compactConnected = $derived(this.snapshot?.enabled === true && this.connection === 'connected');
  readonly completionActive = $derived(this.compactConnected && this.completion !== null);
  readonly running = $derived(
    this.snapshot?.enabled === true && this.connection === 'connected' && (this.runningCount ?? 0) > 0,
  );

  constructor(
    private config: ConfigStore,
    private i18n: I18n,
  ) {}

  // --- pure helpers ---
  notificationLabel() {
    const permCount = this.snapshot?.permissions.length ?? 0;
    return this.hasCompactAttention
      ? this.i18n.t('island.notification.approval', { count: permCount })
      : this.completionActive
        ? this.i18n.t(
            this.completionCount > 1 ? 'island.notification.completedCount' : 'island.notification.completed',
            { count: this.completionCount },
          )
        : '';
  }

  samePermission(a: IslandPermission, b: { sessionId: string; id: string } | null) {
    return a.sessionId === b?.sessionId && a.id === b?.id;
  }

  permissionKey(permission: IslandPermission) {
    return `${permission.sessionId}/${permission.id}`;
  }

  priority(session: IslandSession) {
    return this.pendingIds.has(session.id) ? 0 : session.status === 'running' ? 1 : 2;
  }

  project(session: IslandSession) {
    return (
      session.directory
        .replace(/[\\/]+$/, '')
        .split(/[\\/]/)
        .pop() || session.directory
    );
  }

  // --- completion ---
  clearCompletion() {
    clearTimeout(this.completionTimer);
    this.completionTimer = undefined;
    this.completion = null;
    this.completionCount = 0;
    this.completionSerial = 0;
    this.completionRemaining = 3600;
  }

  presentCompletion() {
    if (
      !this.mounted ||
      !this.completionCount ||
      !this.compactConnected ||
      this.hasCompactAttention ||
      this.completionTimer !== undefined
    )
      return;

    if (this.completion === null) {
      this.completion = ++this.completionSerial;
      this.completionRemaining = 3600;
    }

    this.completionStartedAt = performance.now();
    this.completionTimer = setTimeout(() => {
      this.completionTimer = undefined;
      if (!this.mounted) return;
      this.completionCount -= 1;
      this.completion = null;
      this.presentCompletion();
    }, this.completionRemaining);
  }

  syncCompletion(result: IslandState) {
    const sequence = result.completionSequence;
    if (
      !result.enabled ||
      result.connection !== 'connected' ||
      typeof sequence !== 'number' ||
      !Number.isSafeInteger(sequence) ||
      sequence < 0
    ) {
      this.clearCompletion();
      this.seenCompletionSequence = null;
      return;
    }

    const previous = this.seenCompletionSequence;
    this.seenCompletionSequence = Math.max(sequence, previous ?? sequence);
    if (previous !== null && sequence > previous) {
      // ponytail: cap bursts at 256 cues; aggregate notices if sustained completion volume requires it.
      this.completionCount = Math.min(256, this.completionCount + sequence - previous);
    }

    if (result.permissions.length) {
      if (this.completionTimer !== undefined) {
        clearTimeout(this.completionTimer);
        this.completionTimer = undefined;
        this.completionRemaining = Math.max(
          0,
          this.completionRemaining - (performance.now() - this.completionStartedAt),
        );
      }
      return;
    }

    this.presentCompletion();
  }

  syncPermission(result: IslandState, manual: boolean) {
    if (
      !result.enabled ||
      result.connection !== 'connected' ||
      !result.permissions.some((entry) => this.permissionKey(entry) === this.permissionMenuKey && entry.save?.length)
    )
      this.permissionMenuKey = '';

    if (!result.enabled || result.connection !== 'connected' || this.permissionAttempt?.status === 'replying') return;

    if (this.permissionAttempt) {
      if (!result.permissions.some((entry) => this.samePermission(entry, this.permissionAttempt)))
        this.permissionAttempt = null;
      else if (manual) this.permissionAttempt = null;
      else if (this.permissionAttempt.status === 'checking') this.permissionAttempt.status = 'pending';
    }

    if (!result.permissions.some((entry) => this.permissionKey(entry) === this.compactPermissionKey))
      this.compactPermissionKey = result.permissions[0] ? this.permissionKey(result.permissions[0]) : '';
  }

  canReplyPermission(permission: IslandPermission) {
    return (
      this.mounted &&
      this.stateAvailable &&
      this.snapshot?.enabled === true &&
      this.connection === 'connected' &&
      !this.busy &&
      !this.permissionAttempt &&
      this.snapshot.permissions.some((entry) => this.samePermission(entry, permission))
    );
  }

  async replyPermission(permission: IslandPermission, decision: IslandPermissionDecision, generation: number) {
    if (!this.mounted || generation !== this.connectionGeneration || !this.canReplyPermission(permission)) return;

    const current = this.snapshot?.permissions.find((entry) => this.samePermission(entry, permission));
    if (decision === 'always' && !current?.save?.length) return;

    const { sessionId, id } = permission;
    this.busy = true;
    this.permissionMenuKey = '';
    this.operationError = '';
    this.permissionAttempt = { sessionId, id, status: 'replying', error: '' };

    try {
      await this.config.islandReplyPermission(sessionId, id, decision, generation);
      if (!this.mounted || generation !== this.connectionGeneration) return;

      this.permissionAttempt.status = 'checking';
      this.stateVersion += 1;
      this.requestRead(false, true);
    } catch (cause) {
      if (!this.mounted || generation !== this.connectionGeneration) return;

      this.permissionAttempt.status = 'uncertain';
      this.permissionAttempt.error = readError(cause);
      this.requestRead();
    } finally {
      if (this.mounted && generation === this.connectionGeneration) {
        this.busy = false;
        if (!this.compactHovered && !this.compactFocused && !this.detailsOpen && !this.permissionMenuKey)
          this.scheduleCompact();
      }
    }
  }

  compactFocusHandler(event: FocusEvent) {
    if (!this.mounted || this.expanded || this.snapshot?.enabled === false) return;

    this.compactFocused =
      event.type === 'focusin' ||
      (event.currentTarget instanceof HTMLElement &&
        event.relatedTarget instanceof Node &&
        event.currentTarget.contains(event.relatedTarget));

    if (this.compactFocused) this.revealDetails();
    else {
      this.detailsOpen = false;
      this.permissionMenuKey = '';
      this.scheduleCompact();
    }
  }

  revealDetails(immediate = false) {
    if (!this.mounted || !this.geometryKnown || this.expanded || this.snapshot?.enabled === false) return;

    clearTimeout(this.peekTimer);
    this.peekTimer = undefined;

    if (immediate) {
      this.detailsOpen = true;
      clearTimeout(this.entryTimer);
      this.entryTimer = undefined;
      void this.setView('peek');
    } else if (this.entryTimer === undefined) {
      this.entryTimer = setTimeout(() => {
        this.entryTimer = undefined;
        if (this.mounted && (this.compactHovered || this.compactFocused)) void this.setView('peek');
      }, 100);
    }
  }

  keepPeek() {
    return (
      this.compactHovered ||
      this.compactFocused ||
      this.detailsOpen ||
      !!this.permissionMenuKey ||
      this.busy ||
      this.permissionAttempt?.status === 'replying' ||
      this.permissionAttempt?.status === 'checking'
    );
  }

  scheduleCompact() {
    clearTimeout(this.peekTimer);
    this.peekTimer = undefined;
    if (!this.mounted || (!this.peeking && this.resizingTo !== 'peek') || this.keepPeek()) return;

    this.peekTimer = setTimeout(() => {
      this.peekTimer = undefined;
      if (!this.keepPeek() && !this.expanded && this.resizingTo !== 'expanded') void this.setView('compact');
    }, 180);
  }

  enterDetails(source: 'dom' | 'native') {
    if (!this.mounted || !this.geometryKnown || this.expanded || this.snapshot?.enabled === false) return;

    if (source === 'dom') {
      if (this.domHovered) return;
      this.domHovered = true;
    } else {
      if (this.nativeHovered) return;
      this.nativeHovered = true;
    }

    this.revealDetails();
  }

  leaveDetails(source: 'dom' | 'native') {
    if (!this.mounted || this.expanded || this.snapshot?.enabled === false) return;

    if (source === 'dom') this.domHovered = false;
    else this.nativeHovered = false;

    if (this.compactHovered) return;

    if (!this.compactFocused) {
      this.detailsOpen = false;
      clearTimeout(this.entryTimer);
      this.entryTimer = undefined;
    }

    this.scheduleCompact();
  }

  dismissDetails() {
    clearTimeout(this.entryTimer);
    this.entryTimer = undefined;
    clearTimeout(this.peekTimer);
    this.peekTimer = undefined;
    this.detailsOpen = false;
    this.domHovered = false;
    this.nativeHovered = false;
    this.compactFocused = false;
    this.permissionMenuKey = '';
  }

  outsideDetails(event: PointerEvent) {
    if (!(event.target instanceof Element) || !event.target.closest('.approval-options, .approval-dropdown')) {
      this.permissionMenuKey = '';
      if (!(event.target instanceof Element) || !event.target.closest('.island')) {
        this.detailsOpen = false;
        this.scheduleCompact();
      }
    }
  }

  async togglePermissionMenu(permission: IslandPermission, toggle = true) {
    if (!this.canReplyPermission(permission) || !permission.save?.length) return;

    const generation = this.connectionGeneration;
    const key = this.permissionKey(permission);

    this.permissionMenuKey = toggle && this.permissionMenuKey === key ? '' : key;

    if (!this.permissionMenuKey) this.scheduleCompact();
    else if (this.expanded) {
      await tick();
      if (this.mounted && generation === this.connectionGeneration && this.expanded && this.permissionMenuKey === key)
        document.getElementById(`approval-options-${key}`)?.scrollIntoView?.({ block: 'nearest' });
    }
  }

  async closePermissionMenu(focus = false) {
    const key = this.permissionMenuKey;
    const generation = this.connectionGeneration;

    this.permissionMenuKey = '';

    if (focus && key) {
      await tick();
      if (!this.mounted || generation !== this.connectionGeneration) return;

      document.querySelectorAll<HTMLButtonElement>('.menu-trigger').forEach((button) => {
        // biome-ignore lint/complexity/useLiteralKeys: noPropertyAccessFromIndexSignature requires bracket notation
        if (button.dataset['permission'] === key) button.focus();
      });
    }

    this.scheduleCompact();
  }

  handleEscape(event: KeyboardEvent) {
    if (event.key !== 'Escape') return;

    event.preventDefault();

    if (this.permissionMenuKey) {
      void this.closePermissionMenu(true);
      return;
    }

    this.dismissDetails();
    if (
      this.peeking &&
      (this.busy || this.permissionAttempt?.status === 'replying' || this.permissionAttempt?.status === 'checking')
    )
      return;

    void this.setExpanded(false);
  }

  windowBlur() {
    this.compactFocused = false;
    this.detailsOpen = false;
    this.permissionMenuKey = '';
    this.scheduleCompact();
  }

  choose(id: string, reload = true) {
    if (this.selectedId === id) return;

    this.selectedId = id;
    this.viewVersion += 1;
    this.operationError = '';
    if (!this.drafts[id]) this.clearDraft(id);
    if (this.expanded && reload) this.requestRead();
  }

  requestRead(manual = false, refresh = false) {
    if (!this.mounted) return;

    clearTimeout(this.timer);
    this.timer = undefined;
    this.queued = true;
    this.manualQueued ||= manual;
    this.refreshQueued ||= manual || refresh;
    void this.read();
  }

  invalidate() {
    if (!this.mounted || this.timer !== undefined) return;

    this.timer = setTimeout(() => this.requestRead(), 200);
  }

  resetConnection(generation: number) {
    this.clearCompletion();
    this.seenCompletionSequence = null;
    this.connectionGeneration = generation;
    this.stateVersion += 1;
    this.viewVersion += 1;
    this.messageRequest += 1;
    this.resizeVersion += 1;
    this.resizeRequest = null;
    this.resizing = false;
    this.resizingTo = null;
    this.selectedId = '';
    this.messages = [];
    this.messageSession = '';
    this.drafts = {};
    this.permissionAttempt = null;
    this.compactPermissionKey = '';
    this.permissionMenuKey = '';
    this.operationError = '';
    this.queryError = '';
    this.busy = false;
    this.messagesLoading = false;
    this.messagesReading = false;
    this.messagesQueued = false;
    this.manualMessagesQueued = false;
    this.manualQueued = false;
    this.refreshQueued = false;
  }

  async read() {
    if (!this.mounted || this.reading) return;

    this.reading = true;

    while (this.mounted && this.queued) {
      this.queued = false;

      let manual = this.manualQueued;
      this.manualQueued = false;

      const refresh = this.refreshQueued;
      this.refreshQueued = false;

      let stateSeq = this.stateVersion;

      try {
        if (refresh) await this.config.refreshIsland();
        if (!this.mounted) break;

        const result = await this.config.getIslandState();
        if (!this.mounted) break;

        const generation = result.connectionGeneration;

        if (generation < this.connectionGeneration) continue;

        if (generation > this.connectionGeneration) {
          this.resetConnection(generation);
          stateSeq = this.stateVersion;
          manual = false;
        }

        if (stateSeq !== this.stateVersion) continue;
        this.snapshot = result;

        if (!result.enabled) {
          this.dismissDetails();
          if (this.resizingTo === 'peek') this.collapsed();
        }

        this.stateAvailable = true;
        this.syncPermission(result, manual);
        this.syncCompletion(result);
        this.config.applyPreferences(result.preferences);
        this.queryError = '';
        if (!this.sessions.some((entry) => entry.id === this.selectedId))
          this.choose(this.sessions[0]?.id ?? '', false);
        if (this.expanded && this.selectedId && result.enabled && result.connection === 'connected')
          void this.readMessages(manual);
      } catch (cause) {
        if (this.mounted && stateSeq === this.stateVersion) {
          this.clearCompletion();
          this.seenCompletionSequence = null;
          this.stateAvailable = false;
          this.queryError = readError(cause);
        }
      }
    }

    if (this.mounted) this.reading = false;
  }

  async readMessages(manual: boolean) {
    if (this.messagesReading) {
      this.messagesQueued = true;
      this.manualMessagesQueued ||= manual;
      return;
    }

    const request = ++this.messageRequest;
    const generation = this.connectionGeneration;
    const id = this.selectedId;
    const seq = this.viewVersion;
    const stateSeq = this.stateVersion;
    const current = () =>
      this.mounted &&
      this.expanded &&
      id === this.selectedId &&
      seq === this.viewVersion &&
      stateSeq === this.stateVersion &&
      generation === this.connectionGeneration &&
      this.snapshot?.enabled === true &&
      this.connection === 'connected';

    this.messagesReading = true;
    this.messagesLoading = true;

    try {
      const recent = await this.config.islandMessages(id, generation);
      if (!current()) return;

      this.messages = recent.filter(
        (message) => (message.role === 'user' || message.role === 'assistant') && typeof message.text === 'string',
      );
      this.messageSession = id;

      const submission = this.drafts[id];
      if (manual && submission?.uncertain) {
        if (this.messages.some((message) => message.role === 'user' && message.id === submission.id)) {
          this.clearDraft(id);
          this.operationError = '';
        } else submission.refreshed = true;
      }
    } catch (cause) {
      if (current()) this.queryError = readError(cause);
    } finally {
      if (this.mounted && request === this.messageRequest) {
        this.messagesReading = false;
        this.messagesLoading = false;
        const nextManual = this.manualMessagesQueued;
        const next = this.messagesQueued;
        this.messagesQueued = false;
        this.manualMessagesQueued = false;
        if (next && this.expanded && this.selectedId && this.snapshot?.enabled && this.connection === 'connected')
          void this.readMessages(nextManual);
      }
    }
  }

  setExpanded(next: boolean) {
    clearTimeout(this.entryTimer);
    this.entryTimer = undefined;
    clearTimeout(this.peekTimer);
    this.peekTimer = undefined;
    return this.setView(next ? 'expanded' : 'compact');
  }

  async setView(next: IslandView) {
    if (!this.mounted || !this.geometryKnown) return;
    if (next === 'peek' && this.snapshot?.enabled === false) return;
    if (!this.resizing && next === this.view && next === this.nativeView) return;
    if (next === 'peek' && (this.expanded || this.resizingTo === 'expanded')) return;
    if (this.resizingTo === next) return;

    const request = { view: next, version: ++this.resizeVersion, collapsed: false };
    this.resizeRequest = request;
    this.resizingTo = next;
    this.resizing = true;
    this.operationError = '';

    try {
      await this.config.setIslandView(next);
      if (!this.mounted || this.resizeRequest !== request || request.version !== this.resizeVersion) return;

      this.nativeView = next;
      this.view = next;
      if (next !== 'peek') this.dismissDetails();
      this.viewVersion += 1;
      if (next === 'expanded') this.requestRead();
    } catch (cause) {
      if (this.mounted && this.resizeRequest === request && request.version === this.resizeVersion)
        this.operationError = readError(cause);
    } finally {
      if (this.mounted && this.resizeRequest === request) {
        this.resizeRequest = null;
        this.resizing = false;
        this.resizingTo = null;
        if (this.peeking) this.scheduleCompact();
      }
    }
  }

  collapsed() {
    if (!this.mounted) return;

    // Compact's first native event acknowledges this request before final readback.
    if (this.resizeRequest?.view === 'compact' && !this.resizeRequest.collapsed) this.resizeRequest.collapsed = true;
    else {
      this.resizeVersion += 1;
      this.resizeRequest = null;
      this.resizing = false;
      this.resizingTo = null;
    }

    this.viewVersion += 1;
    this.nativeView = 'compact';
    this.view = 'compact';
    this.dismissDetails();
  }

  async act(action: () => Promise<void>, generation: number) {
    if (!this.mounted || generation !== this.connectionGeneration || !this.canWrite) return;

    const id = this.selectedId;
    this.busy = true;
    this.operationError = '';

    try {
      await action();
      if (!this.mounted || generation !== this.connectionGeneration) return;

      this.stateVersion += 1;
      this.requestRead();
    } catch (cause) {
      if (this.mounted && generation === this.connectionGeneration) {
        if (id === this.selectedId) this.operationError = readError(cause);
        this.requestRead();
      }
    } finally {
      if (this.mounted && generation === this.connectionGeneration) this.busy = false;
    }
  }

  editDraft(text: string) {
    if (!this.draft || this.busy || this.draft.uncertain) return;
    this.draft.text = text;
    this.draft.id = '';
  }

  clearDraft(id: string) {
    this.drafts[id] = { text: '', id: '', uncertain: false, conflict: false, refreshed: false };
  }

  discardAttempt() {
    if (!this.mounted || this.busy || !this.draft?.uncertain || !this.draft.refreshed) return;
    this.clearDraft(this.selectedId);
    this.operationError = '';
  }

  interrupt(id: string, generation: number) {
    return this.config.islandInterrupt(id, generation);
  }

  replyQuestion(sessionId: string, id: string, answer: IslandAnswer, generation: number) {
    return this.config.islandReplyQuestion(sessionId, id, answer, generation);
  }

  cancelQuestion(sessionId: string, id: string, generation: number) {
    return this.config.islandCancelQuestion(sessionId, id, generation);
  }

  async send(event: SubmitEvent) {
    event.preventDefault();
    if (!this.mounted || !this.canWrite || !this.draft?.text.trim() || (this.draft.uncertain && !this.draft.refreshed))
      return;

    const id = this.selectedId;
    const generation = this.connectionGeneration;
    const submission = this.drafts[id];

    if (!submission) return;
    if (!submission.id) submission.id = `msg_${crypto.randomUUID()}`;
    this.busy = true;
    this.operationError = '';

    try {
      await this.config.islandSend(id, submission.text, submission.id, generation);
      if (!this.mounted || generation !== this.connectionGeneration) return;

      this.clearDraft(id);
      this.stateVersion += 1;
      this.requestRead();
    } catch (cause) {
      if (!this.mounted || generation !== this.connectionGeneration) return;

      const message = readError(cause);
      const code = cause && typeof cause === 'object' && 'code' in cause ? cause.code : undefined;

      submission.conflict = code === 'conflict' || /\bHTTP 409\b/.test(message);
      submission.uncertain =
        submission.conflict ||
        !(code === 'validation_failed' || code === 'not_found' || /\bHTTP (400|401|403|404|422)\b/.test(message));
      submission.refreshed = false;
      if (id === this.selectedId) this.operationError = message;
      if (code === 'validation_failed' || code === 'conflict') this.requestRead();
    } finally {
      if (this.mounted && generation === this.connectionGeneration) this.busy = false;
    }
  }

  // $effect for peek→compact auto-schedule; call this inside the component's $effect
  scheduleCompactIfPeeking() {
    if (this.peeking && !this.keepPeek()) untrack(() => this.scheduleCompact());
  }

  teardown() {
    this.mounted = false;
    this.viewVersion += 1;
    this.stateVersion += 1;
    this.resizeVersion += 1;
    clearTimeout(this.timer);
    this.clearCompletion();
    this.dismissDetails();
  }
}
