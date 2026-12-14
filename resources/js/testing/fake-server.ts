import { vi } from 'vitest';

import type { Entry, FeedStatus, Subscription } from '../api';

/** An in-memory stand-in for /web-api that answers `fetch` as the handlers in `src/http/handlers/web_api/`
 * do, for one account at a time. */

type Feed = Omit<Subscription, 'unread'>;
/** `madeFor` is the account the request names, as the page's `X-Offprint-Account` header gives it. */
type Sent = { method: string; path: string; body: Record<string, unknown>; madeFor: string | null };
type Answer = [status: number, body?: unknown];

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

const refusal = (field: string, message: string): Answer => [422, { message, errors: { [field]: [message] } }];
const FOLDER_NAME = "A folder name can't be empty, . or .., and can have at most 255 characters and no NUL character.";
const notFound: Answer = [404, { message: 'Not found.' }];

export function fakeServer({ signedIn = true, pageSize = 50 }: { signedIn?: boolean; pageSize?: number } = {}) {
    const state = {
        signedIn,
        /** While true, "Fetch now" is put off to the next poll, as when another refresh holds the lock. */
        pollerBusy: false,
        user: { id: 1, name: 'Alice', email: 'alice@example.org' },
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
    /** Each feed's title as its publisher gives it, which a rename covers and `title: null` brings back. */
    const published = new Map(state.feeds.map((item) => [item.feed_id, item.title]));
    const requests: Sent[] = [];
    const refused = new Map<string, { status: number; times: number }>();
    /** A request waits at a gate before the server sees it, or once `seen`, on its way back. */
    type Gate = { route: string | null; seen: boolean; open: Promise<void> };
    const gates = new Set<Gate>();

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
    /** The name as the server stores it, trimmed, or null for one it refuses. */
    const folderName = (raw: unknown) => {
        const name = typeof raw === 'string' ? raw.trim() : '';
        return ['', '.', '..'].includes(name) || name.length > 255 ? null : name;
    };
    const file = (name: string) => {
        if (!state.folders.includes(name)) state.folders.push(name);
    };

    function answer(
        route: string,
        id: string,
        url: URL,
        body: Record<string, unknown>,
        madeFor: string | null,
    ): Answer {
        if (route === 'POST /session') {
            if (body.password !== 'password') return refusal('email', 'These credentials do not match our records.');
            state.signedIn = true;
        } else if (!state.signedIn) {
            return [401, { message: 'Unauthenticated.' }];
        } else if (madeFor !== null && Number(madeFor) !== state.user.id) {
            return [409, { message: 'Another account is signed in.' }];
        }

        switch (route) {
            case 'GET /session':
            case 'POST /session':
                return [200, { user: state.user }];
            case 'DELETE /session':
                state.signedIn = false;
                return [204];
            case 'GET /subscriptions':
                return [200, { subscriptions: state.feeds.map(subscription) }];
            case 'POST /subscriptions': {
                const address = String(body.url);
                if (!address.startsWith('http')) {
                    return refusal(
                        'url',
                        'Enter the address of a feed on the public web, starting with http:// or https://.',
                    );
                }
                const folder = body.folder === null || body.folder === undefined ? null : folderName(body.folder);
                if (typeof body.folder === 'string' && !folder) return refusal('folder', FOLDER_NAME);
                if (folder) file(folder);
                const added = { ...feed(state.feeds.length + 1, address, folder, { state: 'waiting' }), url: address };
                state.feeds.push(added);
                published.set(added.feed_id, added.title);
                return [201, { feed_id: added.feed_id, title: added.title }];
            }
            case 'PATCH /subscriptions/:id': {
                const changed = state.feeds.find((item) => item.feed_id === Number(id));
                if (!changed) return notFound;
                if ('title' in body && body.title !== null && (typeof body.title !== 'string' || !body.title.trim())) {
                    return refusal(
                        'title',
                        "A title can't be empty, and can have at most 255 characters and no NUL character.",
                    );
                }
                if ('folder' in body && body.folder !== null && !folderName(body.folder)) {
                    return refusal('folder', FOLDER_NAME);
                }
                if (typeof body.title === 'string') changed.title = body.title.trim();
                if (body.title === null) changed.title = published.get(changed.feed_id) ?? changed.url;
                if ('folder' in body) {
                    changed.folder = folderName(body.folder);
                    if (changed.folder) file(changed.folder);
                }
                return [204];
            }
            case 'DELETE /subscriptions/:id':
                if (!state.feeds.some((item) => item.feed_id === Number(id))) return notFound;
                state.feeds = state.feeds.filter((item) => item.feed_id !== Number(id));
                state.entries = state.entries.filter((item) => item.feed_id !== Number(id));
                return [204];
            case 'POST /subscriptions/:id/refresh': {
                const refreshed = state.feeds.find((item) => item.feed_id === Number(id));
                if (!refreshed) return notFound;
                refreshed.status = state.pollerBusy ? { state: 'queued' } : { state: 'fetched', at: AS_OF };
                return [state.pollerBusy ? 202 : 200, subscription(refreshed)];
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
                const to = folderName(body.name);
                if (!to) return refusal('name', FOLDER_NAME);
                if (!state.folders.includes(from)) return notFound;
                if (to !== from && state.folders.includes(to))
                    return refusal('name', 'You already have a folder with this name.');
                state.folders = state.folders.map((name) => (name === from ? to : name));
                for (const item of state.feeds) if (item.folder === from) item.folder = to;
                return [204];
            }
            case 'DELETE /folders/:id': {
                const removed = decodeURIComponent(id);
                if (!state.folders.includes(removed)) return notFound;
                state.folders = state.folders.filter((name) => name !== removed);
                for (const item of state.feeds) if (item.folder === removed) item.folder = null;
                return [204];
            }
            case 'GET /entries': {
                const fields = Object.fromEntries(url.searchParams);
                if (fields.folder !== undefined && !folderName(fields.folder)) return refusal('folder', FOLDER_NAME);
                const after = fields.after === undefined ? Infinity : Number(fields.after);
                const matching = state.entries
                    .filter(selected(fields))
                    .filter((item) => fields.unread !== 'true' || !item.is_read)
                    .filter((item) => item.id < after)
                    .toSorted((a, b) => b.id - a.id);
                const page = matching.slice(0, pageSize);
                const next = matching.length > pageSize ? (page.at(-1)?.id ?? null) : null;
                return [200, { entries: page.map(listed), next, as_of: AS_OF }];
            }
            case 'PATCH /entries/:id/state': {
                const changed = state.entries.find((item) => item.id === Number(id));
                if (!changed) return notFound;
                if (typeof body.read === 'boolean') changed.is_read = body.read;
                if (typeof body.starred === 'boolean') changed.is_starred = body.starred;
                return [200, listed(changed)];
            }
            case 'POST /stream-reads':
                if (body.folder !== undefined && !folderName(body.folder)) return refusal('folder', FOLDER_NAME);
                if (
                    [body.feed !== undefined, body.folder !== undefined, body.starred, body.all].filter(Boolean)
                        .length !== 1
                ) {
                    return refusal('all', 'Name one stream to mark read: a feed, a folder, the starred page, or all.');
                }
                for (const item of state.entries.filter(selected(body))) {
                    if (item.first_seen_at <= String(body.cutoff)) item.is_read = true;
                }
                return [204];
            default:
                return notFound;
        }
    }

    vi.stubGlobal('fetch', async (input: string, init: RequestInit = {}) => {
        const method = init.method ?? 'GET';
        const url = new URL(input, 'http://offprint.test');
        const body = typeof init.body === 'string' ? (JSON.parse(init.body) as Record<string, unknown>) : {};
        const [, resource, id = '', action] = url.pathname.replace('/web-api', '').split('/');
        const route = `${method} /${resource}${id ? '/:id' : ''}${action ? `/${action}` : ''}`;
        const madeFor = new Headers(init.headers).get('X-Offprint-Account');
        requests.push({ method, path: url.pathname.replace('/web-api', '') + url.search, body, madeFor });
        const waits = [...gates].filter((gate) => (gate.route === null ? method !== 'GET' : gate.route === route));
        await Promise.all(waits.filter((gate) => !gate.seen).map((gate) => gate.open));

        const refusing = refused.get(route);
        if (refusing && (refusing.times -= 1) === 0) refused.delete(route);
        const [code, json] = refusing
            ? [refusing.status, { message: `Refused with ${refusing.status}.` }]
            : answer(route, id, url, body, madeFor);
        await Promise.all(waits.filter((gate) => gate.seen).map((gate) => gate.open));
        return new Response(json === undefined ? null : JSON.stringify(json), { status: code });
    });

    return {
        state,
        requests,
        writes: () => requests.filter((request) => request.method !== 'GET'),
        /** Hold every write, or every request to `route`, until the returned function is called, as a slow
         * connection would. With `seen`, the server answers at once and the answer is what is held. */
        hold(route: string | null = null, { seen = false } = {}) {
            let release = () => {};
            const gate: Gate = {
                route,
                seen,
                open: new Promise<void>((resolve) => {
                    release = resolve;
                }),
            };
            gates.add(gate);
            return () => {
                gates.delete(gate);
                release();
            };
        },
        /** Answer a route such as "PATCH /entries/:id/state" with `status`, `times` times or until the
         * returned function is called. */
        refuse(route: string, status: number, times = Infinity) {
            refused.set(route, { status, times });
            return () => void refused.delete(route);
        },
    };
}
