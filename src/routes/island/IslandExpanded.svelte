<script lang="ts">
import { ChevronDown, ChevronUp, RefreshCw, Send, Square } from '@lucide/svelte';
import { getI18n } from '$src/i18n/context.js';
import type { IslandPermission } from '$src/types/island.js';
import type { IslandStore } from './island.svelte.js';
import QuestionForm from './QuestionForm.svelte';

interface Props {
  store: IslandStore;
}

const { store }: Props = $props();
const i18n = getI18n();

// Snapshots of loop-local values captured per render for keyed blocks
</script>

{#snippet approvalOptions(permission: IslandPermission, generation: number)}
  {#if permission.save?.length}
    {@const key = store.permissionKey(permission)}
    <section
      class="approval-options"
      aria-label={i18n.t('island.approvalOptions')}
      onpointerenter={() => store.togglePermissionMenu(permission, false)}
      onpointerleave={(event) => {
        if (!event.currentTarget.contains(document.activeElement)) {
          store.permissionMenuKey = '';
          store.scheduleCompact();
        }
      }}
    >
      <button
        type="button"
        class="menu-trigger"
        data-permission={key}
        disabled={!store.canReplyPermission(permission)}
        aria-label={i18n.t('island.approvalOptions')}
        aria-expanded={store.permissionMenuKey === key}
        aria-controls={`approval-options-${key}`}
        onclick={() => store.togglePermissionMenu(permission)}
      >
        <ChevronDown size={12} aria-hidden="true" />
      </button>
      {#if store.permissionMenuKey === key}
        <div id={`approval-options-${key}`} class="approval-dropdown">
          <button
            type="button"
            class="menu-close"
            aria-label={i18n.t('island.closeApprovalOptions')}
            onclick={() => store.closePermissionMenu(true)}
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
            disabled={!store.canReplyPermission(permission)}
            aria-describedby={`approval-scope-${key} approval-patterns-${key}`}
            onclick={() => store.replyPermission(permission, 'always', generation)}
          >
            {i18n.t('island.alwaysProject')}
          </button>
        </div>
      {/if}
    </section>
  {/if}
{/snippet}

<div id="island-session-window" class="expanded-shell">
  <header class="content-arrival flex h-11 shrink-0 items-center justify-between gap-3 px-5">
    <div class="flex min-w-0 items-center gap-2">
      <h1 class="m-0 truncate text-[13px] font-semibold">{i18n.t('island.title')}</h1>
      {#if store.pendingCount}
        <span class="pending-badge">{i18n.t('island.pendingCount', { count: store.pendingCount })}</span>
      {/if}
    </div>
    <div class="flex gap-1">
      <button
        type="button"
        class="icon-button"
        disabled={store.reading || store.busy}
        aria-label={i18n.t('island.refresh')}
        onclick={() => store.requestRead(true)}
      >
        <RefreshCw size={14} aria-hidden="true" />
      </button>
      <button
        type="button"
        class="icon-button"
        disabled={store.resizing}
        aria-label={i18n.t('island.collapse')}
        onclick={() => store.setExpanded(false)}
      >
        <ChevronUp size={16} aria-hidden="true" />
      </button>
    </div>
  </header>
  <div class="border-y border-[#262629] px-5 py-2 text-[11px] text-[#b6b6bd]" role="status">
    {i18n.t(`island.connection.${store.connection}`)}
    {#if store.snapshot?.error}
      <span class="ml-2 text-[#f0b3a9]">{store.snapshot.error}</span>
    {/if}
  </div>
  {#if store.queryError || store.operationError || store.listenerError || store.permissionAttempt?.error}
    <p class="mx-5 my-2 shrink-0 break-words text-xs text-[#f0b3a9]" role="alert">
      {store.queryError || store.operationError || store.listenerError || store.permissionAttempt?.error}
    </p>
  {/if}
  {#if store.permissionAttempt}
    <p class="mx-5 my-2 shrink-0 text-[11px] text-[#e3c787]" role="status">
      {i18n.t(store.permissionAttempt.status === 'replying' ? 'island.replying' : 'island.permissionReadback')}
    </p>
  {/if}
  <div class="island-content">
    <nav class="session-list content-arrival" aria-label={i18n.t('island.sessions')}>
      {#each store.sessions as session (session.id)}
        <button
          type="button"
          class="session"
          aria-current={session.id === store.selectedId ? 'true' : undefined}
          onclick={() => store.choose(session.id)}
        >
          <span class="block truncate text-[10px] text-[#b6b6bd]">{store.project(session)}</span>
          <span class="mt-1 block line-clamp-2 text-xs leading-4">{session.title || i18n.t('island.untitled')}</span>
          <span class:attention={store.pendingIds.has(session.id)} class="mt-1.5 block text-[10px] text-[#b6b6bd]"
            >{i18n.t(
              store.connection !== 'connected'
                ? 'island.session.unknown'
                : store.pendingIds.has(session.id)
                  ? 'island.pending'
                  : `island.session.${session.status}`,
            )}</span
          >
        </button>
      {:else}
        <p class="m-0 p-3 text-xs leading-5 text-[#b6b6bd]">{i18n.t('island.noSessions')}</p>
      {/each}
    </nav>
    <section class="flex min-h-0 min-w-0 flex-1 flex-col" aria-label={i18n.t('island.sessionDetails')}>
      {#if store.selected}
        <div class="flex shrink-0 items-center justify-between gap-2 border-b border-[#262629] px-4 py-2">
          {#key store.selectedId}
            <h2 class="content-arrival m-0 truncate text-xs font-medium">
              {store.selected.title || i18n.t('island.untitled')}
            </h2>
          {/key}
          {#if store.selected.status === 'running'}
            {@const generation = store.connectionGeneration}
            <button
              type="button"
              class="flex items-center gap-1 rounded-lg border border-[#35353a] px-2 py-1 text-[11px] disabled:opacity-40"
              disabled={!store.canWrite}
              onclick={() => {
                const id = store.selectedId;
                void store.act(() => store.interrupt(id, generation), generation);
              }}
            >
              <Square size={10} aria-hidden="true" />{i18n.t('island.stop')}
            </button>
          {/if}
        </div>
        {#key `${store.connectionGeneration}/${store.selectedId}`}
          {@const generation = store.connectionGeneration}
          <section
            class="conversation content-arrival"
            aria-label={i18n.t('island.recentMessages')}
            aria-busy={store.messagesLoading}
          >
            {#each store.permissions as permission (`${permission.sessionId}/${permission.id}`)}
              <article class="request-card">
                <h3 class="m-0 text-[11px] font-semibold text-[#e3c787]">{i18n.t('island.permission')}</h3>
                <p class="my-2 whitespace-pre-wrap break-words text-xs font-medium">{permission.action}</p>
                {#if permission.message}
                  <p class="my-2 whitespace-pre-wrap break-words text-xs leading-5 text-[#c6c6cc]">
                    {permission.message}
                  </p>
                {/if}
                {#if permission.resources.length}
                  <ul class="my-2 list-none space-y-1 p-0 text-[11px] text-[#b6b6bd]">
                    {#each permission.resources as resource}
                      <li class="whitespace-pre-wrap break-all font-mono">{resource}</li>
                    {/each}
                  </ul>
                {/if}
                <div class="expanded-permission-controls mt-3 flex gap-2">
                  <div class="approval-split" class:has-options={!!permission.save?.length}>
                    <button
                      type="button"
                      class="allow-button"
                      disabled={!store.canReplyPermission(permission)}
                      onclick={() => store.replyPermission(permission, 'once', generation)}
                    >
                      {i18n.t('island.allowOnce')}
                    </button>
                    {@render approvalOptions(permission, generation)}
                  </div>
                  <button
                    type="button"
                    class="rounded-lg border border-[#35353a] px-3 py-1.5 text-xs disabled:opacity-40"
                    disabled={!store.canReplyPermission(permission)}
                    onclick={() => store.replyPermission(permission, 'reject', generation)}
                  >
                    {i18n.t('island.reject')}
                  </button>
                </div>
              </article>
            {/each}
            {#each store.questions as question (`${question.sessionId}/${question.id}`)}
              <article class="request-card">
                <QuestionForm
                  {question}
                  busy={!store.canWrite}
                  onanswer={(answer) =>
                    store.act(
                      () => store.replyQuestion(question.sessionId, question.id, answer, generation),
                      generation,
                    )}
                  onskip={() =>
                    store.act(
                      () => store.cancelQuestion(question.sessionId, question.id, generation),
                      generation,
                    )}
                />
              </article>
            {/each}
            {#if store.messagesLoading && store.messageSession !== store.selectedId}
              <p class="text-xs text-[#b6b6bd]">{i18n.t('common.loading')}</p>
            {/if}
            {#if store.messageSession === store.selectedId}
              {#each store.messages as message (message.id)}
                <article class="mb-4">
                  <h3 class="mb-1.5 text-[10px] font-medium text-[#b6b6bd]">
                    {i18n.t(`island.role.${message.role}`)}
                  </h3>
                  <p class="m-0 whitespace-pre-wrap break-words text-xs leading-[1.65] [overflow-wrap:anywhere]">
                    {message.text}
                  </p>
                  {#if message.truncated}
                    <p class="mt-1 text-[10px] text-[#b6b6bd]">{i18n.t('island.truncated')}</p>
                  {/if}
                </article>
              {:else}
                <p class="text-xs text-[#b6b6bd]">{i18n.t('island.noMessages')}</p>
              {/each}
            {/if}
          </section>
        {/key}
        <form onsubmit={(e) => store.send(e)} class="shrink-0 border-t border-[#262629] px-4 py-3">
          {#if store.draft?.uncertain}
            <p class="mt-0 mb-2 text-[11px] leading-4 text-[#e3c787]" role="status">
              {i18n.t(store.draft.conflict ? 'island.sendConflict' : 'island.sendUncertain')}
            </p>
            {#if store.draft.refreshed}
              <p class="mt-0 mb-2 text-[11px] leading-4 text-[#b6b6bd]">{i18n.t('island.attemptNotFound')}</p>
            {/if}
          {/if}
          <label for="island-message" class="sr-only">{i18n.t('island.message')}</label>
          <textarea
            id="island-message"
            rows="2"
            class="block max-h-24 min-h-14 w-full resize-none rounded-xl border border-[#35353a] bg-[#151518] px-3 py-2 text-xs leading-5 placeholder:text-[#94949d] disabled:opacity-60"
            placeholder={i18n.t('island.messagePlaceholder')}
            value={store.draft?.text ?? ''}
            disabled={store.busy || store.draft?.uncertain}
            oninput={(event) => store.editDraft(event.currentTarget.value)}
          ></textarea>
          <div class="mt-2 flex items-center justify-between gap-2">
            {#if store.draft?.uncertain && store.draft.refreshed}
              <button
                type="button"
                disabled={store.busy}
                onclick={() => store.discardAttempt()}
                class="rounded-lg border border-[#35353a] px-2 py-1.5 text-[11px] disabled:opacity-40"
              >
                {i18n.t('island.discardAttempt')}
              </button>
            {:else}
              <span class="text-[10px] text-[#b6b6bd]">{i18n.t('island.plainText')}</span>
            {/if}
            <button
              type="submit"
              class="flex items-center gap-1.5 rounded-lg bg-[#e9e9ed] px-3 py-1.5 text-xs font-semibold text-black disabled:opacity-40"
              disabled={!store.canWrite || !store.draft?.text.trim() || (store.draft.uncertain && !store.draft.refreshed)}
            >
              <Send size={12} aria-hidden="true" />{i18n.t(store.draft?.uncertain ? 'island.retrySend' : 'island.send')}
            </button>
          </div>
        </form>
      {:else}
        <p class="m-0 p-5 text-xs leading-5 text-[#b6b6bd]">{i18n.t('island.selectSession')}</p>
      {/if}
    </section>
  </div>
  <footer class="shrink-0 border-t border-[#262629] px-5 py-2 text-[10px] text-[#b6b6bd]">
    {i18n.t('island.closeHint')}
  </footer>
</div>
