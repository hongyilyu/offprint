import { expect, test } from 'vitest';

import { folderNamed, streamView } from './library';

test('a typed folder name means the folder of that name, in another case or accent only when none matches exactly', () => {
    expect(folderNamed(['Tech', 'tech'], ' tech ')).toBe('tech');
    expect(folderNamed(['Tech'], 'tech')).toBe('Tech');
    expect(folderNamed(['Café'], 'cafe')).toBe('Café');
    expect(folderNamed(['Tech'], 'Cooking')).toBe('Cooking');
    expect(folderNamed(['Tech'], '  ')).toBeNull();
});

test("a failing feed's own page is marked as a problem", () => {
    const feed = { feed_id: 7, title: 'Feed', url: 'https://example.com/feed', folder: null, unread: 0 };
    const failing = {
        state: 'failing',
        error: 'timed out',
        retry_at: '2026-01-01T01:00:00Z',
        since: '2026-01-01T00:00:00Z',
    } as const;
    const view = (status: typeof failing | { state: 'queued' }) =>
        streamView({ subscriptions: [{ ...feed, status }], folders: [] }, { kind: 'feed', feed_id: 7 });

    expect(view(failing)?.problem).toBe(true);
    expect(view({ state: 'queued' })?.problem).toBe(false);
});
