import { screen, waitFor } from '@testing-library/react';
import { expect, test } from 'vitest';

import { openApp } from './testing/app';
import { AS_OF, fakeServer } from './testing/fake-server';
import { dialog, EXPLAIN, heading, PLANNER, RYE, sidebar, star, starred, unavailable } from './testing/page';

test('a star shows at once, before the server answers', async () => {
    const server = fakeServer();
    const { user } = openApp('/feeds/1');
    const release = server.hold();

    await user.click(await star());

    expect(await starred()).toBe(true);
    expect(server.state.entries[0].is_starred).toBe(false);
    release();
    await waitFor(() => expect(server.state.entries[0].is_starred).toBe(true));
    expect(await starred()).toBe(true);
});

test('a second click waits for the first to be answered, so the last one wins on the server and on screen', async () => {
    const server = fakeServer();
    const { user } = openApp('/feeds/1');
    const release = server.hold();

    await user.click(await star());
    await user.click(await star());
    expect(server.writes()).toMatchObject([{ body: { starred: true } }]);
    expect(await starred()).toBe(false);
    release();

    await waitFor(() =>
        expect(server.writes()).toMatchObject([{ body: { starred: true } }, { body: { starred: false } }]),
    );
    await waitFor(() => expect(unavailable('Mark all read')).toBe(false));
    expect(await starred()).toBe(false);
    expect(server.state.entries[0].is_starred).toBe(false);
});

test("a fetch now made while a change is on its way shows the server's count", async () => {
    const server = fakeServer();
    const { user } = openApp('/feeds/1');
    // The server has made the change, and its answer is still on the way.
    const release = server.hold('PATCH /entries/:id/state', { seen: true });
    await user.click(await screen.findByRole('button', { name: `Mark unread: ${EXPLAIN}` }));
    await waitFor(() => expect(server.state.entries[2].is_read).toBe(false));

    await user.click(screen.getByRole('button', { name: 'Feed settings' }));
    const form = await dialog('Feed settings');
    await user.click(form.getByRole('button', { name: 'Fetch now' }));
    await waitFor(() => expect(server.writes().at(-1)?.path).toBe('/subscriptions/1/refresh'));
    await user.keyboard('{Escape}');
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    await new Promise((resolve) => setTimeout(resolve, 50));

    expect(sidebar().getByRole('link', { name: 'Planner Hints, 2 unread' })).toBeTruthy();
    release();
});

test('marking an article unread raises its counts', async () => {
    const server = fakeServer();
    const { user } = openApp('/feeds/1');

    await user.click(await screen.findByRole('button', { name: `Mark unread: ${EXPLAIN}` }));

    expect(await sidebar().findByRole('link', { name: 'Planner Hints, 2 unread' })).toBeTruthy();
    await waitFor(() => expect(server.writes()).toMatchObject([{ body: { read: false } }]));
});

test('an article marked read shows read on a page that was asked for before the server answered', async () => {
    const server = fakeServer();
    const { user } = openApp('/');
    const answerChange = server.hold('PATCH /entries/:id/state');
    await user.click(await screen.findByRole('button', { name: `Mark read: ${PLANNER}` }));

    const answerList = server.hold('GET /entries', { seen: true });
    await user.click(sidebar().getByRole('link', { name: /^Planner Hints/ }));
    await waitFor(() => expect(server.requests.at(-1)?.path).toBe('/entries?feed=1'));
    answerChange();
    await waitFor(() => expect(server.state.entries[0].is_read).toBe(true));
    // The page is read again because it was asked for while the change was on its way. Until that lands,
    // the answer is what the row shows.
    const reread = server.hold('GET /entries');
    answerList();

    expect(await screen.findByText(EXPLAIN)).toBeTruthy();
    expect(screen.getByRole('button', { name: `Mark unread: ${PLANNER}` })).toBeTruthy();
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(screen.getByRole('button', { name: `Mark unread: ${PLANNER}` })).toBeTruthy();
    reread();
});

test('an article starred on one page is on the starred page when it is opened again', async () => {
    const server = fakeServer();
    const { user } = openApp('/starred');
    expect(await screen.findByText(RYE)).toBeTruthy();
    await user.click(sidebar().getByRole('link', { name: 'Planner Hints, 1 unread' }));

    await user.click(await star());
    await waitFor(() => expect(server.state.entries[0].is_starred).toBe(true));
    await user.click(sidebar().getByRole('link', { name: 'Starred' }));

    expect(await screen.findByText(PLANNER)).toBeTruthy();
});

test('a list read after a change was confirmed shows what the server holds now', async () => {
    const server = fakeServer();
    const { user } = openApp('/feeds/1');
    await user.click(await screen.findByRole('button', { name: `Mark read: ${PLANNER}` }));
    await waitFor(() => expect(server.state.entries[0].is_read).toBe(true));
    await screen.findByRole('button', { name: `Mark unread: ${PLANNER}` });

    // Marked unread again in a native reader.
    server.state.entries[0].is_read = false;
    await user.click(screen.getByRole('button', { name: 'Unread' }));

    expect(await screen.findByRole('button', { name: `Mark read: ${PLANNER}` })).toBeTruthy();
});

test('a list opened while a change is on its way is read again once the change is answered', async () => {
    const server = fakeServer();
    const { user } = openApp('/feeds/1');
    const answer = server.hold('PATCH /entries/:id/state');
    await user.click(await star());

    await user.click(sidebar().getByRole('link', { name: 'Starred' }));
    expect(await screen.findByText(RYE)).toBeTruthy();
    expect(screen.queryByText(PLANNER)).toBeNull();
    answer();

    expect(await screen.findByText(PLANNER)).toBeTruthy();
});

test('older articles being loaded on a list that is read again for an answered change still arrive', async () => {
    const server = fakeServer({ pageSize: 1 });
    const { user } = openApp('/feeds/1');
    await screen.findByText(PLANNER);
    await user.click(screen.getByRole('button', { name: 'Show older articles' }));
    await screen.findByText(EXPLAIN);
    const answer = server.hold('PATCH /entries/:id/state');
    await user.click(await star(EXPLAIN));

    // All articles opens on its newest article, so it doesn't hold the one that was starred.
    await user.click(sidebar().getByRole('link', { name: /^All articles/ }));
    await screen.findByRole('button', { name: 'Show older articles' });
    const older = server.hold('GET /entries');
    await user.click(screen.getByRole('button', { name: 'Show older articles' }));
    await waitFor(() => expect(server.requests.at(-1)?.path).toBe('/entries?after=90'));
    answer();
    await waitFor(() => expect(server.state.entries[2].is_starred).toBe(true));
    await new Promise((resolve) => setTimeout(resolve, 50));
    older();

    expect(await screen.findByText(RYE)).toBeTruthy();
});

test('a list shown from before a change was made, and not where the click was, is read again when it is answered', async () => {
    const server = fakeServer();
    const { user } = openApp('/starred');
    await screen.findByText(RYE);
    await user.click(sidebar().getByRole('link', { name: 'Planner Hints, 1 unread' }));
    const answer = server.hold('PATCH /entries/:id/state');
    await user.click(await star());

    // Starred is shown as it was read before the star was made.
    await user.click(sidebar().getByRole('link', { name: 'Starred' }));
    await screen.findByText(RYE);
    expect(screen.queryByText(PLANNER)).toBeNull();
    answer();

    expect(await screen.findByText(PLANNER)).toBeTruthy();
});

test('a row marked read in the unread-only list stays where the click was', async () => {
    const server = fakeServer();
    const { user } = openApp('/feeds/1?show=unread');

    await user.click(await screen.findByRole('button', { name: `Mark read: ${PLANNER}` }));
    await waitFor(() => expect(server.state.entries[0].is_read).toBe(true));
    await new Promise((resolve) => setTimeout(resolve, 80));

    expect(screen.getByRole('button', { name: `Mark unread: ${PLANNER}` })).toBeTruthy();
});

test('a list opened while a change was on its way, and read before the server had it, is read again at the answer', async () => {
    const server = fakeServer();
    const { user } = openApp('/feeds/1?show=unread');
    const answer = server.hold('PATCH /entries/:id/state');
    await user.click(await screen.findByRole('button', { name: `Mark read: ${PLANNER}` }));

    // All articles, still showing unread only, holds the article because the server has yet to see the change.
    await user.click(sidebar().getByRole('link', { name: /^All articles/ }));
    expect(await heading('All articles')).toBeTruthy();
    expect(await screen.findByText(PLANNER)).toBeTruthy();
    answer();

    await waitFor(() => expect(screen.queryByText(PLANNER)).toBeNull());
});

test('a row that goes while the keyboard is on it hands the keyboard to the articles', async () => {
    const server = fakeServer();
    const { user } = openApp('/feeds/1?show=unread');
    const answer = server.hold('PATCH /entries/:id/state');
    await user.click(await screen.findByRole('button', { name: `Mark read: ${PLANNER}` }));
    await user.click(sidebar().getByRole('link', { name: /^All articles/ }));
    expect(await heading('All articles')).toBeTruthy();
    (await star()).focus();
    answer();
    await waitFor(() => expect(screen.queryByText(PLANNER)).toBeNull());

    expect(document.activeElement).toBe(screen.getByRole('main'));
});

test('a change refused because its article is gone reads the list again', async () => {
    const server = fakeServer();
    const { user } = openApp('/feeds/1');
    await screen.findByText(PLANNER);
    server.state.entries = server.state.entries.filter((entry) => entry.id !== 90);

    await user.click(await star());

    await waitFor(() => expect(screen.queryByText(PLANNER)).toBeNull());
});

test("the starred page's unread count follows a change at once", async () => {
    const server = fakeServer();
    const { user } = openApp('/starred');
    expect(await screen.findByRole('button', { name: 'Unread 1' })).toBeTruthy();
    const release = server.hold();

    await user.click(screen.getByRole('button', { name: `Mark read: ${RYE}` }));

    expect(screen.getByRole('button', { name: 'Unread' })).toBeTruthy();
    release();
});

test("two changes answered together are followed by a read of the server's counts", async () => {
    const server = fakeServer();
    const { user } = openApp('/');
    const release = server.hold();
    await user.click(await screen.findByRole('button', { name: `Mark read: ${PLANNER}` }));
    await user.click(screen.getByRole('button', { name: `Mark read: ${RYE}` }));
    release();

    await waitFor(() => {
        const sent = server.requests.map((request) => `${request.method} ${request.path}`);
        expect(sent.lastIndexOf('GET /subscriptions')).toBeGreaterThan(sent.lastIndexOf('PATCH /entries/80/state'));
        expect(sent.lastIndexOf('GET /subscriptions')).toBeGreaterThan(sent.lastIndexOf('PATCH /entries/90/state'));
    });
});

test('a change the server refuses is said in the page, the row goes back, and the counts stay', async () => {
    const server = fakeServer();
    const { user } = openApp('/feeds/1');
    await star();
    server.refuse('PATCH /entries/:id/state', 500);

    await user.click(screen.getByRole('button', { name: `Mark read: ${PLANNER}` }));

    expect(await screen.findByText(/That change wasn't saved\./)).toBeTruthy();
    expect(await screen.findByRole('button', { name: `Mark read: ${PLANNER}` })).toBeTruthy();
    expect(await sidebar().findByRole('link', { name: 'Planner Hints, 1 unread' })).toBeTruthy();
    expect(sidebar().getByRole('link', { name: 'Systems, 1 unread' })).toBeTruthy();

    await user.click(screen.getByRole('button', { name: 'Dismiss' }));
    expect(screen.queryByText(/That change wasn't saved\./)).toBeNull();
    expect(document.activeElement).toBe(screen.getByRole('main'));
});

test('marking a folder read sends the moment its list was read, and its articles show as read', async () => {
    const server = fakeServer();
    const { user } = openApp('/folders/Systems');

    await user.click(await screen.findByRole('button', { name: 'Mark all read' }));

    expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Mark all read' }));
    await waitFor(() =>
        expect(server.writes()).toMatchObject([{ path: '/stream-reads', body: { folder: 'Systems', cutoff: AS_OF } }]),
    );
    expect(await screen.findByRole('button', { name: `Mark unread: ${PLANNER}` })).toBeTruthy();
    expect(unavailable('Mark all read')).toBe(true);
});

test('marking all articles read names the whole account', async () => {
    const server = fakeServer();
    const { user } = openApp('/');

    await user.click(await screen.findByRole('button', { name: 'Mark all read' }));

    await waitFor(() =>
        expect(server.writes()).toMatchObject([{ path: '/stream-reads', body: { all: true, cutoff: AS_OF } }]),
    );
    expect(await screen.findByRole('button', { name: `Mark unread: ${RYE}` })).toBeTruthy();
});

test('a star clicked right after marking all read does not bring the unread articles back', async () => {
    const server = fakeServer();
    const { user } = openApp('/folders/Systems');

    await user.click(await screen.findByRole('button', { name: 'Mark all read' }));
    await screen.findByRole('button', { name: `Mark unread: ${PLANNER}` });
    await user.click(await star());

    await waitFor(() => expect(server.state.entries[0].is_starred).toBe(true));
    expect(screen.getByRole('button', { name: `Mark unread: ${PLANNER}` })).toBeTruthy();
    expect(screen.queryByRole('button', { name: `Mark read: ${PLANNER}` })).toBeNull();
});
