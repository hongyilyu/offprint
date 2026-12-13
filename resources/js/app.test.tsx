import { screen, waitFor, within } from '@testing-library/react';
import { expect, test, vi } from 'vitest';

import { applyStoredAccent } from './accent';
import { openApp } from './testing/app';
import { AS_OF, fakeServer } from './testing/fake-server';

const PLANNER = 'Why the planner ignored your partial index';
const RYE = 'Week 41: a rye that finally rose';
const EXPLAIN = 'Reading EXPLAIN output without guessing';
const star = (title = PLANNER) => screen.findByRole('button', { name: `Star: ${title}` });
const starred = async (title = PLANNER) => (await star(title)).getAttribute('aria-pressed') === 'true';
const sidebar = () => within(screen.getByRole('navigation', { name: 'Feeds' }));
const heading = (name: string) => screen.findByRole('heading', { level: 1, name });
const dialog = async (name: string) => within(await screen.findByRole('dialog', { name }));
const unavailable = (name: string) => screen.getByRole('button', { name }).getAttribute('aria-disabled') === 'true';
const BOB = { id: 2, name: 'Bob', email: 'bob@example.org' };

// Signing in and out

test('a signed-out visit asks for a sign-in, refuses a wrong password, then opens the page asked for', async () => {
    fakeServer({ signedIn: false });
    const { user } = openApp('/feeds/1');

    await user.type(await screen.findByLabelText('Email'), 'alice@example.org');
    await user.type(screen.getByLabelText('Password'), 'wrong');
    await user.click(screen.getByRole('button', { name: 'Sign in' }));
    expect(await screen.findByRole('alert')).toHaveProperty(
        'textContent',
        'These credentials do not match our records.',
    );
    expect(screen.getByLabelText('Email').getAttribute('aria-invalid')).toBe('true');

    await user.clear(screen.getByLabelText('Password'));
    await user.type(screen.getByLabelText('Password'), 'password');
    await user.click(screen.getByRole('button', { name: 'Sign in' }));

    expect(await heading('Planner Hints')).toBeTruthy();
});

test('signing out returns to the sign-in page', async () => {
    const server = fakeServer();
    const { user } = openApp('/');

    await user.click(await screen.findByRole('button', { name: 'Sign out' }));

    expect(await screen.findByLabelText('Email')).toBeTruthy();
    expect(server.state.signedIn).toBe(false);
});

test('when the session ends elsewhere, the next change goes to sign-in and remembers the page', async () => {
    const server = fakeServer();
    const { user, address } = openApp('/feeds/1');
    await star();
    server.state.signedIn = false;

    await user.click(await star());

    expect(await screen.findByLabelText('Email')).toBeTruthy();
    expect(screen.queryByText(PLANNER)).toBeNull();
    expect(address()).toBe('/app/login?redirect=%2Ffeeds%2F1');
});

test('a write refused for a stale token asks who is signed in, and goes to sign-in if nobody is', async () => {
    const server = fakeServer();
    const { user } = openApp('/feeds/1');
    await star();
    server.refuse('PATCH /entries/:id/state', 403);
    // Only the question "who is signed in" says the session ended. Every list still answers.
    server.refuse('GET /session', 401);

    await user.click(await star());

    expect(await screen.findByLabelText('Email')).toBeTruthy();
});

test('every request names the account the page is drawn for, and signing in names none', async () => {
    const server = fakeServer({ signedIn: false });
    const { user } = openApp('/feeds/1');
    await user.type(await screen.findByLabelText('Email'), 'alice@example.org');
    await user.type(screen.getByLabelText('Password'), 'password');
    await user.click(screen.getByRole('button', { name: 'Sign in' }));
    await user.click(await star());
    await waitFor(() => expect(server.state.entries[0].is_starred).toBe(true));

    const signIn = server.requests.findIndex((request) => request.method === 'POST' && request.path === '/session');
    expect(new Set(server.requests.slice(0, signIn + 1).map((request) => request.madeFor))).toEqual(new Set([null]));
    expect(new Set(server.requests.slice(signIn + 1).map((request) => request.madeFor))).toEqual(new Set(['1']));
});

test('when another account signs in from another tab, the page starts over when it is shown again', async () => {
    const server = fakeServer();
    const { reload } = openApp('/feeds/1');
    expect(await screen.findByText(PLANNER)).toBeTruthy();

    window.dispatchEvent(new Event('visibilitychange'));
    await waitFor(() => expect(server.requests.filter((request) => request.path === '/session')).toHaveLength(2));
    expect(reload).not.toHaveBeenCalled();

    server.state.user = BOB;
    window.dispatchEvent(new Event('visibilitychange'));

    await waitFor(() => expect(reload).toHaveBeenCalled());
});

test('a change made after another account signed in is refused, and the page starts over', async () => {
    const server = fakeServer();
    const { user, reload } = openApp('/feeds/1');
    await star();
    server.state.user = BOB;

    await user.click(await star());

    await waitFor(() => expect(reload).toHaveBeenCalled());
    expect(server.state.entries[0].is_starred).toBe(false);
});

test('once another account is found signed in, a change still waiting to be sent is never sent', async () => {
    const server = fakeServer();
    const { user, reload } = openApp('/feeds/1');
    const release = server.hold();
    await user.click(await star());
    await user.click(await star());
    server.state.user = BOB;
    release();

    await waitFor(() => expect(reload).toHaveBeenCalled());
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(server.writes()).toHaveLength(1);
    expect(server.state.entries[0].is_starred).toBe(false);
});

test('a failure to load at all offers a retry that loads the page', async () => {
    const server = fakeServer();
    const allow = server.refuse('GET /session', 400);
    const { user } = openApp('/');
    expect(await heading("offprint couldn't load")).toBeTruthy();

    allow();
    const answer = server.hold('GET /session');
    await user.click(screen.getByRole('button', { name: 'Try again' }));
    const trying = await screen.findByRole('button', { name: 'Trying again' });
    expect(trying.getAttribute('aria-disabled')).toBe('true');
    expect(document.activeElement).toBe(trying);
    answer();

    expect(await heading('All articles')).toBeTruthy();
});

// The sidebar and the pages

test('the sidebar lists feeds without a folder first, then folders, and says what is failing and unread', async () => {
    fakeServer();
    const { user } = openApp('/');
    await heading('All articles');

    const names = sidebar()
        .getAllByRole('link')
        .map((link) => link.getAttribute('aria-label'));
    expect(names).toEqual([
        'All articles, 2 unread',
        'Starred',
        'A Year of Bread, 1 unread',
        'Empty',
        'Systems, 1 unread',
        'Planner Hints, 1 unread',
        'Small Tools Journal, failing',
    ]);

    await user.click(sidebar().getByRole('button', { name: 'Systems folder' }));
    expect(sidebar().queryByRole('link', { name: /^Planner Hints/ })).toBeNull();
    expect(sidebar().getByRole('button', { name: 'Systems folder' }).getAttribute('aria-expanded')).toBe('false');
});

test('a feed opened by its address shows its articles, its status and its place in the sidebar', async () => {
    fakeServer();
    openApp('/feeds/1');

    expect(await screen.findByRole('link', { name: PLANNER })).toHaveProperty('href', 'https://feeds.test/posts/90');
    expect(screen.getByRole('link', { name: EXPLAIN })).toBeTruthy();
    expect(screen.queryByText(RYE)).toBeNull();
    expect(screen.getByText(/^Fetched /)).toBeTruthy();
    expect(sidebar().getByRole('link', { name: 'Planner Hints, 1 unread' }).getAttribute('aria-current')).toBe('page');
    expect(document.title).toBe('Planner Hints - offprint');
});

test('the starred page lists only starred articles and names their feeds', async () => {
    fakeServer();
    openApp('/starred');

    expect(await screen.findByRole('link', { name: RYE })).toBeTruthy();
    expect(screen.getByText('A Year of Bread', { selector: 'p span' })).toBeTruthy();
    expect(screen.queryByText(PLANNER)).toBeNull();
});

test('choosing Unread puts the choice in the address, and an address with it lists only unread articles', async () => {
    fakeServer();
    const { user, address } = openApp('/feeds/1');

    await user.click(await screen.findByRole('button', { name: 'Unread 1' }));

    await waitFor(() => expect(address()).toBe('/app/feeds/1?show=unread'));
    await waitFor(() => expect(screen.queryByText(EXPLAIN)).toBeNull());
    expect(screen.getByText(PLANNER)).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Unread 1' }).getAttribute('aria-pressed')).toBe('true');
});

test('older articles load on request and join the list', async () => {
    fakeServer({ pageSize: 1 });
    const { user } = openApp('/feeds/1');
    expect(await screen.findByText(PLANNER)).toBeTruthy();
    expect(screen.queryByText(EXPLAIN)).toBeNull();

    await user.click(screen.getByRole('button', { name: 'Show older articles' }));

    expect(await screen.findByText(EXPLAIN)).toBeTruthy();
    expect(screen.getByText(PLANNER)).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Show older articles' })).toBeNull();
    await waitFor(() => expect(document.activeElement).toBe(screen.getByRole('main')));
});

test('when older articles fail to load, the ones already shown stay and the failure is said', async () => {
    const server = fakeServer({ pageSize: 1 });
    const { user } = openApp('/feeds/1');
    await screen.findByText(PLANNER);
    server.refuse('GET /entries', 400);

    await user.click(screen.getByRole('button', { name: 'Show older articles' }));

    expect(await screen.findByText(/The older articles couldn't load\./)).toBeTruthy();
    expect(screen.getByText(PLANNER)).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Show older articles' })).toBeTruthy();
});

test('an article starred while older articles load keeps its star, and the older articles arrive', async () => {
    const server = fakeServer({ pageSize: 1 });
    const { user } = openApp('/feeds/1');
    await screen.findByText(PLANNER);
    const release = server.hold('GET /entries');

    await user.click(screen.getByRole('button', { name: 'Show older articles' }));
    await user.click(await star());
    await waitFor(() => expect(server.state.entries[0].is_starred).toBe(true));
    release();

    expect(await screen.findByText(EXPLAIN)).toBeTruthy();
    expect(await starred()).toBe(true);
});

test('marking all read while older articles load keeps them, and the whole list ends up read', async () => {
    const server = fakeServer({ pageSize: 1 });
    const { user } = openApp('/feeds/1');
    await screen.findByText(PLANNER);
    const release = server.hold('GET /entries', { seen: true });

    await user.click(screen.getByRole('button', { name: 'Show older articles' }));
    await user.click(screen.getByRole('button', { name: 'Mark all read' }));
    await waitFor(() => expect(server.state.entries[0].is_read).toBe(true));
    release();

    expect(await screen.findByText(EXPLAIN)).toBeTruthy();
    expect(await screen.findByRole('button', { name: `Mark unread: ${PLANNER}` })).toBeTruthy();
});

test('when older articles fail to load after marking all read, the list is read again and shows read', async () => {
    const server = fakeServer({ pageSize: 1 });
    const { user } = openApp('/feeds/1');
    await screen.findByText(PLANNER);
    const release = server.hold('GET /entries');

    await user.click(screen.getByRole('button', { name: 'Show older articles' }));
    await user.click(screen.getByRole('button', { name: 'Mark all read' }));
    await waitFor(() => expect(server.state.entries[0].is_read).toBe(true));
    server.refuse('GET /entries', 400, 1);
    release();

    expect(await screen.findByRole('button', { name: `Mark unread: ${PLANNER}` })).toBeTruthy();
});

test('a list that keeps failing after marking all read is asked for once more, not forever', async () => {
    const server = fakeServer({ pageSize: 1 });
    const { user } = openApp('/feeds/1');
    await screen.findByText(PLANNER);
    const release = server.hold('GET /entries');

    await user.click(screen.getByRole('button', { name: 'Show older articles' }));
    await user.click(screen.getByRole('button', { name: 'Mark all read' }));
    await waitFor(() => expect(server.state.entries[0].is_read).toBe(true));
    const before = server.requests.length;
    server.refuse('GET /entries', 400);
    release();

    expect(await screen.findByText(/This list may be out of date\. Refused with 400\./)).toBeTruthy();
    await new Promise((resolve) => setTimeout(resolve, 100));
    expect(server.requests.slice(before).filter((request) => request.path.startsWith('/entries'))).toHaveLength(1);

    server.refuse('GET /entries', 400, 0);
    await user.click(screen.getByRole('button', { name: 'Read it again' }));
    expect(await screen.findByRole('button', { name: `Mark unread: ${PLANNER}` })).toBeTruthy();
    expect(screen.queryByText(/This list may be out of date\./)).toBeNull();
});

test('the unread list says so when everything is read', async () => {
    const server = fakeServer();
    for (const entry of server.state.entries) entry.is_read = true;
    openApp('/?show=unread');

    expect(await screen.findByText('Everything here is read.')).toBeTruthy();
});

test('when the feeds fail to load, the page says so where the articles would be and can try again', async () => {
    const server = fakeServer();
    const allow = server.refuse('GET /subscriptions', 400);
    const { user } = openApp('/');
    const main = within(await screen.findByRole('main'));
    expect(await main.findByText("Your feeds couldn't load. Refused with 400.")).toBeTruthy();
    expect(screen.getAllByRole('alert')).toHaveLength(1);

    allow();
    await user.click(main.getByRole('button', { name: 'Try again' }));

    expect(await heading('All articles')).toBeTruthy();
});

test('an address for a feed the account lacks says so', async () => {
    fakeServer();
    openApp('/feeds/999');

    expect(await heading("This isn't in your library")).toBeTruthy();
});

test('an article whose address is not a web page is listed without a link', async () => {
    const server = fakeServer();
    server.state.entries[0].url = 'javascript:alert(1)';
    openApp('/feeds/1');

    expect(await screen.findByText(PLANNER)).toBeTruthy();
    expect(screen.queryByRole('link', { name: PLANNER })).toBeNull();
});

// Read and starred state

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

test('marking an article read lowers its feed, folder and library counts at once', async () => {
    const server = fakeServer();
    const { user } = openApp('/');
    const release = server.hold();

    await user.click(await screen.findByRole('button', { name: `Mark read: ${PLANNER}` }));

    expect(await sidebar().findByRole('link', { name: 'Planner Hints' })).toBeTruthy();
    expect(sidebar().getByRole('link', { name: 'Systems' })).toBeTruthy();
    expect(sidebar().getByRole('link', { name: 'All articles, 1 unread' })).toBeTruthy();
    release();
    await waitFor(() => expect(server.state.entries[0].is_read).toBe(true));
});

test('a count moved by a change still on its way is not moved again by a re-read of the feeds', async () => {
    const server = fakeServer();
    const { user } = openApp('/feeds/1');
    // The server has made the change, and its answer is still on the way.
    const release = server.hold('PATCH /entries/:id/state', { seen: true });
    await user.click(await screen.findByRole('button', { name: `Mark unread: ${EXPLAIN}` }));
    await waitFor(() => expect(server.state.entries[2].is_read).toBe(false));

    await user.click(screen.getByRole('button', { name: 'Feed settings' }));
    const form = await dialog('Feed settings');
    await user.type(form.getByLabelText('Name'), ' notes');
    await user.click(form.getByRole('button', { name: 'Save changes' }));
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());

    // The rename shows the feeds were read again. The counts are the point: 2, not 3, on the feed and its folder.
    expect(await sidebar().findByRole('link', { name: 'Planner Hints notes, 2 unread' })).toBeTruthy();
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(sidebar().getByRole('link', { name: 'Planner Hints notes, 2 unread' })).toBeTruthy();
    expect(sidebar().getByRole('link', { name: 'Systems, 2 unread' })).toBeTruthy();
    release();
    await waitFor(() => expect(server.requests.at(-1)?.path).toMatch(/^\/(subscriptions|folders)$/));
    expect(sidebar().getByRole('link', { name: 'Planner Hints notes, 2 unread' })).toBeTruthy();
});

test("a fetch now made while a change is on its way doesn't count the change twice", async () => {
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

test("a confirmed change keeps its count while the server's counts are read again", async () => {
    const server = fakeServer();
    const { user } = openApp('/feeds/1');
    await star();
    const feeds = server.hold('GET /subscriptions');
    const folders = server.hold('GET /folders');

    await user.click(screen.getByRole('button', { name: `Mark read: ${PLANNER}` }));
    await waitFor(() => expect(server.requests.at(-1)?.method).toBe('GET'));

    expect(sidebar().getByRole('link', { name: 'Planner Hints' })).toBeTruthy();
    expect(sidebar().getByRole('link', { name: 'Systems' })).toBeTruthy();
    feeds();
    folders();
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
    await user.click(sidebar().getByRole('link', { name: 'Planner Hints' }));
    await waitFor(() => expect(server.requests.at(-1)?.path).toBe('/entries?feed=1'));
    answerChange();
    await waitFor(() => expect(server.state.entries[0].is_read).toBe(true));
    answerList();

    expect(await screen.findByText(EXPLAIN)).toBeTruthy();
    expect(screen.getByRole('button', { name: `Mark unread: ${PLANNER}` })).toBeTruthy();
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(screen.getByRole('button', { name: `Mark unread: ${PLANNER}` })).toBeTruthy();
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

test('a change the server refuses is said in the page, and the row and the counts go back', async () => {
    const server = fakeServer();
    const { user } = openApp('/feeds/1');
    await star();
    server.refuse('PATCH /entries/:id/state', 500);
    // The counts go back on their own, with no read of the server's to put them right.
    server.refuse('GET /subscriptions', 400);
    server.refuse('GET /folders', 400);

    await user.click(screen.getByRole('button', { name: `Mark read: ${PLANNER}` }));

    expect(await screen.findByText(/That change wasn't saved\./)).toBeTruthy();
    expect(await screen.findByRole('button', { name: `Mark read: ${PLANNER}` })).toBeTruthy();
    expect(await sidebar().findByRole('link', { name: 'Planner Hints, 1 unread' })).toBeTruthy();
    expect(sidebar().getByRole('link', { name: 'Systems, 1 unread' })).toBeTruthy();

    await user.click(screen.getByRole('button', { name: 'Dismiss' }));
    expect(screen.queryByText(/That change wasn't saved\./)).toBeNull();
    expect(document.activeElement).toBe(screen.getByRole('main'));
});

test('two overlapping changes the server refuses leave the counts where they were', async () => {
    const server = fakeServer();
    for (const entry of server.state.entries) entry.is_read = true;
    const { user } = openApp('/feeds/1');
    await star();
    const release = server.hold();
    server.refuse('PATCH /entries/:id/state', 500);
    server.refuse('GET /subscriptions', 400);
    server.refuse('GET /folders', 400);

    await user.click(screen.getByRole('button', { name: `Mark unread: ${PLANNER}` }));
    expect(await sidebar().findByRole('link', { name: 'Planner Hints, 1 unread' })).toBeTruthy();
    await user.click(screen.getByRole('button', { name: `Mark read: ${PLANNER}` }));
    expect(await sidebar().findByRole('link', { name: 'Planner Hints' })).toBeTruthy();
    release();

    await waitFor(() => expect(server.writes()).toHaveLength(2));
    expect(await screen.findByRole('button', { name: `Mark unread: ${PLANNER}` })).toBeTruthy();
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(sidebar().getByRole('link', { name: 'Planner Hints' })).toBeTruthy();
    expect(sidebar().getByRole('link', { name: 'Systems' })).toBeTruthy();
    expect(sidebar().getByRole('link', { name: 'All articles' })).toBeTruthy();
});

test('when the first of two overlapping changes is refused and the second accepted, the counts match the server', async () => {
    const server = fakeServer();
    const { user } = openApp('/feeds/1');
    await star();
    const release = server.hold();
    server.refuse('PATCH /entries/:id/state', 500, 1);
    server.refuse('GET /subscriptions', 400);
    server.refuse('GET /folders', 400);

    await user.click(screen.getByRole('button', { name: `Mark unread: ${EXPLAIN}` }));
    expect(await sidebar().findByRole('link', { name: 'Planner Hints, 2 unread' })).toBeTruthy();
    await user.click(screen.getByRole('button', { name: `Mark read: ${EXPLAIN}` }));
    expect(await sidebar().findByRole('link', { name: 'Planner Hints, 1 unread' })).toBeTruthy();
    release();

    await waitFor(() => expect(server.writes()).toHaveLength(2));
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(server.state.entries[2].is_read).toBe(true);
    expect(sidebar().getByRole('link', { name: 'Planner Hints, 1 unread' })).toBeTruthy();
    expect(sidebar().getByRole('link', { name: 'Systems, 1 unread' })).toBeTruthy();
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

test('marking all read waits for a change to one article that is still on its way', async () => {
    const server = fakeServer();
    const { user } = openApp('/feeds/1');
    const release = server.hold();

    await user.click(await star());
    expect(unavailable('Mark all read')).toBe(true);
    release();

    await waitFor(() => expect(unavailable('Mark all read')).toBe(false));
});

test("an article can't be changed while marking all read is on its way", async () => {
    const server = fakeServer();
    const { user } = openApp('/feeds/1');
    const release = server.hold();

    await user.click(await screen.findByRole('button', { name: 'Mark all read' }));
    expect(await star()).toHaveProperty('disabled', true);
    release();

    await waitFor(async () => expect(await star()).toHaveProperty('disabled', false));
});

// Feeds and folders

test("subscribing shows the server's refusal on the field it is about, then opens the new feed", async () => {
    fakeServer();
    const { user } = openApp('/');

    await user.click(await screen.findByRole('button', { name: 'Subscribe to a feed' }));
    const form = await dialog('Subscribe to a feed');
    await waitFor(() => expect(document.activeElement).toBe(form.getByLabelText('Feed address')));
    await user.type(form.getByLabelText('Feed address'), 'nope');
    await user.click(form.getByRole('button', { name: 'Subscribe' }));
    expect(await form.findByRole('alert')).toHaveProperty('textContent', expect.stringContaining('public web'));
    expect(form.getByLabelText('Feed address').getAttribute('aria-invalid')).toBe('true');
    expect(form.getByRole('combobox', { name: /Folder/ }).getAttribute('aria-invalid')).toBe('false');

    await user.clear(form.getByLabelText('Feed address'));
    await user.type(form.getByLabelText('Feed address'), 'https://feeds.test/new.xml');
    await user.type(form.getByRole('combobox', { name: /Folder/ }), 'Fresh');
    await user.click(form.getByRole('button', { name: 'Subscribe' }));

    expect(await heading('https://feeds.test/new.xml')).toBeTruthy();
    expect(screen.queryByRole('dialog')).toBeNull();
    await waitFor(() => expect(document.activeElement).toBe(screen.getByRole('main')));
    expect(sidebar().getByRole('link', { name: 'Fresh' })).toBeTruthy();
    expect(screen.getByText('Waiting for the first fetch.')).toBeTruthy();
});

test('a folder the account has can be picked from the list with the keyboard', async () => {
    const server = fakeServer();
    const { user } = openApp('/');

    await user.click(await screen.findByRole('button', { name: 'Subscribe to a feed' }));
    const form = await dialog('Subscribe to a feed');
    await user.type(form.getByLabelText('Feed address'), 'https://feeds.test/new.xml');
    await user.type(form.getByRole('combobox', { name: /Folder/ }), 'Sys');
    await user.keyboard('{ArrowDown}{Enter}');
    expect(form.getByRole('combobox', { name: /Folder/ })).toHaveProperty('value', 'Systems');
    await user.click(form.getByRole('button', { name: 'Subscribe' }));

    await waitFor(() =>
        expect(server.state.feeds.at(-1)).toMatchObject({ url: 'https://feeds.test/new.xml', folder: 'Systems' }),
    );
});

test('a folder typed in another case files the feed in the folder the account has', async () => {
    const server = fakeServer();
    const { user } = openApp('/');

    await user.click(await screen.findByRole('button', { name: 'Subscribe to a feed' }));
    const form = await dialog('Subscribe to a feed');
    await user.type(form.getByLabelText('Feed address'), 'https://feeds.test/new.xml');
    await user.type(form.getByRole('combobox', { name: /Folder/ }), 'systems');
    // The only folder to suggest is the one typed, so no list covers the button.
    expect(screen.queryByRole('listbox')).toBeNull();
    await user.click(form.getByRole('button', { name: 'Subscribe' }));

    await waitFor(() => expect(server.state.feeds.at(-1)).toMatchObject({ folder: 'Systems' }));
    expect(server.state.folders).toEqual(['Systems', 'Empty']);
});

test('a feed can be renamed and moved out of its folder from its settings', async () => {
    const server = fakeServer();
    const { user } = openApp('/feeds/1');

    await user.click(await screen.findByRole('button', { name: 'Feed settings' }));
    const form = await dialog('Feed settings');
    await waitFor(() => expect(document.activeElement).toBe(form.getByLabelText('Name')));
    expect(unavailable('Save changes')).toBe(true);
    await user.clear(form.getByLabelText('Name'));
    await user.type(form.getByLabelText('Name'), 'Planner notes');
    await user.clear(form.getByRole('combobox', { name: 'Folder' }));
    await user.click(form.getByRole('button', { name: 'Save changes' }));

    expect(await heading('Planner notes')).toBeTruthy();
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(server.writes()).toMatchObject([
        { path: '/subscriptions/1', body: { title: 'Planner notes', folder: null } },
    ]);
});

test("emptying a feed's name gives it its publisher's title back", async () => {
    const server = fakeServer();
    server.state.feeds[0].title = 'My planner notes';
    const { user } = openApp('/feeds/1');
    expect(await heading('My planner notes')).toBeTruthy();

    await user.click(screen.getByRole('button', { name: 'Feed settings' }));
    const form = await dialog('Feed settings');
    await user.clear(form.getByLabelText('Name'));
    await user.click(form.getByRole('button', { name: 'Save changes' }));

    expect(await heading('Planner Hints')).toBeTruthy();
    expect(server.writes()).toEqual([expect.objectContaining({ path: '/subscriptions/1', body: { title: null } })]);
});

test('a feed moved into a new folder shows there at once', async () => {
    const server = fakeServer();
    const { user } = openApp('/feeds/2');

    await user.click(await screen.findByRole('button', { name: 'Feed settings' }));
    const form = await dialog('Feed settings');
    await user.type(form.getByRole('combobox', { name: 'Folder' }), 'Kitchen');
    const release = server.hold('GET /folders');
    await user.click(form.getByRole('button', { name: 'Save changes' }));
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());

    expect(await sidebar().findByRole('link', { name: 'Kitchen, 1 unread' })).toBeTruthy();
    expect(sidebar().getByRole('link', { name: 'A Year of Bread, 1 unread' })).toBeTruthy();
    release();
    expect(server.writes()).toMatchObject([{ path: '/subscriptions/2', body: { folder: 'Kitchen' } }]);
});

test('fetching now updates the status, and a name the fetch changed is shown and not saved back', async () => {
    const server = fakeServer();
    const { user } = openApp('/feeds/3');

    await user.click(await screen.findByRole('button', { name: 'Feed settings' }));
    const form = await dialog('Feed settings');
    server.state.feeds[2].title = 'Small Tools, renamed upstream';
    await user.click(form.getByRole('button', { name: 'Fetch now' }));
    expect(await form.findByText(/^Fetched /)).toBeTruthy();
    expect(form.getByLabelText('Name')).toHaveProperty('value', 'Small Tools, renamed upstream');

    await user.clear(form.getByRole('combobox', { name: 'Folder' }));
    await user.click(form.getByRole('button', { name: 'Save changes' }));

    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    expect(server.writes()).toMatchObject([
        { path: '/subscriptions/3/refresh' },
        { path: '/subscriptions/3', body: { folder: null } },
    ]);
    expect(server.writes()[1].body).not.toHaveProperty('title');
});

test('a button pressed again while its request is on its way sends nothing more', async () => {
    const server = fakeServer();
    const { user } = openApp('/feeds/1');
    await user.click(await screen.findByRole('button', { name: 'Feed settings' }));
    const form = await dialog('Feed settings');
    const release = server.hold();

    await user.click(form.getByRole('button', { name: 'Fetch now' }));
    await user.click(form.getByRole('button', { name: 'Fetch now' }));
    release();

    expect(await form.findByText(/^Fetched /)).toBeTruthy();
    expect(server.writes()).toHaveLength(1);
});

test('a fetch put off to the next poll says the feed is waiting for it', async () => {
    const server = fakeServer();
    server.state.pollerBusy = true;
    const { user } = openApp('/feeds/1');
    await user.click(await screen.findByRole('button', { name: 'Feed settings' }));
    const form = await dialog('Feed settings');

    await user.click(form.getByRole('button', { name: 'Fetch now' }));

    expect(await form.findByText('Waiting for the next fetch, within a few minutes.')).toBeTruthy();
});

test('a fetch the server puts off is said in its words, and the button can be pressed again', async () => {
    const server = fakeServer();
    const { user } = openApp('/feeds/1');
    await user.click(await screen.findByRole('button', { name: 'Feed settings' }));
    const form = await dialog('Feed settings');
    const allow = server.refuse('POST /subscriptions/:id/refresh', 429);

    await user.click(form.getByRole('button', { name: 'Fetch now' }));
    expect(await form.findByRole('alert')).toHaveProperty('textContent', 'Refused with 429.');
    expect(document.activeElement).toBe(form.getByRole('button', { name: 'Fetch now' }));
    allow();
    await user.click(form.getByRole('button', { name: 'Fetch now' }));

    await waitFor(() => expect(form.getByRole('alert')).toHaveProperty('textContent', ''));
    expect(server.writes()).toHaveLength(2);
});

test("a dialog says the failure of the request made last, not an earlier one's", async () => {
    const server = fakeServer();
    const { user } = openApp('/feeds/1');
    await user.click(await screen.findByRole('button', { name: 'Feed settings' }));
    const form = await dialog('Feed settings');
    server.refuse('PATCH /subscriptions/:id', 500);
    server.refuse('POST /subscriptions/:id/refresh', 429);

    await user.type(form.getByLabelText('Name'), ' notes');
    await user.click(form.getByRole('button', { name: 'Save changes' }));
    expect(await form.findByText('Refused with 500.')).toBeTruthy();
    await user.click(form.getByRole('button', { name: 'Fetch now' }));

    expect(await form.findByText('Refused with 429.')).toBeTruthy();
});

test('unsubscribing asks first, cannot be closed while it is sent, then returns to all articles', async () => {
    const server = fakeServer();
    const { user } = openApp('/feeds/1');

    await user.click(await screen.findByRole('button', { name: 'Feed settings' }));
    const form = await dialog('Feed settings');
    await user.click(form.getByRole('button', { name: 'Unsubscribe' }));
    expect(server.writes()).toEqual([]);
    expect(document.activeElement).toBe(form.getByRole('button', { name: 'Cancel' }));
    expect(form.getByRole('button', { name: 'Cancel' }).getAttribute('aria-describedby')).toBe(
        form.getByText('Unsubscribe from this feed?').id,
    );
    await user.click(form.getByRole('button', { name: 'Cancel' }));
    expect(document.activeElement).toBe(form.getByRole('button', { name: 'Unsubscribe' }));
    await user.click(form.getByRole('button', { name: 'Unsubscribe' }));

    const release = server.hold();
    await user.click(form.getByRole('button', { name: 'Unsubscribe' }));
    await user.keyboard('{Escape}');
    expect(screen.getByRole('dialog', { name: 'Feed settings' })).toBeTruthy();
    release();

    expect(await heading('All articles')).toBeTruthy();
    await waitFor(() => expect(sidebar().queryByRole('link', { name: /^Planner Hints/ })).toBeNull());
});

test('renaming a folder opens it at its new name, and a name already taken is refused in words', async () => {
    fakeServer();
    const { user, address } = openApp('/folders/Systems');

    await user.click(await screen.findByRole('button', { name: 'Folder settings' }));
    const form = await dialog('Folder settings');
    await user.clear(form.getByLabelText('Name'));
    await user.type(form.getByLabelText('Name'), '..');
    await user.click(form.getByRole('button', { name: 'Rename folder' }));
    expect(await form.findByRole('alert')).toHaveProperty(
        'textContent',
        expect.stringContaining("can't be empty, . or .."),
    );
    expect(form.getByLabelText('Name').getAttribute('aria-invalid')).toBe('true');

    await user.clear(form.getByLabelText('Name'));
    await user.type(form.getByLabelText('Name'), 'Empty');
    await user.click(form.getByRole('button', { name: 'Rename folder' }));
    expect(await form.findByRole('alert')).toHaveProperty('textContent', 'You already have a folder with this name.');

    await user.clear(form.getByLabelText('Name'));
    await user.type(form.getByLabelText('Name'), 'Data bases');
    await user.click(form.getByRole('button', { name: 'Rename folder' }));

    expect(await heading('Data bases')).toBeTruthy();
    expect(await screen.findByText(PLANNER)).toBeTruthy();
    expect(address()).toBe('/app/folders/Data%20bases');
    expect(sidebar().queryByRole('link', { name: /^Systems/ })).toBeNull();
});

test('removing a folder asks first and keeps its feeds, without a folder', async () => {
    const server = fakeServer();
    const { user } = openApp('/folders/Systems');

    await user.click(await screen.findByRole('button', { name: 'Folder settings' }));
    const form = await dialog('Folder settings');
    await user.click(form.getByRole('button', { name: 'Remove folder' }));
    expect(form.getByText('Remove this folder? Its 2 feeds stay, without a folder.')).toBeTruthy();
    expect(server.writes()).toEqual([]);
    await user.click(form.getByRole('button', { name: 'Remove folder' }));

    expect(await heading('All articles')).toBeTruthy();
    await waitFor(() => expect(sidebar().queryByRole('link', { name: /^Systems/ })).toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(screen.getByRole('main')));
    expect(sidebar().getByRole('link', { name: 'Planner Hints, 1 unread' })).toBeTruthy();
    expect(server.state.feeds.map((feed) => feed.folder)).toEqual([null, null, null]);
});

test('while a folder removal is asked or on its way, Enter in the name field and Cancel do nothing', async () => {
    const server = fakeServer();
    const { user } = openApp('/folders/Systems');
    await user.click(await screen.findByRole('button', { name: 'Folder settings' }));
    const form = await dialog('Folder settings');

    await user.click(form.getByRole('button', { name: 'Remove folder' }));
    await user.type(form.getByLabelText('Name'), ' two{Enter}');
    expect(server.writes()).toEqual([]);

    const release = server.hold();
    await user.click(form.getByRole('button', { name: 'Remove folder' }));
    await user.click(form.getByRole('button', { name: 'Cancel' }));
    expect(form.getByText(/^Remove this folder\?/)).toBeTruthy();
    release();

    expect(await heading('All articles')).toBeTruthy();
    expect(server.writes()).toMatchObject([{ method: 'DELETE', path: '/folders/Systems' }]);
});

test('a failing feed is named on the front page with its reason, and can be fetched again from there', async () => {
    const server = fakeServer();
    const { user } = openApp('/');

    const failing = within(await screen.findByRole('region', { name: 'Failing feeds' }));
    expect(failing.getByText(/The address answered 404 Not Found\. Failing since/)).toBeTruthy();
    await user.click(failing.getByRole('button', { name: 'Try Small Tools Journal again' }));

    await waitFor(() => expect(server.writes()).toMatchObject([{ path: '/subscriptions/3/refresh' }]));
    await waitFor(() => expect(screen.queryByRole('region', { name: 'Failing feeds' })).toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(screen.getByRole('main')));
});

// Around the edges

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
