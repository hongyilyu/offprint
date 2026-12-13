/** The browser API under /web-api: its JSON shapes and one fetch wrapper that sends the CSRF header. */

export type User = { id: number; name: string; email: string };

export type Subscription = {
    feed_id: number;
    title: string;
    url: string;
    site_url: string | null;
    folder: string | null;
    unread: number;
    status: FeedStatus;
};

/** Where a feed's polling stands. `refreshing` is a refresh running now or one whose process stopped. */
export type FeedStatus =
    | { state: 'waiting' }
    | { state: 'refreshing' }
    | { state: 'failing'; error: string; retry_at: string }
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

export type Article = Entry & { content_html: string; site_url: string | null; folder: string | null };

export type EntryPage = { entries: Entry[]; next: number | null; as_of: string };

/** Which entries a reader page lists. */
export type Stream =
    | { kind: 'all' }
    | { kind: 'starred' }
    | { kind: 'feed'; feedId: number }
    | { kind: 'folder'; name: string };

export type StateChange = { read?: boolean; starred?: boolean };

/** A response other than 2xx, with the server's message and, for a 422, each field's errors. */
export class ApiError extends Error {
    constructor(
        readonly status: number,
        message: string,
        readonly errors: Record<string, string[]> = {},
        readonly retryAfter: number | null = null,
    ) {
        super(message);
    }

    /** The first error for a field, or the message when the field has none. */
    field(name: string): string | undefined {
        return this.errors[name]?.[0];
    }
}

export const api = {
    session: () => request<{ user: User }>('GET', '/session'),
    signIn: (credentials: { email: string; password: string; remember: boolean }) =>
        request<{ user: User }>('POST', '/session', credentials),
    signOut: () => request<void>('DELETE', '/session'),

    subscriptions: () => request<{ subscriptions: Subscription[] }>('GET', '/subscriptions'),
    subscribe: (input: { url: string; folder: string | null }) =>
        request<{ feed_id: number; title: string }>('POST', '/subscriptions', input),
    changeSubscription: (feedId: number, change: { title?: string; folder?: string | null }) =>
        request<void>('PATCH', `/subscriptions/${feedId}`, change),
    unsubscribe: (feedId: number) => request<void>('DELETE', `/subscriptions/${feedId}`),

    folders: () => request<{ folders: Folder[] }>('GET', '/folders'),
    renameFolder: (name: string, to: string) =>
        request<void>('PATCH', `/folders/${encodeURIComponent(name)}`, { name: to }),
    deleteFolder: (name: string) => request<void>('DELETE', `/folders/${encodeURIComponent(name)}`),

    entries: (stream: Stream, unreadOnly: boolean, after: number | null) => {
        const query = new URLSearchParams(streamFields(stream));
        if (unreadOnly) query.set('unread', 'true');
        if (after !== null) query.set('after', String(after));
        return request<EntryPage>('GET', `/entries?${query}`);
    },
    article: (id: number) => request<Article>('GET', `/entries/${id}`),
    changeState: (id: number, change: StateChange) => request<Entry>('PATCH', `/entries/${id}/state`, change),
    markStreamRead: (stream: Stream, cutoff: string) =>
        request<void>('POST', '/stream-reads', { ...streamFields(stream), cutoff }),
};

function streamFields(stream: Stream): Record<string, string> {
    switch (stream.kind) {
        case 'all':
            return {};
        case 'starred':
            return { starred: 'true' };
        case 'feed':
            return { feed: String(stream.feedId) };
        case 'folder':
            return { folder: stream.name };
    }
}

async function request<T>(method: string, path: string, body?: unknown): Promise<T> {
    const headers: Record<string, string> = { Accept: 'application/json' };
    const token = xsrfToken(document.cookie);
    if (token) headers['X-XSRF-TOKEN'] = token;
    if (body !== undefined) headers['Content-Type'] = 'application/json';

    const response = await fetch(`/web-api${path}`, {
        method,
        headers,
        body: body === undefined ? undefined : JSON.stringify(body),
        credentials: 'same-origin',
    });

    if (response.status === 204) return undefined as T;
    const json: unknown = await response.json().catch(() => null);
    if (!response.ok) throw apiError(response, json);

    return json as T;
}

function apiError(response: Response, json: unknown): ApiError {
    const body = (json ?? {}) as { message?: unknown; errors?: unknown };
    const message = typeof body.message === 'string' ? body.message : `The server answered ${response.status}.`;
    const errors =
        typeof body.errors === 'object' && body.errors !== null ? (body.errors as Record<string, string[]>) : {};
    const retryAfter = Number(response.headers.get('retry-after')) || null;

    return new ApiError(response.status, message, errors, retryAfter);
}

/** What went wrong, in the server's words: the first error on one of the fields, or its message. */
export function errorMessage(error: Error, ...fields: string[]): string {
    if (!(error instanceof ApiError)) return "The server couldn't be reached. Check your connection and try again.";
    for (const field of fields) {
        const message = error.field(field);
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
