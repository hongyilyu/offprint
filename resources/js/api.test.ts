import { expect, test, vi } from 'vitest';

import { api, ApiError, type Entry, entryLink, errorMessage, refusedField, xsrfToken } from './api';

test('the CSRF token is read from its cookie and decoded', () => {
    expect(xsrfToken('laravel_session=abc; XSRF-TOKEN=to%3Dken%3D; other=1')).toBe('to=ken=');
    expect(xsrfToken('laravel_session=abc')).toBeNull();
});

test('a write carries the CSRF token and its body as JSON', async () => {
    document.cookie = 'XSRF-TOKEN=secret%3D';
    const fetch = vi.fn(async () => new Response(JSON.stringify({ feed_id: 4, title: 'New' }), { status: 201 }));
    vi.stubGlobal('fetch', fetch);

    await api.subscribe({ url: 'https://feeds.test/new.xml', folder: null });

    expect(fetch).toHaveBeenCalledWith('/web-api/subscriptions', {
        method: 'POST',
        headers: { Accept: 'application/json', 'X-XSRF-TOKEN': 'secret=', 'Content-Type': 'application/json' },
        body: '{"url":"https://feeds.test/new.xml","folder":null}',
    });
});

test('a folder name is safe in an address whatever it holds', async () => {
    const fetch = vi.fn(async () => new Response(null, { status: 204 }));
    vi.stubGlobal('fetch', fetch);

    await api.deleteFolder('a/b ?#');

    expect(fetch.mock.calls[0]).toContain('/web-api/folders/a%2Fb%20%3F%23');
});

test("a refusal carries the server's message and each refused field's errors", async () => {
    const refusal = { message: 'The url field is wrong.', errors: { url: ['Enter the address of a feed.'] } };
    vi.stubGlobal('fetch', async () => new Response(JSON.stringify(refusal), { status: 422 }));

    const error = await api.subscribe({ url: 'nope', folder: null }).then(
        () => new Error('The server accepted it.'),
        (refused: Error) => refused,
    );

    expect(error).toBeInstanceOf(ApiError);
    expect(error).toMatchObject({ status: 422, errors: refusal.errors });
    expect(errorMessage(error, 'folder', 'url')).toBe('Enter the address of a feed.');
    expect(errorMessage(error, 'folder')).toBe('The url field is wrong.');
    expect([refusedField(error, 'url'), refusedField(error, 'folder')]).toEqual([true, false]);
});

test('marking a stream read sends the feed as a number', async () => {
    const fetch = vi.fn(async () => new Response(null, { status: 204 }));
    vi.stubGlobal('fetch', fetch);

    await api.markStreamRead({ kind: 'feed', feedId: 7 }, '2026-12-13T12:00:00Z');

    expect(fetch.mock.calls[0]).toMatchObject([
        '/web-api/stream-reads',
        { body: '{"feed":7,"cutoff":"2026-12-13T12:00:00Z"}' },
    ]);
});

test('only a web address is offered as an article link', () => {
    const entry = { url: 'https://feeds.test/a' } as Entry;
    const others = ['javascript:alert(1)', 'data:text/html,x', 'ftp://feeds.test/a', '//feeds.test/a', null];

    expect(entryLink(entry)).toBe('https://feeds.test/a');
    expect(others.map((url) => entryLink({ ...entry, url }))).toEqual([null, null, null, null, null]);
});

test('an answer that is not JSON still makes a readable error', async () => {
    vi.stubGlobal('fetch', async () => new Response('<html>Bad gateway</html>', { status: 502 }));

    const error = await api.folders().catch((caught: unknown) => caught);

    expect(error).toMatchObject({ status: 502, message: 'The server answered 502.' });
    expect(errorMessage(new TypeError('Failed to fetch'))).toMatch(/couldn't be reached/);
});
