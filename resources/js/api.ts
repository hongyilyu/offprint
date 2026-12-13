/** The browser API under /web-api: its JSON shapes and one fetch wrapper that sends the CSRF header. */

export type User = { id: number; name: string; email: string };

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
    /** The body's opening words as plain text. */
    excerpt: string;
    url: string | null;
    author: string | null;
    published_at: string | null;
    first_seen_at: string;
    is_read: boolean;
    is_starred: boolean;
};

export type Article = Entry & { content_html: string; site_url: string | null; folder: string | null };

export function entryTitle(entry: Entry): string {
    return entry.title || 'Untitled article';
}

/** When the entry was published, or when offprint first saw it if the feed doesn't say. */
export function entryDate(entry: Entry): string {
    return entry.published_at ?? entry.first_seen_at;
}

export type EntryPage = { entries: Entry[]; next: number | null; as_of: string };

/** Which entries a reader page lists. */
export type Stream =
    | { kind: 'all' }
    | { kind: 'starred' }
    | { kind: 'feed'; feedId: number }
    | { kind: 'folder'; name: string };

export type StateChange = { read?: boolean; starred?: boolean };

/** A rename, a move to a folder, or a move out of any folder with `folder: null`. A field left out stays. */
export type SubscriptionChange = { title?: string; folder?: string | null };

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

    field(name: string): string | undefined {
        return this.errors[name]?.[0];
    }
}

export const api = {
    session: () => request<Session>('GET', '/session'),
    signIn: (credentials: { email: string; password: string; remember: boolean }) =>
        request<Session>('POST', '/session', credentials),
    signOut: () => send('DELETE', '/session'),

    subscriptions: () => request<{ subscriptions: Subscription[] }>('GET', '/subscriptions'),
    subscribe: (input: { url: string; folder: string | null }) =>
        request<{ feed_id: number; title: string }>('POST', '/subscriptions', input),
    changeSubscription: (feedId: number, change: SubscriptionChange) =>
        send('PATCH', `/subscriptions/${feedId}`, change),
    unsubscribe: (feedId: number) => send('DELETE', `/subscriptions/${feedId}`),

    folders: () => request<{ folders: Folder[] }>('GET', '/folders'),
    renameFolder: (name: string, to: string) => send('PATCH', `/folders/${encodeURIComponent(name)}`, { name: to }),
    deleteFolder: (name: string) => send('DELETE', `/folders/${encodeURIComponent(name)}`),

    entries: (stream: Stream, unreadOnly: boolean, after: number | null) => {
        const query = new URLSearchParams(streamFields(stream));
        if (unreadOnly) query.set('unread', 'true');
        if (after !== null) query.set('after', String(after));
        return request<EntryPage>('GET', `/entries?${query}`);
    },
    article: (id: number) => request<Article>('GET', `/entries/${id}`),
    changeState: (id: number, change: StateChange) => request<Entry>('PATCH', `/entries/${id}/state`, change),
    markStreamRead: (stream: Stream, cutoff: string) =>
        send('POST', '/stream-reads', { ...streamFields(stream), cutoff }),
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

/** A request whose 2xx answer is JSON. */
async function request<T>(method: string, path: string, body?: unknown): Promise<T> {
    const response = await call(method, path, body);

    return (await response.json()) as T;
}

/** A request whose 2xx answer has no body worth reading. */
async function send(method: string, path: string, body?: unknown): Promise<void> {
    await call(method, path, body);
}

async function call(method: string, path: string, body?: unknown): Promise<Response> {
    const headers: Record<string, string> = { Accept: 'application/json' };
    const token = xsrfToken(document.cookie);
    if (token) headers['X-XSRF-TOKEN'] = token;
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
    const errors = 'errors' in body ? fieldErrors(body.errors) : {};
    const retryAfter = Number(response.headers.get('retry-after')) || null;

    return new ApiError(response.status, message, errors, retryAfter);
}

function fieldErrors(errors: unknown): Record<string, string[]> {
    if (typeof errors !== 'object' || errors === null) return {};

    return Object.fromEntries(
        Object.entries(errors).filter(
            (entry): entry is [string, string[]] =>
                Array.isArray(entry[1]) && entry[1].every((message) => typeof message === 'string'),
        ),
    );
}

/** What went wrong: the first error on one of the fields, the server's message, or a sentence saying the
 * server couldn't be reached. */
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
