import { screen, waitFor, within } from '@testing-library/react';
import { expect, test, vi } from 'vitest';

import { applyStoredAccent } from './accent';
import { openApp } from './testing/app';
import { AS_OF, fakeServer } from './testing/fake-server';

const PLANNER = 'Why the planner ignored your partial index';
const star = (title = PLANNER) => screen.findByRole('button', { name: `Star: ${title}` });
const starred = async (title = PLANNER) => (await star(title)).getAttribute('aria-pressed') === 'true';
const sidebar = () => within(screen.getByRole('navigation', { name: 'Feeds' }));
const heading = (name: string) => screen.findByRole('heading', { level: 1, name });
const dialog = async (name: string) => within(await screen.findByRole('dialog', { name }));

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
    server.state.signedIn = false;

    await user.click(await star());

    expect(await screen.findByLabelText('Email')).toBeTruthy();
});

test('when another account signs in from another tab, nothing read for the first one stays', async () => {
    const server = fakeServer();
    openApp('/feeds/1');
    expect(await screen.findByText(PLANNER)).toBeTruthy();

    server.state.user = { id: 2, name: 'Bob', email: 'bob@example.org' };
    server.state.feeds = [];
    server.state.entries = [];
    window.dispatchEvent(new Event('visibilitychange'));

    expect(await screen.findByText('bob@example.org')).toBeTruthy();
    expect(await heading("This isn't in your library")).toBeTruthy();
    expect(sidebar().queryByRole('link', { name: /Planner Hints/ })).toBeNull();
});

test('a failure to load at all offers a retry that loads the page', async () => {
    const server = fakeServer();
    const allow = server.refuse('GET /session', 400);
    const { user } = openApp('/');
    expect(await heading("offprint couldn't load")).toBeTruthy();

    allow();
    await user.click(screen.getByRole('button', { name: 'Try again' }));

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
    expect(screen.getByRole('link', { name: 'Reading EXPLAIN output without guessing' })).toBeTruthy();
    expect(screen.queryByText('Week 41: a rye that finally rose')).toBeNull();
    expect(screen.getByText(/^Fetched /)).toBeTruthy();
    expect(sidebar().getByRole('link', { name: 'Planner Hints, 1 unread' }).getAttribute('aria-current')).toBe('page');
    expect(document.title).toBe('Planner Hints - offprint');
});

test('the starred page lists only starred articles and names their feeds', async () => {
    fakeServer();
    openApp('/starred');

    expect(await screen.findByRole('link', { name: 'Week 41: a rye that finally rose' })).toBeTruthy();
    expect(screen.getByText('A Year of Bread', { selector: 'p span' })).toBeTruthy();
    expect(screen.queryByText(PLANNER)).toBeNull();
});

test('choosing Unread puts the choice in the address, and an address with it lists only unread articles', async () => {
    fakeServer();
    const { user, address } = openApp('/feeds/1');

    await user.click(await screen.findByRole('button', { name: 'Unread 1' }));

    await waitFor(() => expect(address()).toBe('/app/feeds/1?show=unread'));
    await waitFor(() => expect(screen.queryByText('Reading EXPLAIN output without guessing')).toBeNull());
    expect(screen.getByText(PLANNER)).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Unread 1' }).getAttribute('aria-pressed')).toBe('true');
});

test('older articles load on request and join the list', async () => {
    fakeServer({ pageSize: 1 });
    const { user } = openApp('/feeds/1');
    expect(await screen.findByText(PLANNER)).toBeTruthy();
    expect(screen.queryByText('Reading EXPLAIN output without guessing')).toBeNull();

    await user.click(screen.getByRole('button', { name: 'Show older articles' }));

    expect(await screen.findByText('Reading EXPLAIN output without guessing')).toBeTruthy();
    expect(screen.getByText(PLANNER)).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Show older articles' })).toBeNull();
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

test('when the feeds fail to load, the page says so where the articles would be and can try again', async () => {
    const server = fakeServer();
    const allow = server.refuse('GET /subscriptions', 400);
    const { user } = openApp('/');
    const main = within(await screen.findByRole('main'));
    expect(await main.findByText("Your feeds couldn't load.")).toBeTruthy();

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
    const release = server.holdWrites();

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
    const release = server.holdWrites();

    await user.click(await star());
    await user.click(await star());
    expect(server.writes()).toMatchObject([{ body: { starred: true } }]);
    expect(await starred()).toBe(false);
    release();

    await waitFor(() =>
        expect(server.writes()).toMatchObject([{ body: { starred: true } }, { body: { starred: false } }]),
    );
    await waitFor(() =>
        expect(screen.getByRole('button', { name: 'Mark all read' }).getAttribute('aria-disabled')).toBe('false'),
    );
    expect(await starred()).toBe(false);
    expect(server.state.entries[0].is_starred).toBe(false);
});

test('marking an article read lowers its feed, folder and library counts at once', async () => {
    const server = fakeServer();
    const { user } = openApp('/');
    const release = server.holdWrites();

    await user.click(await screen.findByRole('button', { name: `Mark read: ${PLANNER}` }));

    expect(await sidebar().findByRole('link', { name: 'Planner Hints' })).toBeTruthy();
    expect(sidebar().getByRole('link', { name: 'Systems' })).toBeTruthy();
    expect(sidebar().getByRole('link', { name: 'All articles, 1 unread' })).toBeTruthy();
    release();
    await waitFor(() => expect(server.state.entries[0].is_read).toBe(true));
});

test('a change the server refuses is said in the page, and the row and the counts go back', async () => {
    const server = fakeServer();
    const { user } = openApp('/feeds/1');
    await star();
    server.refuse('PATCH /entries/:id/state', 500);

    await user.click(screen.getByRole('button', { name: `Mark read: ${PLANNER}` }));

    expect(await screen.findByText(/That change wasn't saved\./)).toBeTruthy();
    expect(await screen.findByRole('button', { name: `Mark read: ${PLANNER}` })).toBeTruthy();
    expect(await sidebar().findByRole('link', { name: 'Planner Hints, 1 unread' })).toBeTruthy();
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
    expect(screen.getByRole('button', { name: 'Mark all read' }).getAttribute('aria-disabled')).toBe('true');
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
    const release = server.holdWrites();

    await user.click(await star());
    expect(screen.getByRole('button', { name: 'Mark all read' }).getAttribute('aria-disabled')).toBe('true');
    release();

    await waitFor(() =>
        expect(screen.getByRole('button', { name: 'Mark all read' }).getAttribute('aria-disabled')).toBe('false'),
    );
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

test('a feed can be renamed and moved out of its folder from its settings', async () => {
    const server = fakeServer();
    const { user } = openApp('/feeds/1');

    await user.click(await screen.findByRole('button', { name: 'Feed settings' }));
    const form = await dialog('Feed settings');
    await waitFor(() => expect(document.activeElement).toBe(form.getByLabelText('Name')));
    expect(form.getByRole('button', { name: 'Save changes' })).toHaveProperty('disabled', true);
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

test('a feed moved into a new folder shows there at once', async () => {
    const server = fakeServer();
    const { user } = openApp('/feeds/2');

    await user.click(await screen.findByRole('button', { name: 'Feed settings' }));
    const form = await dialog('Feed settings');
    await user.type(form.getByRole('combobox', { name: 'Folder' }), 'Kitchen');
    const release = server.holdWrites();
    await user.click(form.getByRole('button', { name: 'Save changes' }));
    release();
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());

    expect(await sidebar().findByRole('link', { name: 'Kitchen, 1 unread' })).toBeTruthy();
    expect(sidebar().getByRole('link', { name: 'A Year of Bread, 1 unread' })).toBeTruthy();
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

    const release = server.holdWrites();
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

test('a failing feed is named on the front page with its reason, and can be fetched again from there', async () => {
    const server = fakeServer();
    const { user } = openApp('/');

    const failing = within(await screen.findByRole('region', { name: 'Failing feeds' }));
    expect(failing.getByText(/The address answered 404 Not Found\. Failing since/)).toBeTruthy();
    await user.click(failing.getByRole('button', { name: 'Try Small Tools Journal again' }));

    await waitFor(() => expect(server.writes()).toMatchObject([{ path: '/subscriptions/3/refresh' }]));
    await waitFor(() => expect(screen.queryByRole('region', { name: 'Failing feeds' })).toBeNull());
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

test('a browser that refuses storage still gets the default accent', () => {
    vi.spyOn(Storage.prototype, 'getItem').mockImplementation(() => {
        throw new DOMException('The operation is insecure.', 'SecurityError');
    });

    applyStoredAccent();

    expect(document.documentElement.dataset.theme).toBe('blue');
    vi.restoreAllMocks();
});

test('following a sidebar link moves the keyboard to the articles', async () => {
    fakeServer();
    const { user } = openApp('/');
    await heading('All articles');

    await user.click(sidebar().getByRole('link', { name: 'Planner Hints, 1 unread' }));

    expect(await heading('Planner Hints')).toBeTruthy();
    expect(document.activeElement).toBe(screen.getByRole('main'));
});
