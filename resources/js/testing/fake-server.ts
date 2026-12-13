import { vi } from 'vitest';

import type { Entry, FeedStatus, Subscription } from '../api';

/** An in-memory stand-in for /web-api that answers `fetch` as the real server does, for one account. */

type Feed = Omit<Subscription, 'unread'>;
type Request = { method: string; path: string; body: unknown };

export const AS_OF = '2026-12-13T12:00:00Z';
const fetched: FeedStatus = { state: 'fetched', at: '2026-12-13T11:50:00Z' };

function feed(id: number, title: string, folder: string | null, status: FeedStatus = fetched): Feed {
    return {
        feed_id: id,
        title,
        url: `https://feeds.test/${id}.xml`,
        site_url: `https://feeds.test/${id}/`,
        folder,
        status,
    };
}

function entry(id: number, feedId: number, title: string, state: Partial<Entry> = {}): Entry {
    return {
        id,
        feed_id: feedId,
        feed_title: '',
        title,
        url: `https://feeds.test/posts/${id}`,
        author: null,
        published_at: null,
        first_seen_at: new Date(Date.parse(AS_OF) - (100 - id) * 3_600_000).toISOString(),
        is_read: false,
        is_starred: false,
        ...state,
    };
}

export function fakeServer({ signedIn = true }: { signedIn?: boolean } = {}) {
    const state = {
        signedIn,
        folders: ['Systems', 'Empty'],
        feeds: [
            feed(1, 'Planner Hints', 'Systems'),
            feed(2, 'A Year of Bread', null),
            feed(3, 'Small Tools Journal', 'Systems', {
                state: 'failing',
                error: 'the address answered 404 Not Found',
                retry_at: '2026-12-13T14:00:00Z',
                since: '2026-12-10T12:00:00Z',
                fetched_at: '2026-12-09T12:00:00Z',
            }),
        ],
        entries: [
            entry(90, 1, 'Why the planner ignored your partial index'),
            entry(80, 2, 'Week 41: a rye that finally rose', { is_starred: true }),
            entry(70, 1, 'Reading EXPLAIN output without guessing', { is_read: true }),
        ],
    };
    const requests: Request[] = [];
    let gate: Promise<void> | null = null;

    const unread = (keep: (item: Entry) => boolean) =>
        state.entries.filter((item) => keep(item) && !item.is_read).length;
    const feedsIn = (folder: string) =>
        state.feeds.filter((item) => item.folder === folder).map((item) => item.feed_id);
    const subscription = (item: Feed): Subscription => ({
        ...item,
        unread: unread((other) => other.feed_id === item.feed_id),
    });
    const listed = (item: Entry): Entry => ({
        ...item,
        feed_title: state.feeds.find((other) => other.feed_id === item.feed_id)?.title ?? '',
    });
    const selected = (fields: Record<string, unknown>) => (item: Entry) =>
        (fields.feed === undefined || item.feed_id === Number(fields.feed)) &&
        (typeof fields.folder !== 'string' || feedsIn(fields.folder).includes(item.feed_id)) &&
        (!fields.starred || item.is_starred);

    function answer(method: string, url: URL, body: Record<string, unknown>): [number, unknown?] {
        const [, resource, id, action] = url.pathname.replace('/web-api', '').split('/');
        const route = `${method} /${resource}${id ? '/:id' : ''}${action ? `/${action}` : ''}`;

        if (route === 'POST /session') {
            if (body.password !== 'password') {
                const refused = 'These credentials do not match our records.';
                return [422, { message: refused, errors: { email: [refused] } }];
            }
            state.signedIn = true;
        } else if (!state.signedIn) {
            return [401, { message: 'Unauthenticated.' }];
        }

        switch (route) {
            case 'GET /session':
            case 'POST /session':
                return [200, { user: { id: 1, name: 'Alice', email: 'alice@example.org' } }];
            case 'DELETE /session':
                state.signedIn = false;
                return [204];
            case 'GET /subscriptions':
                return [200, { subscriptions: state.feeds.map(subscription) }];
            case 'POST /subscriptions': {
                const address = String(body.url);
                if (!address.startsWith('http')) {
                    const refused = 'Enter the address of a feed on the public web, starting with http:// or https://.';
                    return [422, { message: refused, errors: { url: [refused] } }];
                }
                const folder = typeof body.folder === 'string' ? body.folder : null;
                if (folder && !state.folders.includes(folder)) state.folders.push(folder);
                const added = { ...feed(state.feeds.length + 1, address, folder, { state: 'waiting' }), url: address };
                state.feeds.push(added);
                return [201, { feed_id: added.feed_id, title: added.title }];
            }
            case 'PATCH /subscriptions/:id': {
                const changed = state.feeds.find((item) => item.feed_id === Number(id));
                if (!changed) return [404, { message: 'Not found.' }];
                if (typeof body.title === 'string') changed.title = body.title;
                if ('folder' in body) {
                    changed.folder = typeof body.folder === 'string' ? body.folder : null;
                    if (changed.folder && !state.folders.includes(changed.folder)) state.folders.push(changed.folder);
                }
                return [204];
            }
            case 'DELETE /subscriptions/:id':
                state.feeds = state.feeds.filter((item) => item.feed_id !== Number(id));
                state.entries = state.entries.filter((item) => item.feed_id !== Number(id));
                return [204];
            case 'POST /subscriptions/:id/refresh': {
                const refreshed = state.feeds.find((item) => item.feed_id === Number(id));
                if (!refreshed) return [404, { message: 'Not found.' }];
                refreshed.status = { state: 'fetched', at: AS_OF };
                return [200, subscription(refreshed)];
            }
            case 'GET /folders':
                return [
                    200,
                    {
                        folders: state.folders
                            .toSorted()
                            .map((name) => ({ name, unread: unread((item) => feedsIn(name).includes(item.feed_id)) })),
                    },
                ];
            case 'PATCH /folders/:id': {
                const from = decodeURIComponent(id);
                state.folders = state.folders.map((name) => (name === from ? String(body.name) : name));
                for (const item of state.feeds) if (item.folder === from) item.folder = String(body.name);
                return [204];
            }
            case 'DELETE /folders/:id': {
                const removed = decodeURIComponent(id);
                state.folders = state.folders.filter((name) => name !== removed);
                for (const item of state.feeds) if (item.folder === removed) item.folder = null;
                return [204];
            }
            case 'GET /entries': {
                const fields = Object.fromEntries(url.searchParams);
                const entries = state.entries
                    .filter(selected(fields))
                    .filter((item) => fields.unread !== 'true' || !item.is_read)
                    .map(listed);
                return [200, { entries, next: null, as_of: AS_OF }];
            }
            case 'PATCH /entries/:id/state': {
                const changed = state.entries.find((item) => item.id === Number(id));
                if (!changed) return [404, { message: 'Not found.' }];
                if (typeof body.read === 'boolean') changed.is_read = body.read;
                if (typeof body.starred === 'boolean') changed.is_starred = body.starred;
                return [200, listed(changed)];
            }
            case 'POST /stream-reads':
                for (const item of state.entries.filter(selected(body))) {
                    if (item.first_seen_at <= String(body.cutoff)) item.is_read = true;
                }
                return [204];
            default:
                return [404, { message: 'Not found.' }];
        }
    }

    vi.stubGlobal('fetch', async (input: string, init: RequestInit = {}) => {
        const method = init.method ?? 'GET';
        const url = new URL(input, 'http://offprint.test');
        const body = typeof init.body === 'string' ? (JSON.parse(init.body) as Record<string, unknown>) : {};
        requests.push({ method, path: url.pathname.replace('/web-api', '') + url.search, body });
        if (method !== 'GET' && gate) await gate;

        const [status, json] = answer(method, url, body);
        return new Response(json === undefined ? null : JSON.stringify(json), { status });
    });

    return {
        state,
        /** Every request so far, oldest first. */
        requests,
        /** The writes so far, as "METHOD /path". */
        writes: () => requests.filter((request) => request.method !== 'GET'),
        /** Hold every write until the returned function is called, as a slow connection would. */
        holdWrites() {
            let release = () => {};
            gate = new Promise<void>((resolve) => {
                release = resolve;
            });
            return () => {
                gate = null;
                release();
            };
        },
    };
}
