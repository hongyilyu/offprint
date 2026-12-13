/** The whole reader rendered in jsdom against a fake `/web-api`, for tests of focus and navigation. */

import { QueryClientProvider } from '@tanstack/react-query';
import { RouterProvider, createMemoryHistory } from '@tanstack/react-router';
import { act } from 'react';
import { type Root, createRoot } from 'react-dom/client';
import { vi } from 'vite-plus/test';

import { AccountCache } from '../account-cache';
import type { Article, Entry, Subscription } from '../api';
import { createReaderRouter, signInAgain } from '../router';

/** Answers by `METHOD /path?query` under /web-api, as JSON. */
export type FakeApi = Record<string, unknown>;

export function entry(id: number, fields: Partial<Entry> = {}): Entry {
    return {
        id,
        feed_id: 1,
        feed_title: 'Feed',
        title: `Entry ${id}`,
        excerpt: `The body of entry ${id}.`,
        url: null,
        author: null,
        published_at: null,
        first_seen_at: '2026-12-13T12:00:00Z',
        is_read: false,
        is_starred: false,
        ...fields,
    };
}

export function article(id: number, fields: Partial<Article> = {}): Article {
    return { ...entry(id), content_html: '<p>Body</p>', site_url: null, folder: null, ...fields };
}

export function subscription(feedId: number, fields: Partial<Subscription> = {}): Subscription {
    return {
        feed_id: feedId,
        title: `Feed ${feedId}`,
        url: `https://example.org/${feedId}.xml`,
        site_url: null,
        folder: null,
        unread: 0,
        status: { state: 'fetched', at: '2026-12-13T12:00:00Z' },
        ...fields,
    };
}

/** A signed-in account's library: Alice, the given subscriptions, and no folders. */
export function library(subscriptions: Subscription[]): FakeApi {
    return {
        'GET /session': { user: { id: 1, name: 'Alice', email: 'alice@example.org' } },
        'GET /subscriptions': { subscriptions },
        'GET /folders': { folders: [] },
    };
}

/** A request the reader sent: its `METHOD /path?query` key and its JSON body. */
export type SentRequest = { key: string; body: unknown };

export type RenderedReader = {
    router: ReturnType<typeof createReaderRouter>;
    requests: SentRequest[];
    unmount: () => void;
};

/** Render the reader at `path` with a screen as wide as `wide` says. A request the fake API doesn't answer
 * fails the test with its key. */
export async function renderReader(path: string, api: FakeApi, { wide }: { wide: boolean }): Promise<RenderedReader> {
    Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
    vi.stubGlobal('matchMedia', () => ({ matches: wide, addEventListener() {}, removeEventListener() {} }));
    Element.prototype.scrollIntoView = () => {};
    Element.prototype.scrollTo = () => {};
    window.scrollTo = () => {};
    const requests: SentRequest[] = [];
    vi.stubGlobal('fetch', async (url: string, init: RequestInit = {}) => {
        const key = `${init.method ?? 'GET'} ${url.replace(/^\/web-api/, '')}`;
        requests.push({ key, body: typeof init.body === 'string' ? JSON.parse(init.body) : undefined });
        if (!(key in api)) throw new Error(`The fake API has no answer for ${key}`);
        const answer = api[key];
        return answer instanceof Response ? answer : Response.json(answer);
    });

    const accounts = new AccountCache(async () => {
        await router.navigate(signInAgain(router.state.location.href));
    });
    const router = createReaderRouter(accounts, createMemoryHistory({ initialEntries: [path] }));
    const container = document.body.appendChild(document.createElement('div'));
    let root: Root | undefined;
    await act(async () => {
        root = createRoot(container);
        root.render(
            <QueryClientProvider client={accounts.client}>
                <RouterProvider router={router} />
            </QueryClientProvider>,
        );
    });

    return {
        router,
        requests,
        unmount: () => {
            act(() => root?.unmount());
            container.remove();
        },
    };
}
