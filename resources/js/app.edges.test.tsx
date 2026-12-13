import { screen, waitFor } from '@testing-library/react';
import { expect, test, vi } from 'vitest';

import { applyStoredAccent } from './accent';
import { openApp } from './testing/app';
import { fakeServer } from './testing/fake-server';
import { dialog, heading, sidebar } from './testing/page';

test('the reader setup names this server and the account, and Escape closes it back to its button', async () => {
    fakeServer();
    const { user } = openApp('/');

    await user.click(await screen.findByRole('button', { name: 'Set up a reader' }));
    const setup = await dialog('Set up a reader');
    expect(setup.getByText(window.location.origin)).toBeTruthy();
    expect(setup.getByText('alice@example.org')).toBeTruthy();

    await user.keyboard('{Escape}');

    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Set up a reader' })));
});

test('an accent is applied when chosen and again the next time the page opens', async () => {
    fakeServer();
    const { user } = openApp('/');

    await user.click(await screen.findByRole('button', { name: 'Green accent' }));

    expect(document.documentElement.dataset.theme).toBe('green');
    expect(screen.getByRole('button', { name: 'Green accent' }).getAttribute('aria-pressed')).toBe('true');
    expect(window.localStorage.getItem('offprint-accent')).toBe('green');

    delete document.documentElement.dataset.theme;
    applyStoredAccent();
    expect(document.documentElement.dataset.theme).toBe('green');
});

test('an accent chosen in a browser that refuses storage is worn for the visit', async () => {
    fakeServer();
    vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
        throw new DOMException('The quota has been exceeded.', 'QuotaExceededError');
    });
    // Worn since an earlier choice that couldn't be stored.
    document.documentElement.dataset.theme = 'orange';
    const { user } = openApp('/');
    expect((await screen.findByRole('button', { name: 'Orange accent' })).getAttribute('aria-pressed')).toBe('true');

    await user.click(screen.getByRole('button', { name: 'Green accent' }));

    expect(document.documentElement.dataset.theme).toBe('green');
    expect(screen.getByRole('button', { name: 'Green accent' }).getAttribute('aria-pressed')).toBe('true');
});

test('a browser that refuses storage still gets the default accent', () => {
    vi.spyOn(Storage.prototype, 'getItem').mockImplementation(() => {
        throw new DOMException('The operation is insecure.', 'SecurityError');
    });

    applyStoredAccent();

    expect(document.documentElement.dataset.theme).toBe('blue');
});

test('following a sidebar link moves the keyboard to the articles', async () => {
    fakeServer();
    const { user } = openApp('/');
    await heading('All articles');

    await user.click(sidebar().getByRole('link', { name: 'Planner Hints, 1 unread' }));

    expect(await heading('Planner Hints')).toBeTruthy();
    expect(document.activeElement).toBe(screen.getByRole('main'));
});

test('the phone menu opens the feeds, and following one closes it', async () => {
    fakeServer();
    const { user } = openApp('/');
    await heading('All articles');
    const menu = screen.getByRole('button', { name: 'Menu' });
    expect(menu.getAttribute('aria-expanded')).toBe('false');

    await user.click(menu);
    expect(menu.getAttribute('aria-expanded')).toBe('true');
    await user.click(sidebar().getByRole('link', { name: 'Planner Hints, 1 unread' }));

    expect(menu.getAttribute('aria-expanded')).toBe('false');
});
