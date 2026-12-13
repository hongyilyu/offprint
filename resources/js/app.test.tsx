import { screen, waitFor, within } from '@testing-library/react';
import { expect, test } from 'vitest';

import { openApp } from './testing/app';
import { AS_OF, fakeServer } from './testing/fake-server';

const star = (title: string) => screen.findByRole('button', { name: new RegExp(`^(Star|Remove star): ${title}`) });
const sidebar = () => within(screen.getByRole('navigation', { name: 'Feeds' }));

test('a signed-out visit asks for a sign-in, refuses a wrong password, then opens the page asked for', async () => {
    fakeServer({ signedIn: false });
    const user = openApp('/feeds/1');

    await user.type(await screen.findByLabelText('Email'), 'alice@example.org');
    await user.type(screen.getByLabelText('Password'), 'wrong');
    await user.click(screen.getByRole('button', { name: 'Sign in' }));
    expect(await screen.findByRole('alert')).toHaveProperty(
        'textContent',
        'These credentials do not match our records.',
    );

    await user.clear(screen.getByLabelText('Password'));
    await user.type(screen.getByLabelText('Password'), 'password');
    await user.click(screen.getByRole('button', { name: 'Sign in' }));

    expect(await screen.findByRole('heading', { level: 1, name: 'Planner Hints' })).toBeTruthy();
});

test('a feed opened by its address shows its articles, its status and the unread counts', async () => {
    fakeServer();
    openApp('/feeds/1');

    expect(await screen.findByRole('link', { name: 'Why the planner ignored your partial index' })).toHaveProperty(
        'href',
        'https://feeds.test/posts/90',
    );
    expect(screen.getByRole('link', { name: 'Reading EXPLAIN output without guessing' })).toBeTruthy();
    expect(screen.queryByText('Week 41: a rye that finally rose')).toBeNull();
    expect(screen.getByText(/^Fetched /)).toBeTruthy();
    expect(sidebar().getByRole('link', { name: 'Planner Hints, 1 unread' }).getAttribute('aria-current')).toBe('page');
    expect(sidebar().getByRole('link', { name: 'All articles, 2 unread' })).toBeTruthy();
    expect(document.title).toBe('Planner Hints - offprint');
});

test('the unread filter in the address lists only unread articles', async () => {
    fakeServer();
    openApp('/feeds/1?show=unread');

    expect(await screen.findByText('Why the planner ignored your partial index')).toBeTruthy();
    expect(screen.queryByText('Reading EXPLAIN output without guessing')).toBeNull();
    expect(screen.getByRole('button', { name: 'Unread 1' }).getAttribute('aria-pressed')).toBe('true');
});

test('a star shows at once, before the server answers', async () => {
    const server = fakeServer();
    const user = openApp('/feeds/1');
    const release = server.holdWrites();

    await user.click(await star('Why the planner'));

    expect((await star('Why the planner')).getAttribute('aria-pressed')).toBe('true');
    expect(server.state.entries[0].is_starred).toBe(false);
    release();
    await waitFor(() => expect(server.state.entries[0].is_starred).toBe(true));
});

test('two quick clicks reach the server in order, so the last one wins there and on screen', async () => {
    const server = fakeServer();
    const user = openApp('/feeds/1');
    const release = server.holdWrites();

    await user.click(await star('Why the planner'));
    await user.click(await star('Why the planner'));
    release();

    await waitFor(() =>
        expect(server.writes().map((write) => write.body)).toEqual([{ starred: true }, { starred: false }]),
    );
    await waitFor(() => expect(server.requests.at(-1)?.path).toBe('/folders'));
    expect((await star('Why the planner')).getAttribute('aria-pressed')).toBe('false');
    expect(server.state.entries[0].is_starred).toBe(false);
});

test('marking an article read lowers its feed, folder and library counts at once', async () => {
    const server = fakeServer();
    const user = openApp('/');
    const release = server.holdWrites();

    await user.click(
        await screen.findByRole('button', { name: 'Mark read: Why the planner ignored your partial index' }),
    );

    expect(sidebar().getByRole('link', { name: 'Planner Hints' })).toBeTruthy();
    expect(sidebar().getByRole('link', { name: 'Systems' })).toBeTruthy();
    expect(sidebar().getByRole('link', { name: 'All articles, 1 unread' })).toBeTruthy();
    release();
    await waitFor(() => expect(server.state.entries[0].is_read).toBe(true));
});

test('a change the server refuses is said in the page and undone', async () => {
    const server = fakeServer();
    const user = openApp('/feeds/1');
    await star('Why the planner');
    server.state.entries = server.state.entries.filter((entry) => entry.id !== 90);

    await user.click(await star('Why the planner'));

    expect(await screen.findByText(/That change wasn't saved\./)).toBeTruthy();
    await waitFor(() => expect(screen.queryByText('Why the planner ignored your partial index')).toBeNull());
});

test('marking a folder read sends the moment its list was read, and its articles show as read', async () => {
    const server = fakeServer();
    const user = openApp('/folders/Systems');

    await user.click(await screen.findByRole('button', { name: 'Mark all read' }));

    await waitFor(() =>
        expect(server.writes()).toMatchObject([{ path: '/stream-reads', body: { folder: 'Systems', cutoff: AS_OF } }]),
    );
    expect(
        await screen.findByRole('button', { name: 'Mark unread: Why the planner ignored your partial index' }),
    ).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Mark all read' })).toHaveProperty('disabled', true);
});

test("subscribing shows the server's refusal, then opens the new feed in its new folder", async () => {
    fakeServer();
    const user = openApp('/');

    await user.click(await screen.findByRole('button', { name: 'Subscribe to a feed' }));
    const dialog = within(await screen.findByRole('dialog', { name: 'Subscribe to a feed' }));
    await user.type(dialog.getByLabelText('Feed address'), 'nope');
    await user.click(dialog.getByRole('button', { name: 'Subscribe' }));
    expect(await dialog.findByRole('alert')).toHaveProperty('textContent', expect.stringContaining('public web'));

    await user.clear(dialog.getByLabelText('Feed address'));
    await user.type(dialog.getByLabelText('Feed address'), 'https://feeds.test/new.xml');
    await user.type(dialog.getByRole('combobox', { name: /Folder/ }), 'Fresh');
    await user.click(dialog.getByRole('button', { name: 'Subscribe' }));

    expect(await screen.findByRole('heading', { level: 1, name: 'https://feeds.test/new.xml' })).toBeTruthy();
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(sidebar().getByRole('link', { name: 'Fresh' })).toBeTruthy();
    expect(screen.getByText('Waiting for the first fetch.')).toBeTruthy();
});

test('a feed can be renamed and moved out of its folder from its settings', async () => {
    const server = fakeServer();
    const user = openApp('/feeds/1');

    await user.click(await screen.findByRole('button', { name: 'Feed settings' }));
    const dialog = within(await screen.findByRole('dialog', { name: 'Feed settings' }));
    expect(dialog.getByRole('button', { name: 'Save changes' })).toHaveProperty('disabled', true);
    await user.clear(dialog.getByLabelText('Name'));
    await user.type(dialog.getByLabelText('Name'), 'Planner notes');
    await user.clear(dialog.getByRole('combobox', { name: 'Folder' }));
    await user.click(dialog.getByRole('button', { name: 'Save changes' }));

    expect(await screen.findByRole('heading', { level: 1, name: 'Planner notes' })).toBeTruthy();
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(server.writes()).toMatchObject([
        { path: '/subscriptions/1', body: { title: 'Planner notes', folder: null } },
    ]);
});

test('unsubscribing asks first, then returns to all articles without the feed', async () => {
    const server = fakeServer();
    const user = openApp('/feeds/1');

    await user.click(await screen.findByRole('button', { name: 'Feed settings' }));
    const dialog = within(await screen.findByRole('dialog', { name: 'Feed settings' }));
    await user.click(dialog.getByRole('button', { name: 'Unsubscribe' }));
    expect(server.writes()).toEqual([]);
    await user.click(dialog.getByRole('button', { name: 'Unsubscribe' }));

    expect(await screen.findByRole('heading', { level: 1, name: 'All articles' })).toBeTruthy();
    await waitFor(() => expect(sidebar().queryByRole('link', { name: /^Planner Hints/ })).toBeNull());
});

test('renaming a folder opens it at its new name', async () => {
    fakeServer();
    const user = openApp('/folders/Systems');

    await user.click(await screen.findByRole('button', { name: 'Folder settings' }));
    const dialog = within(await screen.findByRole('dialog', { name: 'Folder settings' }));
    await user.clear(dialog.getByLabelText('Name'));
    await user.type(dialog.getByLabelText('Name'), 'Databases');
    await user.click(dialog.getByRole('button', { name: 'Rename folder' }));

    expect(await screen.findByRole('heading', { level: 1, name: 'Databases' })).toBeTruthy();
    expect(await screen.findByText('Why the planner ignored your partial index')).toBeTruthy();
    expect(sidebar().queryByRole('link', { name: /^Systems/ })).toBeNull();
});

test('a failing feed is named on the front page with its reason, and can be fetched again from there', async () => {
    const server = fakeServer();
    const user = openApp('/');

    const failing = within(await screen.findByRole('region', { name: 'Failing feeds' }));
    expect(failing.getByText(/The address answered 404 Not Found\. Failing since/)).toBeTruthy();
    await user.click(failing.getByRole('button', { name: 'Try Small Tools Journal again' }));

    await waitFor(() => expect(server.writes()).toMatchObject([{ path: '/subscriptions/3/refresh' }]));
    await waitFor(() => expect(screen.queryByRole('region', { name: 'Failing feeds' })).toBeNull());
});

test('an address for a feed the account lacks says so', async () => {
    fakeServer();
    openApp('/feeds/999');

    expect(await screen.findByRole('heading', { level: 1, name: "You don't follow this feed" })).toBeTruthy();
});

test('when the session ends elsewhere, the next change returns to the sign-in page', async () => {
    const server = fakeServer();
    const user = openApp('/feeds/1');
    await star('Why the planner');
    server.state.signedIn = false;

    await user.click(await star('Why the planner'));

    expect(await screen.findByLabelText('Email')).toBeTruthy();
    expect(screen.queryByText('Why the planner ignored your partial index')).toBeNull();
});

test('signing out returns to the sign-in page', async () => {
    const server = fakeServer();
    const user = openApp('/');

    await user.click(await screen.findByRole('button', { name: 'Sign out' }));

    expect(await screen.findByLabelText('Email')).toBeTruthy();
    expect(server.state.signedIn).toBe(false);
});
