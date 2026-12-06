import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { tick } from 'svelte';
import { beforeEach, expect, vi } from 'vitest';
import type { ConfigStore } from '$src/config/store.svelte.js';
import Harness from '$src/test-utils/harness.svelte';
import { required } from '$src/test-utils/required.js';
import type { IslandState } from '$src/types/island.js';
import Island from '../+page.svelte';

type ListenHandler = (name: string, handler: () => void) => Promise<() => void>;

interface NativeMock {
  isTauri: (() => boolean) & { mockReturnValue(value: boolean): void };
  listen: ListenHandler & {
    mockReset(): void;
    mockImplementation(handler: ListenHandler): void;
  };
  handlers: Map<string, () => void>;
  unlisten: ((name: string) => void) & { mockClear(): void };
}

export function state(): IslandState {
  return {
    supported: true,
    enabled: true,
    connection: 'connected',
    connectionGeneration: 0,
    completionSequence: 0,
    sessions: [
      { id: 'recent', title: 'Recent work', directory: '/code/recent-project', updatedAt: 4, status: 'idle' },
      { id: 'running', title: 'Running work', directory: '/code/active-project', updatedAt: 3, status: 'running' },
      { id: 'pending', title: 'Pending work', directory: '/code/pending-project', updatedAt: 1, status: 'idle' },
      {
        id: 'child',
        title: 'Hidden child',
        directory: '/code/recent-project',
        updatedAt: 5,
        status: 'idle',
        parentId: 'recent',
      },
    ],
    permissions: [
      {
        id: 'perm_1',
        sessionId: 'pending',
        action: 'bash',
        resources: ['git status'],
        message: 'Read repository status',
      },
    ],
    questions: [],
    preferences: { locale: 'en', theme: 'dark' },
    notchWidth: 180,
    topInset: 32,
  };
}

export function createHarness(native: NativeMock) {
  beforeEach(() => {
    native.isTauri.mockReturnValue(true);
    native.listen.mockReset();
    native.handlers.clear();
    native.unlisten.mockClear();
    native.listen.mockImplementation(async (name: string, handler: () => void) => {
      native.handlers.set(name, handler);
      return () => {
        native.handlers.delete(name);
        native.unlisten(name);
      };
    });
  });

  function mount(overrides: Record<string, unknown> = {}, initial = state()) {
    let current = initial;
    const config = {
      preferences: { locale: 'en', theme: 'dark' },
      applyPreferences: vi.fn(),
      getIslandState: vi.fn().mockImplementation(async () => current),
      refreshIsland: vi.fn().mockImplementation(async () => current),
      setIslandView: vi.fn().mockResolvedValue(undefined),
      islandMessages: vi
        .fn()
        .mockImplementation(async (id: string) => [
          { id: `msg_${id}`, role: 'assistant', text: `<b>${id}</b>\nPublic text`, time: 1, truncated: false },
        ]),
      islandSend: vi.fn().mockResolvedValue(undefined),
      islandReplyPermission: vi.fn().mockResolvedValue(undefined),
      islandReplyQuestion: vi.fn().mockResolvedValue(undefined),
      islandCancelQuestion: vi.fn().mockResolvedValue(undefined),
      islandInterrupt: vi.fn().mockResolvedValue(undefined),
      ...overrides,
    };
    const view = render(Island, {}, { wrapper: Harness, wrapperProps: { config: config as unknown as ConfigStore } });

    return {
      ...view,
      config,
      setState: (next: IslandState) => {
        current = next;
      },
    };
  }

  async function peek() {
    await screen.findByRole('button', { name: 'Show quick area' });
    await fireEvent.pointerEnter(screen.getByRole('main', { name: 'Sessions' }));
    await screen.findByRole('button', { name: 'Allow once' });
  }

  async function expand() {
    await peek();
    await fireEvent.click(screen.getByRole('button', { name: 'Expand sessions' }));
    await screen.findByRole('button', { name: 'Allow once' });
    await waitFor(() =>
      expect(
        screen.getByRole('region', { name: 'Recent messages and pending requests' }).getAttribute('aria-busy'),
      ).toBe('false'),
    );
  }

  function backend(generation: number, title: string): IslandState {
    return {
      ...state(),
      connectionGeneration: generation,
      sessions: [{ id: 'ses_same', title, directory: '/code/same', updatedAt: 1, status: 'running' }],
      permissions: [
        { id: 'perm_same', sessionId: 'ses_same', action: 'bash', resources: ['git status'], save: ['git *'] },
      ],
      questions: [
        {
          id: 'question_same',
          sessionId: 'ses_same',
          title: 'Same question',
          answerable: true,
          fields: [{ key: 'note', type: 'string', title: 'Note', custom: true, required: true, options: [] }],
        },
      ],
    };
  }

  async function changeBackend(view: ReturnType<typeof mount>, next: IslandState) {
    const reads = view.config.getIslandState.mock.calls.length;
    view.setState(next);
    native.handlers.get('island:changed')?.();
    await waitFor(() => expect(view.config.getIslandState).toHaveBeenCalledTimes(reads + 1));
    await tick();
  }

  return { mount, peek, expand, backend, changeBackend };
}

export { required };
