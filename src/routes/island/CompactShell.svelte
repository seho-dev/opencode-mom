<script lang="ts">
import {
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  ChevronUp,
  CircleQuestionMark,
  RefreshCw,
  ShieldCheck,
} from '@lucide/svelte';
import { getI18n } from '$src/i18n/context.js';
import type { IslandPermission } from '$src/types/island.js';
import type { IslandStore } from './island.svelte.js';

interface Props {
  store: IslandStore;
}

const { store: s }: Props = $props();
const i18n = getI18n();

// --- compact-only derived (not needed outside the compact shell) ---
const compactPermissions = $derived(s.snapshot?.permissions ?? []);
const compactPermission = $derived(
  compactPermissions.find((entry) => s.permissionKey(entry) === s.compactPermissionKey) ?? compactPermissions[0],
);
const compactIndex = $derived(
  compactPermissions.findIndex((entry) => s.samePermission(entry, compactPermission ?? null)),
);
const compactSession = $derived(s.snapshot?.sessions.find((entry) => entry.id === compactPermission?.sessionId));
const compactError = $derived(
  s.permissionAttempt?.error || s.operationError || s.queryError || s.listenerError || s.snapshot?.error,
);
const compactSessionCount = $derived(s.snapshot?.sessions.length ?? 0);
const compactContextSession = $derived(
  s.compactConnected && s.stateAvailable
    ? s.sessions
        .filter((session) => !session.parentId)
        .sort((a, b) => Number(b.status === 'running') - Number(a.status === 'running') || b.updatedAt - a.updatedAt)[0]
    : undefined,
);

// --- compact-only label functions ---
function compactStatusLabel() {
  return s.runningCount === null
    ? i18n.t(`island.connection.${s.connection}`)
    : i18n.t('island.runningCount', { count: s.runningCount });
}

function compactSummary() {
  return s.runningCount === null
    ? i18n.t(
        s.connection === 'error'
          ? 'island.compact.unavailable'
          : s.connection === 'connecting'
            ? 'island.compact.connecting'
            : `island.connection.${s.connection}`,
      )
    : s.runningCount === 0
      ? i18n.t('island.session.idle')
      : i18n.t('island.compact.runningCount', {
          count: s.runningCount > 99 ? '99+' : s.runningCount,
        });
}

function compactStateLabel() {
  return i18n.t(
    s.compactConnected
      ? (s.runningCount ?? 0) > 0
        ? 'island.session.running'
        : 'island.session.idle'
      : s.connection === 'error'
        ? 'island.compact.offline'
        : s.connection === 'disabled'
          ? 'island.compact.off'
          : 'island.compact.connecting',
  );
}

function compactContextLabel() {
  return compactContextSession
    ? `${s.project(compactContextSession)} · ${compactContextSession.title || i18n.t('island.untitled')}`
    : i18n.t(
        s.compactConnected && s.stateAvailable ? 'island.compact.noMainSessions' : 'island.compact.contextUnavailable',
      );
}

function compactCountsLabel() {
  return s.compactConnected
    ? i18n.t('island.compact.snapshotCounts', {
        sessions: compactSessionCount,
        permissions: s.snapshot?.permissions.length ?? 0,
        questions: s.snapshot?.questions.length ?? 0,
      })
    : i18n.t('island.compact.countsUnavailable');
}

function cyclePermission(direction: number) {
  if (s.busy || s.permissionAttempt || !s.compactAttention || compactIndex < 0) return;
  const index = (compactIndex + direction + compactPermissions.length) % compactPermissions.length;
  const permission = compactPermissions[index];
  if (!permission) return;
  s.compactPermissionKey = s.permissionKey(permission);
  s.permissionMenuKey = '';
}
</script>

{#snippet approvalOptions(permission: IslandPermission, generation: number)}
  {#if permission.save?.length}
    {@const key = s.permissionKey(permission)}
    <section
      class="approval-options"
      aria-label={i18n.t('island.approvalOptions')}
      onpointerenter={() => s.togglePermissionMenu(permission, false)}
      onpointerleave={(event) => { if (!event.currentTarget.contains(document.activeElement)) { s.permissionMenuKey = ''; s.scheduleCompact(); } }}
    >
      <button
        type="button"
        class="menu-trigger"
        data-permission={key}
        disabled={!s.canReplyPermission(permission)}
        aria-label={i18n.t('island.approvalOptions')}
        aria-expanded={s.permissionMenuKey === key}
        aria-controls={`approval-options-${key}`}
        onclick={() => s.togglePermissionMenu(permission)}
      >
        <ChevronDown size={12} aria-hidden="true" />
      </button>
      {#if s.permissionMenuKey === key}
        <div id={`approval-options-${key}`} class="approval-dropdown">
          <button
            type="button"
            class="menu-close"
            aria-label={i18n.t('island.closeApprovalOptions')}
            onclick={() => s.closePermissionMenu(true)}
          >
            <ChevronUp size={12} aria-hidden="true" />
          </button>
          <section id={`approval-scope-${key}`} class="approval-scope" aria-label={i18n.t('island.alwaysProjectHint')}>
            <p>{i18n.t('island.rememberRules', { action: permission.action })}</p>
            <textarea
              class="save-patterns"
              readonly
              rows="1"
              aria-label={i18n.t('island.rememberRules', { action: permission.action })}
              value={permission.save.join(' · ')}
            ></textarea>
            <span id={`approval-patterns-${key}`} class="sr-only">{permission.save.join(' · ')}</span>
            <p>{i18n.t('island.matchingRequestsHint')}</p>
          </section>
          <button
            type="button"
            class="always-button"
            disabled={!s.canReplyPermission(permission)}
            aria-describedby={`approval-scope-${key} approval-patterns-${key}`}
            onclick={() => s.replyPermission(permission, 'always', generation)}
          >
            {i18n.t('island.alwaysProject')}
          </button>
        </div>
      {/if}
    </section>
  {/if}
{/snippet}

<section class="compact-shell" aria-label={i18n.t('island.title')} data-details-visible={s.peeking}>
  <header class="compact-header">
    <button
      type="button"
      class="compact compact-left"
      aria-label={i18n.t('island.peek')}
      aria-expanded={s.peeking}
      aria-controls={s.hasCompactAttention ? 'compact-permission-details' : 'compact-quick-area'}
      aria-describedby={!s.peeking ? `compact-status-hint compact-counts-hint${!s.hasNotch ? ' compact-context-hint' : ''}${s.compactConnected && s.pendingCount ? ' compact-pending-hint' : ''}` : undefined}
      aria-busy={s.resizing}
      onclick={() => s.revealDetails(true)}
    >
      {#if s.peeking}
        <span class="peek-status content-arrival">{compactStatusLabel()}</span>
      {:else if s.hasNotch}
        <span class="compact-wing-state content-arrival" aria-hidden="true">
          <span class="wing-label">{compactStateLabel()}</span>
          <span class="wing-count"
            >{s.compactConnected ? (s.runningCount ?? 0) > 99 ? '99+' : s.runningCount : '—'}</span
          >
        </span>
      {:else}
        <span class="compact-summary content-arrival" class:unavailable={!s.compactConnected} aria-hidden="true">
          <span class="compact-session-title">
            {compactContextSession?.title || (compactContextSession ? i18n.t('island.untitled') : compactContextLabel())}
          </span>
          <span class="compact-project">
            {compactContextSession ? s.project(compactContextSession) : s.compactConnected ? i18n.t('island.connection.connected') : compactSummary()}
          </span>
        </span>
      {/if}
    </button>
    {#if s.notchedCompact}
      <div class="notch-gap" aria-hidden="true"></div>
    {/if}
    <div class="compact-lane">
      <button
        type="button"
        class="compact compact-status-control"
        aria-busy={s.resizing}
        title={s.view === 'compact' ? s.operationError || compactStatusLabel() : compactError || (s.snapshot?.questions.length ? i18n.t('island.openQuestions') : compactStatusLabel())}
        aria-expanded={s.peeking}
        aria-controls={s.hasCompactAttention ? 'compact-permission-details' : 'compact-quick-area'}
        aria-label={i18n.t('island.statusControl')}
        aria-describedby={`compact-status-hint${!s.peeking ? ` compact-counts-hint${!s.hasNotch ? ' compact-context-hint' : ''}` : ''}${s.compactConnected && s.pendingCount ? ' compact-pending-hint' : ''}${s.snapshot?.questions.length ? ' compact-questions-hint' : ''}`}
        onclick={() => s.revealDetails(true)}
      >
        <span class="compact-status">
          <span class="compact-activity-row" aria-hidden="true">
            {#if !s.hasNotch && !s.peeking}
              <span class="compact-run-label">{compactSummary()}</span>
            {/if}
            <span
              class="activity"
              class:running={s.running}
              class:pending={s.compactConnected && s.pendingCount > 0}
              data-running={s.running}
              ><i></i><i></i><i></i><i></i></span
            >
            {#if s.notchedCompact}
              <span class="wing-pending-count" class:attention={s.compactConnected && s.pendingCount > 0}
                >{s.compactConnected ? s.pendingCount > 99 ? '99+' : s.pendingCount : '—'}</span
              >
            {/if}
          </span>
          {#if !s.hasNotch && !s.peeking}
            <span class="compact-metrics" aria-hidden="true">
              {#if s.compactConnected && s.snapshot?.permissions.length}
                <span class="compact-metric compact-permission-total">
                  <ShieldCheck size={10} aria-hidden="true" />
                  <span>{s.snapshot.permissions.length > 99 ? '99+' : s.snapshot.permissions.length}</span>
                </span>
              {/if}
              {#if s.compactConnected && s.snapshot?.questions.length}
                <span class="compact-metric compact-question-total">
                  <CircleQuestionMark size={10} aria-hidden="true" />
                  <span>{s.snapshot.questions.length > 99 ? '99+' : s.snapshot.questions.length}</span>
                </span>
              {/if}
              <span class="compact-metric compact-session-total">
                <span
                  >{i18n.t('island.compact.sessionCount', { count: s.compactConnected ? compactSessionCount > 99 ? '99+' : compactSessionCount : '—' })}</span
                >
              </span>
            </span>
          {/if}
          {#if s.notchedCompact}
            <span class="wing-label" aria-hidden="true">{i18n.t('island.compact.pendingLabel')}</span>
          {/if}
          <span id="compact-status-hint" class="sr-only">{compactStatusLabel()}</span>
          <span id="compact-counts-hint" class="sr-only">{compactCountsLabel()}</span>
          {#if !s.hasNotch && !s.peeking}
            <span id="compact-context-hint" class="sr-only">{compactContextLabel()}</span>
          {/if}
          {#if s.compactConnected && s.pendingCount}
            <span id="compact-pending-hint" class="sr-only"
              >{i18n.t('island.pendingCount', { count: s.pendingCount })}</span
            >
          {/if}
        </span>
      </button>
      {#if s.peeking}
        <button
          type="button"
          class="icon-button session-disclosure"
          disabled={s.resizing}
          aria-label={i18n.t('island.expand')}
          aria-expanded="false"
          aria-controls="island-session-window"
          onclick={() => s.setExpanded(true)}
        >
          <ChevronDown size={16} aria-hidden="true" />
        </button>
      {/if}
      {#if s.snapshot?.questions.length}
        <span id="compact-questions-hint" class="sr-only">{i18n.t('island.openQuestions')}</span>
      {/if}
    </div>
  </header>
  {#if s.compactAttention && compactPermission}
    {#key `${s.connectionGeneration}/${compactPermission.sessionId}/${compactPermission.id}`}
      {@const generation = s.connectionGeneration}
      {@const permission = compactPermission}
      <section
        id="compact-permission-details"
        class="compact-permission content-arrival"
        aria-label={i18n.t('island.permission')}
        aria-busy={s.busy || s.permissionAttempt?.status === 'checking'}
      >
        <div class="permission-context">
          <ShieldCheck size={12} aria-hidden="true" />
          {#if compactError}
            <span class="permission-error" role="alert" title={compactError}>{compactError}</span>
          {:else if s.permissionAttempt}
            <span role="status"
              >{i18n.t(s.permissionAttempt.status === 'replying' ? 'island.replying' : 'island.permissionReadback')}</span
            >
          {:else}
            <span
              class="permission-origin"
              title={compactSession ? `${compactSession.directory} · ${compactSession.title}` : compactPermission.sessionId}
            >
              {compactSession ? s.project(compactSession) : compactPermission.sessionId}
              <span class="origin-divider">/</span>
              {compactSession?.title || i18n.t('island.untitled')}
            </span>
          {/if}
        </div>
        <div
          class="permission-preview"
          title={[compactPermission.action, compactPermission.message, ...compactPermission.resources].filter(Boolean).join('\n')}
        >
          <span class="permission-action">{compactPermission.action}</span>
          <span class="permission-resource"
            >{compactPermission.resources.join(' · ') || compactPermission.message || i18n.t('island.permission')}</span
          >
        </div>
        <div class="permission-controls">
          <div class="permission-queue">
            {#if compactPermissions.length > 1}
              <button
                type="button"
                class="queue-button"
                disabled={s.busy || !!s.permissionAttempt}
                aria-label={i18n.t('island.previousRequest')}
                onclick={() => cyclePermission(-1)}
              >
                <ChevronLeft size={13} aria-hidden="true" />
              </button>
              <span
                ><span class="sr-only"
                  >{i18n.t('island.requestPosition', { current: compactIndex + 1, total: compactPermissions.length })}</span
                ><span aria-hidden="true"
                  >{compactIndex + 1}<span class="queue-divider">/</span>
                  {Math.min(compactPermissions.length, 99)}{compactPermissions.length > 99 ? '+' : ''}</span
                ></span
              >
              <button
                type="button"
                class="queue-button"
                disabled={s.busy || !!s.permissionAttempt}
                aria-label={i18n.t('island.nextRequest')}
                onclick={() => cyclePermission(1)}
              >
                <ChevronRight size={13} aria-hidden="true" />
              </button>
            {:else}
              <span>{i18n.t('island.permission')}</span>
            {/if}
          </div>
          <div class="permission-decisions">
            <button
              type="button"
              class="reject-button"
              disabled={!s.canReplyPermission(permission)}
              onclick={() => s.replyPermission(permission, 'reject', generation)}
            >
              {i18n.t('island.reject')}
            </button>
            <div class="approval-split" class:has-options={!!permission.save?.length}>
              <button
                type="button"
                class="allow-button"
                disabled={!s.canReplyPermission(permission)}
                onclick={() => s.replyPermission(permission, 'once', generation)}
              >
                {i18n.t('island.allowOnce')}
              </button>
              {@render approvalOptions(permission, generation)}
            </div>
          </div>
          <button
            type="button"
            class="icon-button quick-refresh"
            disabled={s.reading || s.busy}
            aria-label={i18n.t('island.refresh')}
            title={compactError || i18n.t('island.refresh')}
            onclick={() => s.requestRead(true)}
          >
            <RefreshCw size={13} aria-hidden="true" />
          </button>
        </div>
      </section>
    {/key}
  {:else if s.peeking}
    <section id="compact-quick-area" class="quick-area content-arrival" aria-label={i18n.t('island.quickArea')}>
      <div class="quick-summary">
        <span>{i18n.t('island.quickArea')}</span>
        <span role="status">{compactStatusLabel()}</span>
      </div>
      <p class:error={!!compactError} title={compactError || s.selected?.directory}>
        {compactError || (s.snapshot?.questions.length ? i18n.t('island.openQuestions') : s.selected?.title || i18n.t('island.noSessions'))}
      </p>
      <button
        type="button"
        class="icon-button quick-refresh"
        disabled={s.reading || s.busy}
        aria-label={i18n.t('island.refresh')}
        title={compactError || i18n.t('island.refresh')}
        onclick={() => s.requestRead(true)}
      >
        <RefreshCw size={13} aria-hidden="true" />
      </button>
    </section>
  {/if}
</section>
