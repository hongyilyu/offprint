import { expect, test } from 'vitest';

import { streamView } from './library';
import type { FeedStatus } from './types';

test("a failing feed's own page is marked as a problem", () => {
    const feed = { feed_id: 7, title: 'Feed', url: 'https://example.com/feed', folder: null, unread: 0 };
    const view = (status: FeedStatus) =>
        streamView({ subscriptions: [{ ...feed, status }], folders: [] }, { kind: 'feed', feed_id: 7 });

    expect(view({ state: 'failing', error: 'timed out', retry_at: '2026-01-01T01:00:00Z', failures: 1 })?.problem).toBe(
        true,
    );
    expect(view({ state: 'fetched', at: '2026-01-01T00:00:00Z' })?.problem).toBe(false);
});
