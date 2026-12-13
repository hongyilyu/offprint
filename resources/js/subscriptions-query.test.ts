// @vitest-environment jsdom
// TanStack Query runs no refetch interval where there is no `window`, so this runs in jsdom.
import { QueryClient, QueryObserver } from '@tanstack/react-query';
import { afterEach, describe, expect, it, vi } from 'vite-plus/test';

import type { FeedStatus, Subscription } from './api';
import { subscriptionsQuery } from './queries';

function feed(status: FeedStatus): Subscription {
    return {
        feed_id: 1,
        title: 'New',
        url: 'https://example.org/feed.xml',
        site_url: null,
        folder: null,
        unread: 0,
        status,
    };
}

function serve(...answers: Subscription[][]) {
    const fetch = vi.fn(async () => Response.json({ subscriptions: answers.shift() ?? [] }));
    vi.stubGlobal('fetch', fetch);
    return fetch;
}

afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
});

describe('subscriptionsQuery', () => {
    it('checks again every 15 seconds while a feed waits for its first fetch, and then stops', async () => {
        vi.useFakeTimers();
        const fetched: FeedStatus = { state: 'fetched', at: '2026-12-13T12:00:00Z' };
        const fetch = serve([feed({ state: 'waiting' })], [feed({ state: 'refreshing' })], [feed(fetched)]);
        const observer = new QueryObserver(new QueryClient(), subscriptionsQuery);
        const unsubscribe = observer.subscribe(() => {});

        await vi.advanceTimersByTimeAsync(0);
        expect(fetch).toHaveBeenCalledTimes(1);
        await vi.advanceTimersByTimeAsync(15_000);
        expect(fetch).toHaveBeenCalledTimes(2);
        await vi.advanceTimersByTimeAsync(15_000);
        expect(fetch).toHaveBeenCalledTimes(3);
        await vi.advanceTimersByTimeAsync(60_000);
        expect(fetch).toHaveBeenCalledTimes(3);
        unsubscribe();
    });

    it("reloads the lists once a feed's first fetch has finished", async () => {
        serve([feed({ state: 'fetched', at: '2026-12-13T12:00:00Z' })]);
        const client = new QueryClient();
        client.setQueryData(['subscriptions'], [feed({ state: 'waiting' })]);
        client.setQueryData(['entries', { kind: 'feed', feedId: 1 }, true], { pages: [], pageParams: [] });

        await client.fetchQuery({ ...subscriptionsQuery, staleTime: 0 });

        expect(client.getQueryState(['entries', { kind: 'feed', feedId: 1 }, true])?.isInvalidated).toBe(true);
    });
});
