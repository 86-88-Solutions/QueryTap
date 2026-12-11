import { mockIPC } from '@tauri-apps/api/mocks';
import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { expect, test } from 'vitest';
import Updates from '../views/settings/Updates.svelte';
import UpdateNotice from './UpdateNotice.svelte';

const available = {
  current: '0.1.0',
  available: {
    version: '0.2.0',
    url: 'https://github.com/86-88-Solutions/QueryTap/releases/tag/v0.2.0',
  },
};

test('shows a notice with a link to the release', async () => {
  const opened: string[] = [];
  mockIPC((cmd, args) => {
    if (cmd === 'check_for_updates') return available;
    if (cmd === 'open_release') opened.push((args as { url: string }).url);
  });
  render(UpdateNotice);
  expect((await screen.findByRole('status')).textContent).toContain('QueryTap 0.2.0 is available');
  await fireEvent.click(screen.getByRole('button', { name: 'View release' }));
  expect(opened).toEqual([available.available.url]);
  await fireEvent.click(screen.getByRole('button', { name: 'Dismiss' }));
  expect(screen.queryByRole('status')).toBeNull();
});

test('stays silent when up to date, switched off or failing', async () => {
  for (const answer of [{ current: '0.1.0', available: null }, null, 'offline']) {
    mockIPC((cmd) => {
      if (cmd !== 'check_for_updates') return;
      if (answer === 'offline') throw 'offline';
      return answer;
    });
    const { unmount } = render(UpdateNotice);
    await new Promise((r) => setTimeout(r, 10));
    expect(screen.queryByRole('status')).toBeNull();
    unmount();
  }
});

test('turns the launch check off and checks by hand', async () => {
  const saved: unknown[] = [];
  const manual: boolean[] = [];
  mockIPC((cmd, args) => {
    if (cmd === 'update_settings') return { checkOnLaunch: true };
    if (cmd === 'set_update_settings') saved.push((args as { settings: unknown }).settings);
    if (cmd === 'check_for_updates') {
      manual.push((args as { manual: boolean }).manual);
      return { current: '0.1.0', available: null };
    }
  });
  render(Updates);
  await fireEvent.click(await screen.findByLabelText(/Check for updates when/));
  await waitFor(() => expect(saved).toEqual([{ checkOnLaunch: false }]));
  await fireEvent.click(screen.getByRole('button', { name: 'Check now' }));
  expect((await screen.findByRole('status')).textContent).toContain('0.1.0 is up to date');
  expect(manual).toEqual([true]);
});

test('reports a failed manual check', async () => {
  mockIPC((cmd) => {
    if (cmd === 'update_settings') return { checkOnLaunch: true };
    if (cmd === 'check_for_updates') throw 'offline';
  });
  render(Updates);
  await fireEvent.click(await screen.findByRole('button', { name: 'Check now' }));
  expect((await screen.findByRole('alert')).textContent).toContain('Could not reach GitHub');
});
