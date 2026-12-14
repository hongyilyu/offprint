import { screen, waitFor, within } from '@testing-library/react';
import { expect, test } from 'vitest';

import { openApp } from './testing/app';
import { fakeServer } from './testing/fake-server';
import { EXPLAIN, heading, PLANNER, RYE, sidebar, star, starred } from './testing/page';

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

test("markup in a feed's titles is shown as text, never added to the page", async () => {
    const server = fakeServer();
    const markup = '<img src="x" onerror="alert(1)">Planner';
    server.state.feeds[0].title = markup;
    server.state.entries[0].title = markup;
    openApp('/feeds/1');

    expect(await heading(markup)).toBeTruthy();
    expect(await screen.findByRole('link', { name: markup })).toBeTruthy();
    expect(sidebar().getByRole('link', { name: `${markup}, 1 unread` })).toBeTruthy();
    expect(document.querySelector('img')).toBeNull();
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

test('marking all read while older articles load ends with the list shown read', async () => {
    const server = fakeServer({ pageSize: 1 });
    const { user } = openApp('/feeds/1');
    await screen.findByText(PLANNER);
    const release = server.hold('GET /entries');

    await user.click(screen.getByRole('button', { name: 'Show older articles' }));
    await user.click(screen.getByRole('button', { name: 'Mark all read' }));
    await waitFor(() => expect(server.state.entries[0].is_read).toBe(true));
    release();

    expect(await screen.findByRole('button', { name: `Mark unread: ${PLANNER}` })).toBeTruthy();
});

test('when the out-of-date notice goes by itself while it holds the keyboard, the keyboard moves to the articles', async () => {
    const server = fakeServer({ pageSize: 1 });
    const { user } = openApp('/feeds/1');
    await screen.findByText(PLANNER);
    const release = server.hold('GET /entries');
    await user.click(screen.getByRole('button', { name: 'Show older articles' }));
    await user.click(screen.getByRole('button', { name: 'Mark all read' }));
    await waitFor(() => expect(server.state.entries[0].is_read).toBe(true));
    const answer = server.refuse('GET /entries', 400, 5);
    release();
    await screen.findByText(/This list may be out of date\./);
    screen.getByRole('button', { name: 'Read it again' }).focus();

    // The page reads the list again when it is shown again, with nothing pressed.
    answer();
    window.dispatchEvent(new Event('visibilitychange'));

    await waitFor(() => expect(screen.queryByText(/This list may be out of date\./)).toBeNull());
    expect(document.activeElement).toBe(screen.getByRole('main'));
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
    // The button went with the failure, and the keyboard is not left nowhere.
    expect(document.activeElement).toBe(screen.getByRole('main'));
});

test('when a list fails to load, trying again loads it and puts the keyboard on the articles', async () => {
    const server = fakeServer();
    const allow = server.refuse('GET /entries', 400);
    const { user } = openApp('/feeds/1');
    expect(await screen.findByText("The articles couldn't load. Refused with 400.")).toBeTruthy();

    allow();
    await user.click(screen.getByRole('button', { name: 'Try again' }));

    expect(await screen.findByText(PLANNER)).toBeTruthy();
    expect(document.activeElement).toBe(screen.getByRole('main'));
});

test('an address for a feed the account lacks says so', async () => {
    fakeServer();
    openApp('/feeds/999');

    expect(await heading("There's no page here")).toBeTruthy();
});

test('an article whose address is not a web page is listed without a link', async () => {
    const server = fakeServer();
    server.state.entries[0].url = 'javascript:alert(1)';
    openApp('/feeds/1');

    expect(await screen.findByText(PLANNER)).toBeTruthy();
    expect(screen.queryByRole('link', { name: PLANNER })).toBeNull();
});
