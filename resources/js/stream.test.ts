import { expect, test } from 'vitest';

import { parseFeedId, type Stream, streamKey, streamSelection } from './stream';

const streams: Stream[] = [
    { kind: 'all' },
    { kind: 'starred' },
    { kind: 'feed', feedId: 7 },
    { kind: 'folder', name: 'feed:7' },
    { kind: 'folder', name: 'starred' },
];

test('no two streams share a cache key, even a folder named like another stream', () => {
    expect(new Set(streams.map(streamKey)).size).toBe(streams.length);
});

test('each stream selects itself in a request to the server, with a number for a feed', () => {
    expect(streams.map(streamSelection)).toEqual([
        {},
        { starred: true },
        { feed: 7 },
        { folder: 'feed:7' },
        { folder: 'starred' },
    ]);
});

test('only a whole positive number in an address is a feed', () => {
    expect(['12', '0', '-3', '1.5', '12abc', '', '99999999999999999999'].map(parseFeedId)).toEqual([
        12,
        null,
        null,
        null,
        null,
        null,
        null,
    ]);
});
