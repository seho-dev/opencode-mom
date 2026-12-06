import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { fireEvent, screen, waitFor } from '@testing-library/svelte';
import { tick } from 'svelte';
import { expect, test, vi } from 'vitest';
import type { IslandMessage, IslandState } from '$src/types/island.js';
import { createHarness, required, state } from './harness.svelte.js';

// ?raw CSS imports are empty under Vitest; read the production stylesheet directly.
const islandCss = () => readFileSync(resolve(process.cwd(), 'src/routes/island/island.css'), 'utf8');

const native = vi.hoisted(() => ({
  isTauri: vi.fn(() => true),
  listen: vi.fn(),
  handlers: new Map<string, () => void>(),
  unlisten: vi.fn(),
}));

vi.mock('@tauri-apps/api/core', () => ({ isTauri: native.isTauri }));
vi.mock('@tauri-apps/api/event', () => ({ listen: native.listen }));

const { mount, peek, expand } = createHarness(native);

test.each([
  ['en', 'Running work', 'active-project', '1 running', 'Sessions 4', '1 running', '1 pending'],
  ['zh', 'Running work', 'active-project', '1 运行中', '4 会话', '1 个运行中', '1 项待处理'],
])(
  'no-notch compact fits factual bilingual status without sensitive details (%s)',
  async (locale, expectedTitle, expectedProject, runLabel, sessionTotal, fullStatus, fullPending) => {
    const active = document.activeElement;
    const view = mount({ preferences: { theme: 'dark', locale } }, { ...state(), notchWidth: 0, topInset: 0 });
    await waitFor(() =>
      expect(view.container.querySelector('.compact-session-title')?.textContent?.trim()).toBe(expectedTitle),
    );
    const main = view.container.querySelector('main') as HTMLElement;

    expect(main.dataset['view']).toBe('compact');
    expect(main.style.getPropertyValue('--compact-width')).toBe('320px');
    expect(main.style.getPropertyValue('--compact-height')).toBe('48px');
    expect(main.querySelector('.compact-project')?.textContent?.trim()).toBe(expectedProject);
    expect(main.querySelector('.compact-run-label')?.textContent?.trim()).toBe(runLabel);
    expect(main.querySelector('.compact-session-total')?.textContent?.trim()).toBe(sessionTotal);
    expect(main.querySelector('.compact-permission-total')?.textContent?.trim()).toBe('1');
    expect(main.querySelector('#compact-status-hint')?.textContent).toBe(fullStatus);
    expect(main.querySelector('#compact-pending-hint')?.textContent).toBe(fullPending);
    expect(main.querySelector('.compact-summary')?.getAttribute('aria-hidden')).toBe('true');
    expect(main.querySelectorAll('.activity')).toHaveLength(1);
    expect(main.querySelectorAll('.activity i')).toHaveLength(4);
    expect(main.querySelectorAll('.quick-area, .compact-permission, .session-disclosure')).toHaveLength(0);
    expect(main.textContent).not.toMatch(/MOM|git status|repository/);
    expect(document.activeElement).toBe(active);
    expect(view.config.setIslandView).not.toHaveBeenCalled();
    expect(view.config.islandMessages).not.toHaveBeenCalled();
  },
);
test.each([
  ['en', '99+ running', 'Sessions 99+', '99+', '105 running', '105 pending'],
  ['zh', '99+ 运行中', '99+ 会话', '99+', '105 个运行中', '105 项待处理'],
])(
  'no-notch large counts cap only visible text and retain exact accessible counts (%s)',
  async (locale, runLabel, sessionTotal, permissionTotal, fullStatus, fullPending) => {
    const initial = state();

    initial.notchWidth = 0;
    initial.topInset = 0;
    initial.sessions = Array.from({ length: 105 }, (_, index) => ({
      ...required(initial.sessions[1]),
      id: `run_${index}`,
    }));
    initial.permissions = Array.from({ length: 105 }, (_, index) => ({
      ...required(initial.permissions[0]),
      id: `perm_${index}`,
    }));

    const view = mount({ preferences: { theme: 'dark', locale } }, initial);
    await waitFor(() => expect(view.container.querySelector('.compact-run-label')?.textContent?.trim()).toBe(runLabel));
    expect(view.container.querySelector('.compact-session-total')?.textContent?.trim()).toBe(sessionTotal);
    expect(view.container.querySelector('.compact-permission-total')?.textContent?.trim()).toBe(permissionTotal);
    expect(view.container.querySelector('#compact-status-hint')?.textContent).toBe(fullStatus);
    expect(view.container.querySelector('#compact-pending-hint')?.textContent).toBe(fullPending);
    expect(view.container.querySelectorAll('.activity')).toHaveLength(1);
    expect(view.config.setIslandView).not.toHaveBeenCalled();
    expect(view.config.islandMessages).not.toHaveBeenCalled();
  },
);
test.each([
  ['en', 'Idle', 'Connecting', 'Unavailable', 'Disabled'],
  ['zh', '空闲', '连接中', '不可用', '已关闭'],
])(
  'no-notch idle and unavailable states never imply running or expose raw errors (%s)',
  async (locale, idle, connecting, unavailable, disabled) => {
    const initial = { ...state(), notchWidth: 0, topInset: 0 };
    const view = mount({ preferences: { theme: 'dark', locale } }, initial);

    await waitFor(() => expect(view.container.querySelector('.activity')?.getAttribute('data-running')).toBe('true'));
    const runLabel = () => view.container.querySelector('.compact-run-label')?.textContent?.trim();
    for (const [next, label] of [
      [{ ...initial, sessions: initial.sessions.map((session) => ({ ...session, status: 'idle' as const })) }, idle],
      [{ ...initial, connection: 'connecting' as const }, connecting],
      [{ ...initial, connection: 'error' as const, error: 'Private /code/project diagnostic' }, unavailable],
      [{ ...initial, enabled: false }, disabled],
    ] as const) {
      view.setState(next);
      native.handlers.get('island:changed')?.();
      await waitFor(() => expect(runLabel()).toBe(label));
      expect(view.container.querySelector('.activity')?.getAttribute('data-running')).toBe('false');
      expect(view.container.querySelector('main')?.textContent).not.toContain('Private');
      expect(view.container.querySelector('.compact-status-control')?.getAttribute('title')).not.toContain('/code');
    }

    view.setState(initial);
    native.handlers.get('island:changed')?.();
    await waitFor(() => expect(view.container.querySelector('.activity')?.getAttribute('data-running')).toBe('true'));
    view.config.getIslandState.mockRejectedValueOnce(new Error('Private /code/read failure'));
    native.handlers.get('island:changed')?.();
    await waitFor(() => expect(view.config.getIslandState).toHaveBeenCalledTimes(7));
    await tick();
    expect(runLabel()).toBe(unavailable);
    expect(view.container.querySelector('.compact-session-title')?.textContent?.trim()).toBe(
      locale === 'en' ? 'Project / session unavailable' : '项目 / 会话不可用',
    );
    expect(view.container.querySelector('.activity')?.getAttribute('data-running')).toBe('false');
    expect(view.container.querySelector('.compact-session-total')?.textContent?.trim()).toBe(
      locale === 'en' ? 'Sessions —' : '— 会话',
    );
    expect(view.config.setIslandView).not.toHaveBeenCalled();
    expect(view.config.islandMessages).not.toHaveBeenCalled();
    expect(view.config.islandReplyPermission).not.toHaveBeenCalled();
  },
);
test.each(['dom', 'native'] as const)(
  'no-notch %s hover preserves the three-form lifecycle without automatic focus or chat',
  async (source) => {
    const view = mount({}, { ...state(), notchWidth: 0, topInset: 0 });

    await screen.findByText('1 pending');

    const main = screen.getByRole('main', { name: 'Sessions' });
    const active = document.activeElement;

    vi.useFakeTimers();

    try {
      if (source === 'dom') await fireEvent.pointerEnter(main);
      else native.handlers.get('island:pointer-enter')?.();

      await vi.advanceTimersByTimeAsync(99);
      expect(view.config.setIslandView).not.toHaveBeenCalled();
      await vi.advanceTimersByTimeAsync(1);
      await tick();
      expect(main.dataset['view']).toBe('peek');
      expect(main.style.getPropertyValue('--compact-width')).toBe('400px');
      await vi.advanceTimersByTimeAsync(500);
      expect(view.config.setIslandView).toHaveBeenCalledExactlyOnceWith('peek');
      expect(document.activeElement).toBe(active);
      expect(view.config.getIslandState).toHaveBeenCalledOnce();
      expect(view.config.islandMessages).not.toHaveBeenCalled();

      if (source === 'dom') await fireEvent.pointerLeave(main);
      else native.handlers.get('island:pointer-leave')?.();

      await vi.advanceTimersByTimeAsync(180);
      await tick();
      expect(main.dataset['view']).toBe('compact');
      await fireEvent.click(screen.getByRole('button', { name: 'Show quick area' }));
      await tick();

      const disclosure = screen.getByRole('button', { name: 'Expand sessions' });

      await fireEvent.pointerEnter(disclosure);
      await vi.advanceTimersByTimeAsync(150);
      expect(view.config.islandMessages).not.toHaveBeenCalled();
      await fireEvent.click(disclosure);
      await tick();
      expect(main.dataset['view']).toBe('expanded');
      expect(view.config.islandMessages).toHaveBeenCalledExactlyOnceWith('pending', 0);
      native.handlers.get('island:collapsed')?.();
      await tick();
      expect(main.dataset['view']).toBe('compact');
      expect(view.config.setIslandView.mock.calls).toEqual([['peek'], ['compact'], ['peek'], ['expanded']]);
      expect(view.config.islandReplyPermission).not.toHaveBeenCalled();
      expect(view.config.islandSend).not.toHaveBeenCalled();
    } finally {
      view.unmount();
      vi.useRealTimers();
    }
  },
);
test.each(['click', 'touch', 'Enter', ' '] as const)(
  'no-notch %s activation opens only Peek, never sessions directly',
  async (activation) => {
    const view = mount({}, { ...state(), notchWidth: 0, topInset: 0 });

    await screen.findByText('1 pending');

    const status = screen.getByRole('button', { name: 'Session status · Show quick area' });

    if (activation === 'touch') await fireEvent.pointerUp(screen.getByRole('main'), { pointerType: 'touch' });
    else {
      if (activation !== 'click') {
        status.focus();
        await fireEvent.keyDown(status, { key: activation });
        await fireEvent.keyUp(status, { key: activation });
      }

      await fireEvent.click(status, { detail: activation === 'click' ? 1 : 0 });
    }

    await screen.findByRole('button', { name: 'Expand sessions' });
    expect(view.config.setIslandView).toHaveBeenCalledExactlyOnceWith('peek');
    expect(view.config.islandMessages).not.toHaveBeenCalled();
    expect(view.config.islandReplyPermission).not.toHaveBeenCalled();
  },
);
test.each(['compact', 'peek', 'expanded'] as const)(
  'current screen notch geometry changes density, never the %s view or resize IPC',
  async (mode) => {
    const initial = { ...state(), notchWidth: 0, topInset: 0 };
    const view = mount({}, initial);

    await screen.findByText('1 pending');

    if (mode === 'peek') await peek();
    else if (mode === 'expanded') await expand();

    const calls = view.config.setIslandView.mock.calls.length;
    const main = screen.getByRole('main', { name: 'Sessions' });

    for (const [notchWidth, topInset] of [
      [180, 32],
      [0, 0],
      [0, 38],
      [180, 0],
    ] as const) {
      const reads = view.config.getIslandState.mock.calls.length;
      const messagesRead = view.config.islandMessages.mock.calls.length;

      view.setState({ ...initial, notchWidth, topInset });
      native.handlers.get('island:changed')?.();
      await waitFor(() => expect(view.config.getIslandState).toHaveBeenCalledTimes(reads + 1));
      await tick();
      expect(main.dataset['view']).toBe(mode);
      expect(main.classList.contains('notched-compact')).toBe(mode === 'compact' && notchWidth > 0 && topInset > 0);
      expect(!!main.querySelector('.compact-summary')).toBe(mode === 'compact' && !(notchWidth > 0 && topInset > 0));
      expect(view.config.setIslandView).toHaveBeenCalledTimes(calls);
      if (mode !== 'expanded') expect(view.config.islandMessages).toHaveBeenCalledTimes(messagesRead);
      expect(view.config.islandReplyPermission).not.toHaveBeenCalled();
    }

    native.handlers.get('island:collapsed')?.();
    await tick();
    expect(main.dataset['view']).toBe('compact');
    expect(view.config.setIslandView).toHaveBeenCalledTimes(calls);
  },
);
test.each(['pending', 'failed', 'invalid'] as const)(
  'unknown %s geometry stays hidden and safe until known, without auto-Peek',
  async (kind) => {
    let finish!: (value: IslandState) => void;
    const getIslandState =
      kind === 'pending'
        ? vi.fn().mockImplementationOnce(
            () =>
              new Promise<IslandState>((resolve) => {
                finish = resolve;
              }),
          )
        : kind === 'failed'
          ? vi.fn().mockRejectedValueOnce(new Error('Snapshot unavailable'))
          : vi.fn().mockResolvedValueOnce({ ...state(), notchWidth: Number.NaN, topInset: -1 });
    const view = mount({ getIslandState });

    await waitFor(() => expect(getIslandState).toHaveBeenCalledOnce());

    const main = screen.getByRole('main', { name: 'Sessions' });

    await tick();
    expect(main.classList.contains('geometry-pending')).toBe(true);
    expect(main.style.getPropertyValue('--top-inset')).toBe('0px');
    expect(main.style.getPropertyValue('--notch-width')).toBe('0px');
    native.handlers.get('island:pointer-enter')?.();
    await fireEvent.pointerMove(main);
    await new Promise((resolve) => setTimeout(resolve, 130));
    expect(view.config.setIslandView).not.toHaveBeenCalled();

    const known = { ...state(), notchWidth: 0, topInset: 0 };

    if (kind === 'pending') finish(known);
    else {
      getIslandState.mockResolvedValueOnce(known);
      native.handlers.get('island:changed')?.();
    }

    await waitFor(() => expect(main.classList.contains('geometry-pending')).toBe(false));
    expect(main.dataset['view']).toBe('compact');
    expect(view.config.setIslandView).not.toHaveBeenCalled();
    expect(view.config.islandMessages).not.toHaveBeenCalled();
  },
);
test.each([
  ['en', 'Running', 'Idle', 'Connecting', 'Offline', 'Off', 'Pending'],
  ['zh', '运行中', '空闲', '连接中', '不可用', '已关闭', '待处理'],
])(
  'both notched wings remain meaningful in every state (%s)',
  async (locale, runningLabel, idle, connecting, offline, off, pendingLabel) => {
    const initial = { ...state(), notchWidth: 209, topInset: 38 };
    const view = mount({ preferences: { theme: 'dark', locale } }, initial);

    await waitFor(() => expect(view.container.querySelector('.wing-label')?.textContent).toBe(runningLabel));

    const main = view.container.querySelector('main') as HTMLElement;

    expect(main.style.getPropertyValue('--compact-width')).toBe('321px');
    expect(main.style.getPropertyValue('--compact-height')).toBe('38px');
    expect(main.querySelector('.wing-count')?.textContent).toBe('1');
    expect(main.querySelector('.wing-pending-count')?.textContent).toBe('1');
    expect(main.querySelector('.compact-status > .wing-label')?.textContent).toBe(pendingLabel);

    const gap = main.querySelector('.notch-gap') as HTMLElement;

    expect(gap.children).toHaveLength(0);
    expect(gap.textContent).toBe('');
    expect(main.querySelectorAll('.compact-shell svg')).toHaveLength(0);
    for (const [next, label, count, requests] of [
      [
        {
          ...initial,
          permissions: [],
          sessions: initial.sessions.map((session) => ({ ...session, status: 'idle' as const })),
        },
        idle,
        '0',
        '0',
      ],
      [{ ...initial, connection: 'connecting' as const }, connecting, '—', '—'],
      [{ ...initial, connection: 'error' as const }, offline, '—', '—'],
      [{ ...initial, enabled: false }, off, '—', '—'],
    ] satisfies [IslandState, string, string, string][]) {
      view.setState(next);
      native.handlers.get('island:changed')?.();
      await waitFor(() => expect(main.querySelector('.compact-wing-state .wing-label')?.textContent).toBe(label));
      expect(main.querySelector('.wing-count')?.textContent).toBe(count);
      expect(main.querySelector('.wing-pending-count')?.textContent).toBe(requests);
      expect(main.querySelector('.compact-status > .wing-label')?.textContent).toBe(pendingLabel);
      expect(main.querySelector('.activity')?.getAttribute('data-running')).toBe('false');
      expect(main.dataset['view']).toBe('compact');
    }

    expect(view.config.setIslandView).not.toHaveBeenCalled();
    expect(view.config.islandMessages).not.toHaveBeenCalled();
    expect(view.config.islandReplyPermission).not.toHaveBeenCalled();
  },
);
test.each(['en', 'zh'] as const)(
  'compact counts distinguish permissions and questions, include cached children, and preserve exact large totals (%s)',
  async (locale) => {
    const initial = { ...state(), notchWidth: 209, topInset: 38 };

    initial.sessions = Array.from({ length: 105 }, (_, index) => ({
      ...required(initial.sessions[1]),
      id: `run_${index}`,
    }));
    initial.permissions = Array.from({ length: 104 }, (_, index) => ({
      ...required(initial.permissions[0]),
      id: `perm_${index}`,
    }));
    initial.questions = [{ id: 'q_1', sessionId: 'child', title: 'Private question', answerable: true, fields: [] }];

    const view = mount({ preferences: { theme: 'dark', locale } }, initial);

    await waitFor(() => expect(view.container.querySelector('.wing-count')?.textContent).toBe('99+'));

    const main = view.container.querySelector('main') as HTMLElement;

    expect(main.querySelector('.wing-pending-count')?.textContent).toBe('99+');
    expect(main.querySelector('#compact-counts-hint')?.textContent).toBe(
      locale === 'en'
        ? 'Current snapshot: 105 sessions; 104 permission requests; 1 questions.'
        : '当前快照：105 个会话；104 项权限请求；1 个问题。',
    );

    const left = main.querySelector('.compact-left') as HTMLButtonElement;

    expect(left.getAttribute('aria-describedby')).toContain('compact-counts-hint');
    view.setState({ ...state(), notchWidth: 0, topInset: 0, questions: initial.questions });
    native.handlers.get('island:changed')?.();
    await waitFor(() =>
      expect(main.querySelector('.compact-run-label')?.textContent?.trim()).toBe(
        locale === 'en' ? '1 running' : '1 运行中',
      ),
    );
    expect(main.querySelector('.compact-session-total')?.textContent?.trim()).toBe(
      locale === 'en' ? 'Sessions 4' : '4 会话',
    );
    expect(main.querySelector('.compact-permission-total')?.textContent?.trim()).toBe('1');
    expect(main.querySelector('.compact-question-total')?.textContent?.trim()).toBe('1');
    expect(main.querySelector('#compact-counts-hint')?.textContent).not.toMatch(/total|history|总计|历史/i);
    expect(main.textContent).not.toContain('Private question');
    expect(view.config.setIslandView).not.toHaveBeenCalled();
    expect(view.config.islandMessages).not.toHaveBeenCalled();
  },
);
test('presentation preserves the focused peek header, swaps permission controls without overlap, and removes expanded content on collapse', async () => {
  const initial = state();

  initial.permissions.push({ id: 'perm_child', sessionId: 'child', action: 'edit', resources: ['/child/motion.ts'] });

  const view = mount({}, initial);

  await screen.findByText('2 pending');

  const header = screen.getByRole('button', { name: 'Show quick area' });
  const status = screen.getByRole('button', { name: 'Session status · Show quick area' });
  const activity = view.container.querySelector('.activity');

  header.focus();
  await screen.findByRole('button', { name: 'Allow once' });
  expect(screen.getByRole('button', { name: 'Show quick area' })).toBe(header);
  expect(screen.getByRole('button', { name: 'Session status · Show quick area' })).toBe(status);
  expect(view.container.querySelector('.activity')).toBe(activity);
  expect(document.activeElement).toBe(header);

  const previous = screen.getByRole('button', { name: 'Allow once' });

  await fireEvent.click(screen.getByRole('button', { name: 'Next permission request' }));
  expect(previous.isConnected).toBe(false);
  expect(screen.getAllByRole('button', { name: 'Allow once', hidden: true })).toHaveLength(1);
  expect(screen.queryByText('git status')).toBeNull();
  expect(screen.getByText('/child/motion.ts')).toBeTruthy();
  await fireEvent.click(screen.getByRole('button', { name: 'Expand sessions' }));
  await screen.findByRole('textbox', { name: 'Message' });
  expect(screen.getAllByRole('button', { name: 'Allow once', hidden: true })).toHaveLength(1);

  const selectedSession = screen.getByRole('button', { name: /Pending work/ });

  await fireEvent.click(selectedSession);
  await fireEvent.input(screen.getByRole('textbox', { name: 'Message' }), { target: { value: 'Local motion draft' } });

  const composer = screen.getByRole('textbox', { name: 'Message' });
  const previousConversation = screen.getByRole('region', { name: 'Recent messages and pending requests' });

  await fireEvent.click(screen.getByRole('button', { name: /Running work/ }));
  expect(previousConversation.isConnected).toBe(false);
  expect(screen.getByRole('textbox', { name: 'Message' })).toBe(composer);
  expect(screen.getAllByRole('region', { name: 'Recent messages and pending requests', hidden: true })).toHaveLength(1);
  await fireEvent.click(screen.getByRole('button', { name: /Pending work/ }));
  expect((composer as HTMLTextAreaElement).value).toBe('Local motion draft');
  composer.focus();
  native.handlers.get('island:collapsed')?.();
  await tick();
  expect(view.container.querySelector('main')?.getAttribute('data-view')).toBe('compact');
  expect(view.container.querySelector('#island-session-window')).toBeNull();
  expect(composer.isConnected).toBe(false);
  expect(document.activeElement).not.toBe(composer);
  expect(screen.queryByRole('button', { name: 'Allow once', hidden: true })).toBeNull();
  expect(view.config.islandSend).not.toHaveBeenCalled();
  expect(view.config.islandReplyPermission).not.toHaveBeenCalled();
});
test('rapid expansion/collapse waits for IPC success, rejects stale message readback, and never revives removed content', async () => {
  let finishExpand!: () => void;
  let finishCollapse!: () => void;
  let finishMessages!: (value: IslandMessage[]) => void;
  const view = mount();

  await peek();
  view.config.setIslandView.mockImplementationOnce(
    () =>
      new Promise<void>((resolve) => {
        finishExpand = resolve;
      }),
  );
  view.config.islandMessages.mockImplementationOnce(
    () =>
      new Promise<IslandMessage[]>((resolve) => {
        finishMessages = resolve;
      }),
  );
  await fireEvent.click(screen.getByRole('button', { name: 'Expand sessions' }));
  expect(view.container.querySelector('main')?.getAttribute('data-view')).toBe('peek');
  expect(screen.queryByRole('textbox', { name: 'Message', hidden: true })).toBeNull();
  expect(view.config.islandMessages).not.toHaveBeenCalled();
  finishExpand();
  await screen.findByRole('textbox', { name: 'Message' });
  await waitFor(() => expect(view.config.islandMessages).toHaveBeenCalledOnce());
  view.config.setIslandView.mockImplementationOnce(
    () =>
      new Promise<void>((resolve) => {
        finishCollapse = resolve;
      }),
  );
  await fireEvent.click(screen.getByRole('button', { name: 'Collapse island' }));
  expect(view.container.querySelector('main')?.getAttribute('data-view')).toBe('expanded');
  native.handlers.get('island:collapsed')?.();
  await tick();
  expect(view.container.querySelector('#island-session-window')).toBeNull();
  finishMessages([{ id: 'late_motion', role: 'assistant', text: 'Late motion message', time: 1, truncated: false }]);
  finishCollapse();
  await tick();
  expect(view.container.querySelector('main')?.getAttribute('data-view')).toBe('compact');
  expect(screen.queryByText('Late motion message')).toBeNull();
  expect(screen.queryByRole('textbox', { name: 'Message', hidden: true })).toBeNull();
  expect(view.config.setIslandView.mock.calls).toEqual([['peek'], ['expanded'], ['compact']]);
  expect(view.config.islandReplyPermission).not.toHaveBeenCalled();
});
test('failed grow retains peek; early compact collapse preserves shrink error and drafts without restoring controls', async () => {
  const view = mount();

  await peek();

  const header = screen.getByRole('button', { name: 'Show quick area' });

  view.config.setIslandView.mockRejectedValueOnce(new Error('Expansion failed'));
  await fireEvent.click(screen.getByRole('button', { name: 'Expand sessions' }));
  await screen.findByRole('alert');
  expect(view.container.querySelector('main')?.getAttribute('data-view')).toBe('peek');
  expect(screen.getByRole('button', { name: 'Show quick area' })).toBe(header);
  expect(view.config.islandMessages).not.toHaveBeenCalled();
  expect(screen.queryByRole('textbox', { name: 'Message', hidden: true })).toBeNull();
  await fireEvent.click(screen.getByRole('button', { name: 'Expand sessions' }));
  await screen.findByRole('textbox', { name: 'Message' });

  const composer = screen.getByRole('textbox', { name: 'Message' });

  await fireEvent.input(composer, { target: { value: 'Keep after failed shrink' } });

  let fail!: (cause: Error) => void;

  view.config.setIslandView.mockImplementationOnce(() => {
    native.handlers.get('island:collapsed')?.();
    return new Promise<void>((_resolve, reject) => {
      fail = reject;
    });
  });
  await fireEvent.click(screen.getByRole('button', { name: 'Collapse island' }));

  const calls = view.config.setIslandView.mock.calls.length;

  expect(view.container.querySelector('main')?.getAttribute('data-view')).toBe('compact');
  expect(composer.isConnected).toBe(false);
  expect(screen.queryByRole('button', { name: 'Allow once', hidden: true })).toBeNull();
  await fireEvent.keyDown(window, { key: 'Escape' });
  expect(view.config.setIslandView).toHaveBeenCalledTimes(calls);
  fail(new Error('Shrink failed'));
  await waitFor(() =>
    expect(screen.getByRole('button', { name: 'Session status · Show quick area' }).title).toBe('Shrink failed'),
  );
  expect(view.config.setIslandView).toHaveBeenCalledTimes(calls);
  expect(view.config.islandSend).not.toHaveBeenCalled();
  expect(view.config.islandReplyPermission).not.toHaveBeenCalled();
  await fireEvent.click(screen.getByRole('button', { name: 'Show quick area' }));
  await screen.findByRole('button', { name: 'Expand sessions' });
  await fireEvent.click(screen.getByRole('button', { name: 'Expand sessions' }));

  const restored = await screen.findByRole('textbox', { name: 'Message' });

  expect((restored as HTMLTextAreaElement).value).toBe('Keep after failed shrink');
});
test.each(['peek', 'expanded'] as const)(
  'compact supersedes pending %s immediately, deduplicates Escape and ignores late grow success/failure',
  async (growing) => {
    const view = mount();

    if (growing === 'expanded') await peek();
    else await screen.findByText('1 pending');

    const header = screen.getByRole('button', { name: 'Show quick area' });
    let finishGrow!: () => void;
    let failGrow!: (cause: Error) => void;
    let finishCompact!: () => void;

    view.config.setIslandView
      .mockImplementationOnce(
        () =>
          new Promise<void>((resolve, reject) => {
            finishGrow = resolve;
            failGrow = reject;
          }),
      )
      .mockImplementationOnce(() => {
        native.handlers.get('island:collapsed')?.();
        return new Promise<void>((resolve) => {
          finishCompact = resolve;
        });
      });
    await fireEvent.click(growing === 'peek' ? header : screen.getByRole('button', { name: 'Expand sessions' }));
    await fireEvent.keyDown(window, { key: 'Escape' });

    const expected = growing === 'peek' ? [['peek'], ['compact']] : [['peek'], ['expanded'], ['compact']];

    expect(view.config.setIslandView.mock.calls).toEqual(expected);
    expect(view.container.querySelector('main')?.getAttribute('data-view')).toBe('compact');
    expect(screen.queryByRole('button', { name: 'Allow once', hidden: true })).toBeNull();
    expect(screen.queryByRole('textbox', { name: 'Message', hidden: true })).toBeNull();
    expect(screen.getByRole('button', { name: 'Show quick area' })).toBe(header);
    await fireEvent.keyDown(window, { key: 'Escape' });
    expect(view.config.setIslandView.mock.calls).toEqual(expected);

    if (growing === 'peek') finishGrow();
    else failGrow(new Error('Superseded grow'));

    await tick();
    expect(view.container.querySelector('main')?.getAttribute('data-view')).toBe('compact');
    expect(screen.getByRole('button', { name: 'Session status · Show quick area' }).title).not.toBe('Superseded grow');
    finishCompact();
    await tick();
    expect(view.config.setIslandView.mock.calls).toEqual(expected);
    expect(view.config.islandMessages).not.toHaveBeenCalled();
    expect(view.config.islandReplyPermission).not.toHaveBeenCalled();
    expect(view.config.islandSend).not.toHaveBeenCalled();
  },
);
test.each(['new request', 'external collapse', 'unmount'] as const)(
  'early compact error is ignored after %s supersedes its request identity',
  async (end) => {
    const view = mount();

    await peek();

    let fail!: (cause: Error) => void;

    view.config.setIslandView.mockImplementationOnce(() => {
      native.handlers.get('island:collapsed')?.();
      return new Promise<void>((_resolve, reject) => {
        fail = reject;
      });
    });
    await fireEvent.keyDown(window, { key: 'Escape' });
    expect(view.container.querySelector('main')?.getAttribute('data-view')).toBe('compact');

    if (end === 'new request') {
      await fireEvent.click(screen.getByRole('button', { name: 'Show quick area' }));
      await screen.findByRole('button', { name: 'Allow once' });
    } else if (end === 'external collapse') native.handlers.get('island:collapsed')?.();
    else view.unmount();

    const calls = view.config.setIslandView.mock.calls.length;

    fail(new Error('Stale shrink error'));
    await tick();
    expect(screen.queryByText('Stale shrink error')).toBeNull();

    if (end !== 'unmount') {
      expect(screen.getByRole('button', { name: 'Session status · Show quick area' }).title).not.toBe(
        'Stale shrink error',
      );
      expect(view.container.querySelector('main')?.getAttribute('data-view')).toBe(
        end === 'new request' ? 'peek' : 'compact',
      );
    } else expect(view.container.querySelector('main')).toBeNull();

    expect(view.config.setIslandView).toHaveBeenCalledTimes(calls);
    expect(view.config.islandMessages).not.toHaveBeenCalled();
    expect(view.config.islandReplyPermission).not.toHaveBeenCalled();
    expect(view.config.islandSend).not.toHaveBeenCalled();
  },
);
test('unmount during explicit expansion ignores the late result and leaves no presentation or messages behind', async () => {
  let finish!: () => void;
  const view = mount();

  await peek();
  view.config.setIslandView.mockImplementationOnce(
    () =>
      new Promise<void>((resolve) => {
        finish = resolve;
      }),
  );
  await fireEvent.click(screen.getByRole('button', { name: 'Expand sessions' }));

  const reads = view.config.getIslandState.mock.calls.length;

  view.unmount();
  finish();
  await tick();
  expect(view.container.querySelector('main')).toBeNull();
  expect(view.config.setIslandView.mock.calls).toEqual([['peek'], ['expanded']]);
  expect(view.config.getIslandState).toHaveBeenCalledTimes(reads);
  expect(view.config.islandMessages).not.toHaveBeenCalled();
  expect(view.config.islandReplyPermission).not.toHaveBeenCalled();
  expect(native.unlisten).toHaveBeenCalledTimes(5);
});
test('completionSequence increments show completion cue and polite notification, respect approval precedence, and clean up', async () => {
  const initial = state();
  initial.permissions = []; // start with no pending permissions
  initial.completionSequence = 0;
  const view = mount({}, initial);

  await screen.findByRole('button', { name: 'Show quick area' });
  const main = screen.getByRole('main', { name: 'Sessions' });
  expect(main.getAttribute('data-notification')).toBeNull();
  expect(view.container.querySelector('.perimeter-light')).toBeNull();

  // 1. Initial snapshot establishes baseline; sequence 0 does not cue
  const politeStatus = view.container.querySelector('span[role="status"][aria-live="polite"]');
  expect(politeStatus?.textContent?.trim()).toBe('');

  // 2. Increment completionSequence on connected snapshot activates completion cue and polite status
  view.setState({ ...initial, completionSequence: 1 });
  native.handlers.get('island:changed')?.();
  await waitFor(() => {
    expect(main.getAttribute('data-notification')).toBe('completed');
    expect(politeStatus?.textContent?.trim()).toBe('Main agent completed successfully.');
    expect(view.container.querySelector('.perimeter-light')).not.toBeNull();
  });

  // 3. Incrementing count 2+ works and updates cue
  view.setState({ ...initial, completionSequence: 3 });
  native.handlers.get('island:changed')?.();
  await waitFor(() => {
    expect(main.getAttribute('data-notification')).toBe('completed');
  });

  // 4. If permissions arrive while completion is active, approval takes strict precedence
  // and pauses/queues completion without dropping it
  view.setState({
    ...initial,
    completionSequence: 3,
    permissions: [{ id: 'perm_urgent', sessionId: 'pending', action: 'write', resources: ['/file'], save: ['/file'] }],
  });
  native.handlers.get('island:changed')?.();
  await waitFor(() => {
    expect(main.getAttribute('data-notification')).toBe('approval');
    expect(politeStatus?.textContent?.trim()).toContain('Approval needed. Pending permission requests: 1.');
    expect(view.container.querySelector('.perimeter-light.attention')).not.toBeNull();
  });

  // 5. When permissions clear, the queued completion resumes automatically;
  // delta was 2 (from 1 to 3), so completionCount reflects multi-count
  view.setState({
    ...initial,
    completionSequence: 3,
    permissions: [],
  });
  native.handlers.get('island:changed')?.();
  await waitFor(() => {
    expect(main.getAttribute('data-notification')).toBe('completed');
    expect(politeStatus?.textContent?.trim()).toContain('Main agent completed successfully.');
    expect(politeStatus?.textContent?.trim()).toContain('completion notices remaining.');
    expect(view.container.querySelector('.perimeter-light:not(.attention)')).not.toBeNull();
  });

  // 6. Large sequence delta is bounded by 256 cap
  view.setState({
    ...initial,
    completionSequence: 500,
    permissions: [],
  });
  native.handlers.get('island:changed')?.();
  await waitFor(() => {
    expect(main.getAttribute('data-completion-count')).toBe('256');
  });

  // 7. Connection generation change resets seen sequence and clears active/queued completion
  view.setState({
    ...initial,
    connectionGeneration: 2,
    completionSequence: 0,
    permissions: [],
  });
  native.handlers.get('island:changed')?.();
  await waitFor(() => {
    expect(main.getAttribute('data-notification')).toBeNull();
    expect(politeStatus?.textContent?.trim()).toBe('');
    expect(view.container.querySelector('.perimeter-light')).toBeNull();
  });

  // 8. Non-incrementing / stale sequence does not cue after reset
  view.setState({
    ...initial,
    connectionGeneration: 2,
    completionSequence: 0,
    permissions: [],
  });
  native.handlers.get('island:changed')?.();
  expect(main.getAttribute('data-notification')).toBeNull();
});
test('completion cues use fake timers to verify multi-pass progression, approval pause/resume, and teardown cleanup', async () => {
  vi.useFakeTimers();
  try {
    const initial = state();
    initial.permissions = [];
    initial.completionSequence = 0;
    const view = mount({}, initial);

    await vi.advanceTimersByTimeAsync(200);
    const main = screen.getByRole('main', { name: 'Sessions' });
    expect(main.getAttribute('data-notification')).toBeNull();

    // 1. Advance sequence by 2: first cue active, total completion count is 2
    view.setState({ ...initial, completionSequence: 2 });
    native.handlers.get('island:changed')?.();
    await vi.advanceTimersByTimeAsync(200);

    expect(main.getAttribute('data-notification')).toBe('completed');
    expect(main.getAttribute('data-completion-count')).toBe('2');
    expect(main.getAttribute('data-completion-cue')).toBe('1');

    // 2. Advance 3600ms completes first cue and transitions to second cue (count 1, cue 2)
    await vi.advanceTimersByTimeAsync(3600);
    expect(main.getAttribute('data-notification')).toBe('completed');
    expect(main.getAttribute('data-completion-count')).toBe('1');
    expect(main.getAttribute('data-completion-cue')).toBe('2');

    // 3. Partial pass of 1000ms elapsed (remaining ~2600ms)
    await vi.advanceTimersByTimeAsync(1000);

    // 4. Approval request arrives: pauses completion cue; visual state shifts to approval
    view.setState({
      ...initial,
      completionSequence: 2,
      permissions: [{ id: 'perm_pause', sessionId: 'pending', action: 'write', resources: ['/f'], save: ['/f'] }],
    });
    native.handlers.get('island:changed')?.();
    await vi.advanceTimersByTimeAsync(200);

    expect(main.getAttribute('data-notification')).toBe('approval');
    expect(main.getAttribute('data-completion-count')).toBe('1');

    // 5. While approval is active, timer is paused; 10000ms advance does not expire remaining completion
    await vi.advanceTimersByTimeAsync(10000);
    expect(main.getAttribute('data-notification')).toBe('approval');
    expect(main.getAttribute('data-completion-count')).toBe('1');

    // 6. Approval clears: queued completion resumes with remaining duration
    view.setState({ ...initial, completionSequence: 2, permissions: [] });
    native.handlers.get('island:changed')?.();
    await vi.advanceTimersByTimeAsync(200);

    expect(main.getAttribute('data-notification')).toBe('completed');
    expect(main.getAttribute('data-completion-count')).toBe('1');

    // Advancing the remaining ~2600ms expires the final cue
    await vi.advanceTimersByTimeAsync(2600);
    expect(main.getAttribute('data-notification')).toBeNull();
    expect(main.getAttribute('data-completion-count')).toBeNull();

    // 7. Unmount cleans all timers cleanly
    view.unmount();
    expect(vi.getTimerCount()).toBe(0);
  } finally {
    vi.useRealTimers();
  }
});
test('CSS reduced-motion overrides every rendered motion target while the native-sized backdrop never fades or moves', async () => {
  const style = document.createElement('style');

  style.textContent = islandCss();
  document.head.append(style);

  const rules = Array.from(style.sheet?.cssRules ?? []);

  style.remove();

  const normal = rules.filter((rule) => rule.type === CSSRule.STYLE_RULE) as CSSStyleRule[];
  const reduced = rules.find(
    (rule) =>
      rule.type === CSSRule.MEDIA_RULE && (rule as CSSMediaRule).conditionText === '(prefers-reduced-motion: reduce)',
  ) as CSSMediaRule;

  expect(reduced).toBeTruthy();

  const overrides = Array.from(reduced.cssRules) as CSSStyleRule[];
  const matches = (node: Element, rule: CSSStyleRule) =>
    node.matches(rule.selectorText.replace(/:global\(([^)]+)\)/g, '$1'));
  const view = mount();

  await screen.findByText('1 pending');

  for (const stage of ['compact', 'peek', 'expanded']) {
    if (stage === 'peek') await peek();
    else if (stage === 'expanded') await expand();

    const main = screen.getByRole('main');
    const backdrop = normal.filter((rule) => matches(main, rule));

    for (const property of ['animation', 'opacity', 'transform'])
      expect(backdrop.every((rule) => !rule.style.getPropertyValue(property))).toBe(true);

    expect(backdrop.find((rule) => rule.style.getPropertyValue('width'))?.style.getPropertyValue('width')).toBe(
      '100vw',
    );
    expect(backdrop.find((rule) => rule.style.getPropertyValue('height'))?.style.getPropertyValue('height')).toBe(
      '100dvh',
    );

    for (const node of [main, ...main.querySelectorAll('*')]) {
      for (const property of ['animation', 'transition']) {
        if (!normal.some((rule) => matches(node, rule) && rule.style.getPropertyValue(property))) continue;
        const override = overrides
          .filter((rule) => matches(node, rule) && rule.style.getPropertyValue(property))
          .at(-1);
        expect(override?.style.getPropertyValue(property)).toBe('none');
      }
    }
  }

  view.unmount();
});
test('un-notched compact prioritises running root session first then updatedAt and updates on island:changed', async () => {
  const base = state();
  const sessions = [
    { id: 'recent', title: 'Recent work', directory: '/code/recent-project', updatedAt: 4, status: 'idle' as const },
    {
      id: 'running',
      title: 'Running work',
      directory: '/code/active-project',
      updatedAt: 3,
      status: 'running' as const,
    },
    { id: 'pending', title: 'Pending work', directory: '/code/pending-project', updatedAt: 1, status: 'idle' as const },
  ];
  let current: IslandState = { ...base, notchWidth: 0, topInset: 0, sessions, permissions: [], questions: [] };
  const view = mount({ getIslandState: vi.fn().mockImplementation(async () => current) });
  await waitFor(() =>
    expect(view.container.querySelector('.compact-session-title')?.textContent?.trim()).toBe('Running work'),
  );
  expect(view.container.querySelector('.compact-project')?.textContent?.trim()).toBe('active-project');
  expect(view.container.querySelector('.compact-session-total')?.textContent?.trim()).toBe('Sessions 3');
  expect(view.container.querySelector('.compact-summary')?.getAttribute('aria-hidden')).toBe('true');

  current = {
    ...current,
    sessions: sessions.map((s) => (s.id === 'running' ? { ...s, status: 'idle' as const } : s)),
  };
  native.handlers.get('island:changed')?.();
  await waitFor(() =>
    expect(view.container.querySelector('.compact-session-title')?.textContent?.trim()).toBe('Recent work'),
  );
  expect(view.container.querySelector('.compact-project')?.textContent?.trim()).toBe('recent-project');
  expect(view.config.setIslandView).not.toHaveBeenCalled();
  expect(view.config.islandMessages).not.toHaveBeenCalled();
});
test.each([
  ['en', 'No main sessions', 'Connected', 'Sessions 1'],
  ['zh', '暂无主会话', '已连接', '1 会话'],
] as const)(
  'un-notched compact continuous area shows %s empty-context copy when only sub-sessions exist',
  async (locale, expectedTitle, expectedProject, expectedSessions) => {
    const initial = {
      ...state(),
      notchWidth: 0,
      topInset: 0,
      sessions: [{ ...required(state().sessions[0]), parentId: 'parent', status: 'idle' as const }],
      permissions: [],
      questions: [],
    };
    const view = mount({ preferences: { locale, theme: 'dark' } }, initial);
    await screen.findByRole('main', { name: locale === 'en' ? 'Sessions' : '会话' });
    await waitFor(() =>
      expect(view.container.querySelector('.compact-session-title')?.textContent?.trim()).toBe(expectedTitle),
    );
    expect(view.container.querySelector('.compact-project')?.textContent?.trim()).toBe(expectedProject);
    expect(view.container.querySelector('.compact-session-total')?.textContent?.trim()).toBe(expectedSessions);
  },
);
test('un-notched compact keeps long project and session titles whole in the DOM with CSS ellipsis', async () => {
  const directory = `/${'projet-非常长的项目名称'.repeat(6)}`;
  const title = `Investigating ${'很长的会话标题'.repeat(8)} regression`;
  const view = mount(
    {},
    {
      ...state(),
      notchWidth: 0,
      topInset: 0,
      sessions: [{ id: 'long', title, directory, updatedAt: 2, status: 'running' as const }],
      permissions: [],
      questions: [],
    },
  );
  await waitFor(() =>
    expect(view.container.querySelector('.compact-run-label')?.textContent?.trim()).toBe('1 running'),
  );
  expect(view.container.querySelector('.compact-session-total')?.textContent?.trim()).toBe('Sessions 1');
  const project = view.container.querySelector('.compact-project');
  const session = view.container.querySelector('.compact-session-title');
  expect(project?.textContent?.trim()).toBe(directory.split('/').pop());
  expect(session?.textContent?.trim()).toBe(title);
  expect(view.container.querySelector('.compact-summary')?.getAttribute('aria-hidden')).toBe('true');

  const style = document.createElement('style');
  style.textContent = islandCss();
  document.head.append(style);
  try {
    const rules = Array.from(style.sheet?.cssRules ?? []) as CSSStyleRule[];
    const clipped = (node: Element) =>
      rules.some(
        (rule) =>
          rule.selectorText
            ?.replace(/:global\(([^)]+)\)/g, '$1')
            .split(',')
            .map((selector) => selector.trim())
            .includes(node.matches('.compact-project') ? '.compact-project' : '.compact-session-title') &&
          rule.style.getPropertyValue('text-overflow') === 'ellipsis' &&
          rule.style.getPropertyValue('overflow') === 'hidden',
      );
    expect(clipped(project as Element)).toBe(true);
    expect(clipped(session as Element)).toBe(true);
  } finally {
    style.remove();
  }
});
test.each([
  ['connecting', 'Connecting', 'Project / session unavailable'],
  ['unavailable', 'Unavailable', 'Project / session unavailable'],
] as const)('un-notched compact %s hides the stale session title and counts', async (kind, label, placeholder) => {
  const view = mount(
    {},
    {
      ...state(),
      notchWidth: 0,
      topInset: 0,
      sessions: [
        {
          id: 'stale',
          title: 'Stale private work',
          directory: '/code/stale-project',
          updatedAt: 3,
          status: 'running' as const,
        },
      ],
      permissions: [],
      questions: [],
    },
  );
  await waitFor(() =>
    expect(view.container.querySelector('.compact-session-title')?.textContent?.trim()).toBe('Stale private work'),
  );
  if (kind === 'connecting') {
    view.setState({
      ...state(),
      notchWidth: 0,
      topInset: 0,
      connection: 'connecting',
      sessions: [],
      permissions: [],
      questions: [],
    });
    native.handlers.get('island:changed')?.();
  } else {
    view.config.getIslandState.mockRejectedValueOnce(new Error('Private /code/read failure'));
    native.handlers.get('island:changed')?.();
  }
  await waitFor(() => expect(view.container.querySelector('.compact-run-label')?.textContent?.trim()).toBe(label));
  const summary = view.container.querySelector('.compact-summary')?.textContent ?? '';
  expect(summary).not.toMatch(/Stale|stale-project/);
  expect(view.container.querySelector('.compact-session-title')?.textContent?.trim()).toBe(placeholder);
  expect(view.container.querySelector('.compact-session-total')?.textContent?.trim()).toBe('Sessions —');
  await fireEvent.click(screen.getByRole('button', { name: 'Show quick area' }));
  await waitFor(() => expect(view.container.querySelector('main')?.textContent).not.toContain('Stale'));
  expect(view.container.querySelector('.compact-session-title')?.textContent ?? '').not.toContain('Private');
});
test('un-notched compact summary introduces no new controls or mutations while compact left triggers peek', async () => {
  const view = mount({}, { ...state(), notchWidth: 0, topInset: 0 });
  await screen.findByText('1 pending');
  const summary = view.container.querySelector('.compact-summary');
  expect(summary?.querySelector('button, a, input, select, textarea')).toBeNull();
  const leftButton = summary?.closest('button');
  expect(leftButton?.classList.contains('compact-left')).toBe(true);

  // Clicking compact left button triggers peek disclosure
  await fireEvent.click(leftButton as HTMLButtonElement);
  expect(view.config.setIslandView).toHaveBeenCalledWith('peek');
  expect(view.config.islandMessages).not.toHaveBeenCalled();
});
test('operationError on resize failure displays in compact-status-control tooltip', async () => {
  const view = mount(
    {
      setIslandView: vi.fn().mockRejectedValueOnce(new Error('Resize shrink failed')),
    },
    { ...state(), notchWidth: 0, topInset: 0 },
  );
  await screen.findByText('1 pending');
  const control = () => view.container.querySelector('.compact-status-control') as HTMLButtonElement;

  // Reveal details fails IPC -> operationError set
  await fireEvent.click(control());
  await waitFor(() => expect(control().getAttribute('title')).toContain('Resize shrink failed'));
  expect(view.container.querySelector('.compact-summary')?.querySelector('button')).toBeNull();
});
test('compacted summary keeps read-then-expand behaviour: peek reads nothing, expand reads messages once', async () => {
  const view = mount({}, { ...state(), notchWidth: 0, topInset: 0 });
  await screen.findByText('1 pending');
  const main = screen.getByRole('main', { name: 'Sessions' });
  expect(main.dataset['view']).toBe('compact');
  expect(view.config.islandMessages).not.toHaveBeenCalled();
  const reads = view.config.getIslandState.mock.calls.length;

  // compact -> peek does not read messages
  await fireEvent.click(view.container.querySelector('.compact-left') as HTMLButtonElement);
  await screen.findByRole('button', { name: 'Expand sessions' });
  expect(main.dataset['view']).toBe('peek');
  expect(view.config.islandMessages).not.toHaveBeenCalled();
  expect(view.config.getIslandState).toHaveBeenCalledTimes(reads);

  // peek -> expanded reads messages exactly once for the selected session
  await fireEvent.click(screen.getByRole('button', { name: 'Expand sessions' }));
  await waitFor(() => expect(view.config.islandMessages).toHaveBeenCalledTimes(1));
  expect(view.config.islandReplyPermission).not.toHaveBeenCalled();
  expect(view.config.islandSend).not.toHaveBeenCalled();
});
