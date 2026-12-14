/** Shapes follow `src/http/handlers/web_api/`. */

import { type Stream, streamScope, streamSelection } from './stream';

type User = { id: number; name: string; email: string };

export type Session = { user: User };

export type Subscription = {
    feed_id: number;
    title: string;
    url: string;
    site_url: string | null;
    folder: string | null;
    unread: number;
    status: FeedStatus;
};

/** Where a feed's polling stands. `waiting` has never been fetched, and `queued` has and is due again or was
 * asked for. `refreshing` began at `since`; one that never finished reads as failing. A failing feed says
 * when its failures began and when it last succeeded, if it ever did. */
export type FeedStatus =
    | { state: 'waiting' }
    | { state: 'queued' }
    | { state: 'refreshing'; since: string }
    | { state: 'failing'; error: string; retry_at: string; since: string; fetched_at: string | null }
    | { state: 'fetched'; at: string };

export type Folder = { name: string; unread: number };

export type Entry = {
    id: number;
    feed_id: number;
    feed_title: string;
    title: string;
    url: string | null;
    author: string | null;
    published_at: string | null;
    first_seen_at: string;
    is_read: boolean;
    is_starred: boolean;
};

/** One page of a stream, newest first. `next` is the cursor for the page after it. `as_of` is when the page
 * was read, which marking the stream read takes as its cutoff so later arrivals stay unread. */
export type EntryPage = { entries: Entry[]; next: number | null; as_of: string };

export type StateChange = { read?: boolean; starred?: boolean };

/** A rename, back to the publisher's title with `title: null`, a move to a folder, or a move out of any folder
 * with `folder: null`. A field left out stays. */
export type SubscriptionChange = { title?: string | null; folder?: string | null };

export class ApiError extends Error {
    constructor(
        readonly status: number,
        message: string,
        /** For a 422, each refused field's messages. */
        readonly errors: Record<string, string[]> = {},
    ) {
        super(message);
    }
}

// The account this page's requests are pinned to, or null until someone is signed in. The pin outlives the
// session, since a page is drawn for one account. A browser's tabs share one cookie, so signing in from
// another tab changes who this page's requests are from. Every request names the account it is made for in
// `X-Offprint-Account`, and the server refuses one that arrives as another.
let pinned: number | null = null;

export function pinAccount(userId: number | null) {
    pinned = userId;
}

/** Whether a request was refused because another account is signed in than the one it was pinned to. */
export function isOtherAccount(error: unknown): boolean {
    return error instanceof ApiError && error.status === 409;
}

/** Whether a request failed because nobody is signed in. */
export function isSignedOut(error: unknown): boolean {
    return error instanceof ApiError && error.status === 401;
}

/** The article's address when it is a web page. A feed can carry any scheme, and only these are safe to
 * offer as a link. */
export function entryLink(entry: Entry): string | null {
    return entry.url && /^https?:\/\//i.test(entry.url) ? entry.url : null;
}

export const api = {
    session: () => request<Session>('GET', '/session'),
    signIn: (credentials: { email: string; password: string; remember: boolean }) =>
        request<Session>('POST', '/session', credentials),
    signOut: () => send('DELETE', '/session'),

    subscriptions: async () =>
        (await request<{ subscriptions: Subscription[] }>('GET', '/subscriptions')).subscriptions,
    subscribe: (input: { url: string; folder: string | null }) =>
        request<{ feed_id: number; title: string }>('POST', '/subscriptions', input),
    changeSubscription: (feedId: number, change: SubscriptionChange) =>
        send('PATCH', `/subscriptions/${feedId}`, change),
    unsubscribe: (feedId: number) => send('DELETE', `/subscriptions/${feedId}`),
    /** Fetch one feed now. The answer is the subscription as it stands: fetched, failing, or queued for the
     * next poll. */
    refresh: (feedId: number) => request<Subscription>('POST', `/subscriptions/${feedId}/refresh`),

    folders: async () => (await request<{ folders: Folder[] }>('GET', '/folders')).folders,
    renameFolder: (name: string, to: string) => send('PATCH', `/folders/${encodeURIComponent(name)}`, { name: to }),
    deleteFolder: (name: string) => send('DELETE', `/folders/${encodeURIComponent(name)}`),

    entries: (stream: Stream, unreadOnly: boolean, after: number | null) => {
        const query = new URLSearchParams();
        for (const [field, value] of Object.entries(streamSelection(stream))) query.set(field, String(value));
        if (unreadOnly) query.set('unread', 'true');
        if (after !== null) query.set('after', String(after));
        return request<EntryPage>('GET', `/entries?${query}`);
    },
    changeState: (entryId: number, change: StateChange) => request<Entry>('PATCH', `/entries/${entryId}/state`, change),
    markStreamRead: (stream: Stream, cutoff: string) =>
        send('POST', '/stream-reads', { ...streamScope(stream), cutoff }),
};

/** A request whose 2xx answer is JSON. The server and this file ship in one binary, so the shape is trusted
 * here and nowhere else. */
async function request<T>(method: string, path: string, body?: unknown): Promise<T> {
    const response = await call(method, path, body);

    return (await response.json()) as T;
}

async function send(method: string, path: string, body?: unknown): Promise<void> {
    await call(method, path, body);
}

async function call(method: string, path: string, body?: unknown): Promise<Response> {
    const headers: Record<string, string> = { Accept: 'application/json' };
    const token = xsrfToken(document.cookie);
    if (token) headers['X-XSRF-TOKEN'] = token;
    if (pinned !== null) headers['X-Offprint-Account'] = String(pinned);
    if (body !== undefined) headers['Content-Type'] = 'application/json';

    const response = await fetch(`/web-api${path}`, {
        method,
        headers,
        body: body === undefined ? undefined : JSON.stringify(body),
    });
    if (!response.ok) throw await apiError(response);

    return response;
}

async function apiError(response: Response): Promise<ApiError> {
    const json: unknown = await response.json().catch(() => null);
    const body = typeof json === 'object' && json !== null ? json : {};
    const message =
        'message' in body && typeof body.message === 'string'
            ? body.message
            : `The server answered ${response.status}.`;

    return new ApiError(response.status, message, 'errors' in body ? fieldErrors(body.errors) : {});
}

function fieldErrors(errors: unknown): Record<string, string[]> {
    if (typeof errors !== 'object' || errors === null) return {};

    return Object.fromEntries(
        Object.entries(errors).map(([field, messages]) => [
            field,
            Array.isArray(messages) ? messages.filter((message) => typeof message === 'string') : [],
        ]),
    );
}

/** Whether the server refused this field, so a form can mark the field and not its neighbours. */
export function refusedField(error: Error | null, field: string): boolean {
    return error instanceof ApiError && field in error.errors;
}

/** What went wrong, in words to show: the first error on one of the named fields, the server's message, or a
 * sentence saying the server couldn't be reached. */
export function errorMessage(error: unknown, ...fields: string[]): string {
    if (!(error instanceof ApiError)) return "The server couldn't be reached. Check your connection and try again.";
    for (const field of fields) {
        const message = error.errors[field]?.[0];
        if (message) return message;
    }

    return error.message;
}

/** The CSRF token the server keeps in the `XSRF-TOKEN` cookie, read fresh for every request because it
 * changes when the account signs in or out. */
export function xsrfToken(cookies: string): string | null {
    for (const cookie of cookies.split(';')) {
        const [name, ...value] = cookie.trim().split('=');
        if (name === 'XSRF-TOKEN') return decodeURIComponent(value.join('='));
    }

    return null;
}
