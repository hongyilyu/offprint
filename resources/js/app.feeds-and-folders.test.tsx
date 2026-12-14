import { screen, waitFor, within } from '@testing-library/react';
import { expect, test } from 'vitest';

import { openApp } from './testing/app';
import { fakeServer } from './testing/fake-server';
import { dialog, heading, PLANNER, sidebar, unavailable } from './testing/page';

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

test("All articles is read again after subscribing, so it lists the new feed's articles", async () => {
    const server = fakeServer();
    const { user } = openApp('/');
    expect(await screen.findByText(PLANNER)).toBeTruthy();

    await user.click(await screen.findByRole('button', { name: 'Subscribe to a feed' }));
    const form = await dialog('Subscribe to a feed');
    await user.type(form.getByLabelText('Feed address'), 'https://feeds.test/new.xml');
    server.state.entries.push({ ...server.state.entries[0], id: 95, feed_id: 4, title: 'From the new feed' });
    await user.click(form.getByRole('button', { name: 'Subscribe' }));
    expect(await heading('https://feeds.test/new.xml')).toBeTruthy();
    await user.click(sidebar().getByRole('link', { name: /^All articles/ }));

    expect(await screen.findByText('From the new feed')).toBeTruthy();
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

test('the folder list offers a folder whatever the accents typed, and no list when only the typed name matches', async () => {
    const server = fakeServer();
    server.state.folders.push('Café Notes');
    const { user } = openApp('/');
    await user.click(await screen.findByRole('button', { name: 'Subscribe to a feed' }));
    const form = await dialog('Subscribe to a feed');

    await user.type(form.getByRole('combobox', { name: /Folder/ }), 'cafe');
    expect(await screen.findByRole('option', { name: 'Café Notes' })).toBeTruthy();
    await user.type(form.getByRole('combobox', { name: /Folder/ }), ' notes');
    await waitFor(() => expect(screen.queryByRole('listbox')).toBeNull());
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

test('while a fetch is on its way the dialog says so, and says how it went without waiting for the lists', async () => {
    const server = fakeServer();
    const { user } = openApp('/feeds/1');
    await user.click(await screen.findByRole('button', { name: 'Feed settings' }));
    const form = await dialog('Feed settings');
    const release = server.hold();

    await user.click(form.getByRole('button', { name: 'Fetch now' }));
    expect(await form.findByText('Fetching now.')).toBeTruthy();
    // The lists are read again after a fetch, slowly here.
    const lists = server.hold('GET /entries');
    release();

    expect(await form.findByText(/^Fetched /)).toBeTruthy();
    lists();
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

test("a dialog says the failure of the request made last, and marks no field for an earlier one's", async () => {
    const server = fakeServer();
    const { user } = openApp('/feeds/1');
    await user.click(await screen.findByRole('button', { name: 'Feed settings' }));
    const form = await dialog('Feed settings');
    server.refuse('POST /subscriptions/:id/refresh', 429);

    await user.clear(form.getByRole('combobox', { name: 'Folder' }));
    await user.type(form.getByRole('combobox', { name: 'Folder' }), '..');
    await user.click(form.getByRole('button', { name: 'Save changes' }));
    expect(await form.findByText(/^A folder name can't be empty/)).toBeTruthy();
    expect(form.getByRole('combobox', { name: 'Folder' }).getAttribute('aria-invalid')).toBe('true');
    await user.click(form.getByRole('button', { name: 'Fetch now' }));

    expect(await form.findByText('Refused with 429.')).toBeTruthy();
    expect(form.getByRole('combobox', { name: 'Folder' }).getAttribute('aria-invalid')).toBe('false');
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
    expect(document.activeElement).toBe(form.getByRole('button', { name: 'Cancel' }));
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
    // The reads that follow are slow. The keyboard doesn't wait for them.
    const release = server.hold('GET /entries');
    await user.click(failing.getByRole('button', { name: 'Try Small Tools Journal again' }));

    await waitFor(() => expect(server.writes()).toMatchObject([{ path: '/subscriptions/3/refresh' }]));
    await waitFor(() => expect(screen.queryByRole('region', { name: 'Failing feeds' })).toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(screen.getByRole('main')));
    release();
});
