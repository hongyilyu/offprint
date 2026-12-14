import { screen, waitFor, within } from '@testing-library/react';
import { expect, test } from 'vitest';

import { noteOtherAccount } from './starting-over';
import { openApp } from './testing/app';
import { fakeServer } from './testing/fake-server';
import { BOB, heading, PLANNER, sidebar, star } from './testing/page';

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

test('a sign-out the server refuses is said, and the account stays signed in', async () => {
    const server = fakeServer();
    server.refuse('DELETE /session', 500);
    const { user } = openApp('/');

    await user.click(await screen.findByRole('button', { name: 'Sign out' }));

    expect(await screen.findByText("You weren't signed out. Refused with 500.")).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Sign out' }).getAttribute('aria-disabled')).toBeNull();
    expect(server.state.signedIn).toBe(true);
});

async function signInFrom(redirect: string) {
    fakeServer({ signedIn: false });
    const { user, startOver } = openApp(`/login?redirect=${encodeURIComponent(redirect)}`);
    await user.type(await screen.findByLabelText('Email'), 'alice@example.org');
    await user.type(screen.getByLabelText('Password'), 'password');
    await user.click(screen.getByRole('button', { name: 'Sign in' }));
    await waitFor(() => expect(startOver).toHaveBeenCalled());

    return startOver.mock.calls[0][0];
}

test.each(['/../web-api/subscriptions', '/.\t./web-api/subscriptions', '//elsewhere.example/feeds'])(
    'an address to return to that would leave the app is not kept: %j',
    async (redirect) => {
        expect(await signInFrom(redirect)).toBe('/app');
        expect(await heading('All articles')).toBeTruthy();
    },
);

test.each([
    ['/feeds/1?show=unread', '/app/feeds/1?show=unread'],
    ['/starred', '/app/starred'],
    ['/feeds/../starred', '/app/starred'],
])('an address to return to inside the app is kept as a browser reads it: %j', async (redirect, address) => {
    expect(await signInFrom(redirect)).toBe(address);
});

test('a refused address to return to is dropped from the sign-in address', async () => {
    fakeServer({ signedIn: false });
    const { address } = openApp('/login?redirect=%2F..%2Fweb-api%2Fsubscriptions');

    await screen.findByLabelText('Email');

    await waitFor(() => expect(address()).toBe('/app/login'));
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

test('every request names the account the page is drawn for, once the page knows it', async () => {
    const server = fakeServer({ signedIn: false });
    const { user } = openApp('/feeds/1');
    await user.type(await screen.findByLabelText('Email'), 'alice@example.org');
    await user.type(screen.getByLabelText('Password'), 'password');
    await user.click(screen.getByRole('button', { name: 'Sign in' }));
    await user.click(await star());
    await waitFor(() => expect(server.state.entries[0].is_starred).toBe(true));

    const asked = (path: string) =>
        new Set(server.requests.filter((sent) => sent.path === path).map((sent) => sent.madeFor));
    expect(asked('/session')).toEqual(new Set([null]));
    expect(asked('/subscriptions')).toEqual(new Set(['1']));
    expect(asked('/entries/90/state')).toEqual(new Set(['1']));
});

test('when another account signs in from another tab, the page starts over when it is shown again', async () => {
    const server = fakeServer();
    const { startOver } = openApp('/feeds/1');
    expect(await screen.findByText(PLANNER)).toBeTruthy();

    window.dispatchEvent(new Event('visibilitychange'));
    await waitFor(() => expect(server.requests.filter((request) => request.path === '/session')).toHaveLength(2));
    expect(server.requests.at(-1)?.madeFor).toBe('1');
    expect(startOver).not.toHaveBeenCalled();

    server.state.user = BOB;
    window.dispatchEvent(new Event('visibilitychange'));

    expect(await screen.findByText('bob@example.org')).toBeTruthy();
});

test('a change made after another account signed in is refused, and the page starts over and says why', async () => {
    const server = fakeServer();
    const { user, startOver } = openApp('/feeds/1');
    await star();
    server.state.user = BOB;

    await user.click(await star());

    // The notice takes the keyboard, and a screen reader says what it holds by its name.
    const notice = await screen.findByRole('status', { name: /Another account signed in from another tab/ });
    expect(notice?.textContent).toContain('It now shows bob@example.org.');
    // The notice was there when the page loaded, so it takes the keyboard to be read out.
    await waitFor(() => expect(document.activeElement).toBe(notice));
    expect(server.state.entries[0].is_starred).toBe(false);
    await user.click(within(notice as HTMLElement).getByRole('button', { name: 'Dismiss' }));
    expect(screen.queryByText(/Another account signed in/)).toBeNull();

    expect(document.activeElement).toBe(screen.getByRole('main'));
    // Bob may not have the feed alice was on, so his page starts at the front.
    expect(await heading('All articles')).toBeTruthy();

    // Loading the page again doesn't say it again.
    startOver();
    await waitFor(() => expect(server.requests.filter((request) => request.path === '/session')).toHaveLength(3));
    await heading('All articles');
    expect(screen.queryByText(/Another account signed in/)).toBeNull();
});

test('once another account is found signed in, a change still waiting to be sent is never sent', async () => {
    const server = fakeServer();
    const { user } = openApp('/feeds/1');
    const release = server.hold();
    await user.click(await star());
    await user.click(await star());
    server.state.user = BOB;
    release();

    expect(await screen.findByText('bob@example.org')).toBeTruthy();
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(server.writes()).toHaveLength(1);
    expect(server.state.entries[0].is_starred).toBe(false);
});

test("an answer still on its way when an account signs out doesn't land in the next account's page", async () => {
    const server = fakeServer();
    const { user } = openApp('/');
    // The server has marked the article read for alice, and its answer is still on the way.
    const release = server.hold('PATCH /entries/:id/state', { seen: true });
    await user.click(await screen.findByRole('button', { name: `Mark read: ${PLANNER}` }));
    await waitFor(() => expect(server.state.entries[0].is_read).toBe(true));
    await user.click(screen.getByRole('button', { name: 'Sign out' }));

    // Bob has not read it.
    server.state.user = BOB;
    server.state.entries[0].is_read = false;
    await user.type(await screen.findByLabelText('Email'), 'bob@example.org');
    await user.type(screen.getByLabelText('Password'), 'password');
    await user.click(screen.getByRole('button', { name: 'Sign in' }));
    expect(await sidebar().findByRole('link', { name: 'Planner Hints, 1 unread' })).toBeTruthy();
    release();
    await new Promise((resolve) => setTimeout(resolve, 50));

    expect(screen.getByRole('button', { name: `Mark read: ${PLANNER}` })).toBeTruthy();
    expect(sidebar().getByRole('link', { name: 'Planner Hints, 1 unread' })).toBeTruthy();
});

test('a page whose session ended shows nothing of the account and asks nothing more while sign-in loads', async () => {
    const server = fakeServer();
    const { user, startOver } = openApp('/feeds/1', { loads: false });
    await star();
    server.state.signedIn = false;
    await user.click(await star());

    await waitFor(() => expect(startOver).toHaveBeenCalledWith('/app/login?redirect=%2Ffeeds%2F1'));
    expect(document.body.textContent).toBe('');
    const ended = server.requests.length;
    window.dispatchEvent(new Event('visibilitychange'));
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(server.requests).toHaveLength(ended);
    expect(startOver).toHaveBeenCalledOnce();
});

test('a page that signed out shows nothing while sign-in loads, and names no page to return to', async () => {
    fakeServer();
    const { user, startOver } = openApp('/feeds/1', { loads: false });

    await user.click(await screen.findByRole('button', { name: 'Sign out' }));

    await waitFor(() => expect(startOver).toHaveBeenCalledWith('/app/login'));
    expect(document.body.textContent).toBe('');
});

test('a read refused just after signing out does not start the page over a second time', async () => {
    const server = fakeServer();
    const { user, startOver } = openApp('/', { loads: false });
    await screen.findByText(PLANNER);
    const answer = server.hold('GET /entries');
    await user.click(sidebar().getByRole('link', { name: 'Starred' }));

    await user.click(screen.getByRole('button', { name: 'Sign out' }));
    await waitFor(() => expect(startOver).toHaveBeenCalledWith('/app/login'));
    answer();
    await new Promise((resolve) => setTimeout(resolve, 50));

    expect(startOver).toHaveBeenCalledOnce();
});

test('a page that signed in shows nothing while the page asked for loads', async () => {
    fakeServer({ signedIn: false });
    const { user, startOver } = openApp('/starred', { loads: false });

    await user.type(await screen.findByLabelText('Email'), 'alice@example.org');
    await user.type(screen.getByLabelText('Password'), 'password');
    await user.click(screen.getByRole('button', { name: 'Sign in' }));

    await waitFor(() => expect(startOver).toHaveBeenCalledWith('/app/starred'));
    expect(document.body.textContent).toBe('');
});

test('the word that a page started over for another account is not said after signing in again', async () => {
    fakeServer({ signedIn: false });
    noteOtherAccount();
    const { user } = openApp('/');

    await user.type(await screen.findByLabelText('Email'), 'alice@example.org');
    await user.type(screen.getByLabelText('Password'), 'password');
    await user.click(screen.getByRole('button', { name: 'Sign in' }));

    expect(await heading('All articles')).toBeTruthy();
    expect(screen.queryByText(/Another account signed in/)).toBeNull();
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
