import { expect, test } from 'vitest';

import { type Stream, streamHref, streamKey } from './stream';

const streams: Stream[] = [
    { kind: 'all' },
    { kind: 'starred' },
    { kind: 'feed', feed_id: 7 },
    { kind: 'folder', name: 'feed:7' },
    { kind: 'folder', name: 'starred' },
];

test('no two streams share a key, even a folder named like another stream', () => {
    expect(new Set(streams.map(streamKey)).size).toBe(streams.length);
});

test("each stream's address keeps the unread choice, with a folder's name as one path segment", () => {
    expect(streams.map((stream) => streamHref(stream, 'all'))).toEqual([
        '/app',
        '/app/starred',
        '/app/feeds/7',
        '/app/folders/feed%3A7',
        '/app/folders/starred',
    ]);
    expect(streamHref({ kind: 'folder', name: 'Tech / Science?' }, 'unread')).toBe(
        '/app/folders/Tech%20%2F%20Science%3F?show=unread',
    );
    expect(streamHref({ kind: 'all' }, 'unread')).toBe('/app?show=unread');
});
