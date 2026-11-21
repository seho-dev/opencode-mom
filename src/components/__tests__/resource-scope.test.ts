import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterAll, beforeAll, beforeEach, expect, test, vi } from 'vitest';
import { en } from '$src/i18n/dictionaries/en.js';
import Harness from '$src/test-utils/harness.svelte';
import ResourceScope from '../ResourceScope.svelte';
import { makeScopedConfig } from './scope-config.js';

const native = vi.hoisted(() => ({ isTauri: vi.fn(() => true) }));
vi.mock('@tauri-apps/api/core', () => ({ isTauri: native.isTauri }));

beforeEach(() => native.isTauri.mockReturnValue(true));

const originalScroll = HTMLElement.prototype.scrollIntoView;

beforeAll(() => {
  HTMLElement.prototype.scrollIntoView = vi.fn();
});
afterAll(() => {
  if (originalScroll) HTMLElement.prototype.scrollIntoView = originalScroll;
  else Reflect.deleteProperty(HTMLElement.prototype, 'scrollIntoView');
});

test('scope picker keeps Global first, searches paths, supports keyboard and retains confirmed selection after failure', async () => {
  const selectProject = vi.fn().mockRejectedValue(new Error('save denied'));
  const config = makeScopedConfig({ selectProject });

  render(ResourceScope, {}, { wrapper: Harness, wrapperProps: { config } });
  expect(screen.getByText('/work/alpha')).toBeTruthy();

  const trigger = screen.getByRole('button', { name: 'Select configuration scope' });

  await fireEvent.keyDown(trigger, { key: 'ArrowDown' });

  const options = await screen.findAllByRole('option');

  expect(options[0]?.textContent).toContain('Global');
  expect(options[1]?.textContent).toContain('/work/alpha');

  const search = screen.getByRole('combobox', { name: 'Search options' });

  await fireEvent.input(search, { target: { value: '/other' } });
  expect(screen.getAllByRole('option')).toHaveLength(2);
  await fireEvent.keyDown(search, { key: 'ArrowDown' });
  await fireEvent.keyDown(search, { key: 'Enter' });
  await screen.findByRole('alert');
  expect(selectProject).toHaveBeenCalledExactlyOnceWith('project-b');
  expect(config.selectedProjectId).toBe('project-a');
  expect(trigger.textContent).toContain('alpha');
  expect(screen.getByText('/work/alpha')).toBeTruthy();
  expect(screen.queryByText('/other/alpha')).toBeNull();
});

test('native picker cancellation makes no change; add selects returned folder and duplicate selects existing', async () => {
  const pickProjectFolder = vi
    .fn()
    .mockResolvedValueOnce(null)
    .mockResolvedValueOnce('/new/folder')
    .mockResolvedValueOnce('/work/alpha');
  const config = makeScopedConfig({ pickProjectFolder }, null);

  render(ResourceScope, {}, { wrapper: Harness, wrapperProps: { config } });
  await fireEvent.click(screen.getByRole('button', { name: 'Add folder' }));
  expect(config.addProject).not.toHaveBeenCalled();
  expect(config.selectedProjectId).toBeNull();
  await fireEvent.click(screen.getByRole('button', { name: 'Add folder' }));
  await screen.findByText('/new/folder');
  expect(config.addProject).toHaveBeenCalledWith('/new/folder');
  await fireEvent.click(screen.getByRole('button', { name: 'Add folder' }));
  await screen.findByText('/work/alpha');
  expect(config.projects.filter((project) => project.path === '/work/alpha')).toHaveLength(1);
  await fireEvent.click(screen.getByRole('button', { name: 'Return to Global' }));
  await waitFor(() => expect(config.selectedProjectId).toBeNull());
});

test('manage only forgets folders, prevents pending dismissal/removal, and returns Global when current folder is removed', async () => {
  let resolve = () => {};
  const config = makeScopedConfig();
  const original = config.removeProject;

  config.removeProject = vi.fn(async (id: string) => {
    await new Promise<void>((done) => {
      resolve = done;
    });
    await original(id);
  });
  render(ResourceScope, {}, { wrapper: Harness, wrapperProps: { config } });
  await fireEvent.click(screen.getByRole('button', { name: 'Manage folders' }));

  const dialog = await screen.findByRole('dialog');

  expect(within(dialog).getByText(en['scope.removeHint'])).toBeTruthy();
  await fireEvent.click(within(dialog).getByRole('button', { name: 'Remove folder /work/alpha from MOM' }));
  expect(
    (within(dialog).getByRole('button', { name: 'Remove folder /other/alpha from MOM' }) as HTMLButtonElement).disabled,
  ).toBe(true);
  await fireEvent.keyDown(dialog, { key: 'Escape' });
  expect(screen.getByRole('dialog')).toBeTruthy();
  resolve();
  await waitFor(() => expect(config.selectedProjectId).toBeNull());
  expect(config.removeProject).toHaveBeenCalledExactlyOnceWith('project-a');
  await fireEvent.click(within(dialog).getByRole('button', { name: 'Close' }));
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
});

function topAddButton(): HTMLElement {
  const buttons = screen.getAllByRole('button', { name: 'Add folder' });

  expect(buttons.length).toBeGreaterThan(0);
  return buttons[0] as HTMLElement;
}

test('browser add uses a local path form, never calls the native picker, and preserves the draft after a failed add', async () => {
  native.isTauri.mockReturnValue(false);
  const addProject = vi.fn().mockRejectedValueOnce(new Error('folder not found')).mockResolvedValue({ id: 'p-new' });
  const pickProjectFolder = vi.fn();
  const config = makeScopedConfig({ pickProjectFolder, addProject }, null);

  render(ResourceScope, {}, { wrapper: Harness, wrapperProps: { config } });

  await fireEvent.click(topAddButton());
  // First click opens the form without touching the store or native picker.
  expect(config.addProject).not.toHaveBeenCalled();
  expect(pickProjectFolder).not.toHaveBeenCalled();

  const path = screen.getByRole('textbox', { name: 'Project folder path' }) as HTMLInputElement;
  const form = path.closest('form') as HTMLFormElement;

  expect(screen.getByText(en['scope.pathHint'])).toBeTruthy();
  await fireEvent.input(path, { target: { value: '/typed/folder' } });
  // The submit button is named "Add folder" too; submit through the form.
  await fireEvent.submit(form);

  await screen.findByRole('alert');
  expect(addProject).toHaveBeenCalledExactlyOnceWith('/typed/folder');
  expect(pickProjectFolder).not.toHaveBeenCalled();
  // Failed add keeps the draft for retry, not just the first form open.
  expect(path.value).toBe('/typed/folder');
  expect(screen.getByRole('textbox', { name: 'Project folder path' })).toBe(path);

  await fireEvent.submit(form);
  await waitFor(() => expect(addProject).toHaveBeenCalledTimes(2));
  expect(addProject).toHaveBeenNthCalledWith(2, '/typed/folder');
});

test('browser add cancel discards the draft and whitespace-only paths never add', async () => {
  native.isTauri.mockReturnValue(false);
  const addProject = vi.fn();
  const config = makeScopedConfig({ addProject }, null);

  render(ResourceScope, {}, { wrapper: Harness, wrapperProps: { config } });
  await fireEvent.click(topAddButton());

  const path = screen.getByRole('textbox', { name: 'Project folder path' }) as HTMLInputElement;

  await fireEvent.input(path, { target: { value: '   ' } });
  await fireEvent.submit(path.closest('form') as HTMLFormElement);
  expect(addProject).not.toHaveBeenCalled();
  expect(path.value).toBe('   ');

  await fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
  expect(screen.queryByRole('textbox', { name: 'Project folder path' })).toBeNull();
  expect(config.addProject).not.toHaveBeenCalled();
});
