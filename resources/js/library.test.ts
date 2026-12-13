import { expect, test } from 'vitest';

import type { Subscription } from './api';
import { folderNamed, type Library, withUnreadMoved } from './library';

function feed(feedId: number, folder: string | null, unread: number): Subscription {
    return {
        feed_id: feedId,
        title: `Feed ${feedId}`,
        url: `https://feeds.test/${feedId}.xml`,
        site_url: null,
        folder,
        unread,
        status: { state: 'waiting' },
    };
}

const library: Library = {
    subscriptions: [feed(1, 'Systems', 2), feed(2, 'Systems', 0), feed(3, null, 1)],
    folders: [{ name: 'Systems', unread: 2 }],
};
const counts = ({ subscriptions, folders }: Library) => [...subscriptions, ...folders].map((item) => item.unread);

test("a feed's unread count moves, and its folder's with it", () => {
    const moves = [
        { feedId: 1, by: 1 },
        { feedId: 2, by: 1 },
        { feedId: 3, by: -1 },
    ];

    expect(counts(withUnreadMoved(library, moves))).toEqual([3, 1, 0, 4]);
});

test('a count never goes below zero, whatever the list on screen believed', () => {
    expect(counts(withUnreadMoved(library, [{ feedId: 2, by: -1 }]))).toEqual([2, 0, 1, 2]);
    expect(
        counts(withUnreadMoved({ ...library, folders: [{ name: 'Systems', unread: 0 }] }, [{ feedId: 1, by: -1 }])),
    ).toEqual([1, 0, 1, 0]);
});

test('a typed folder name means the folder of that name, in another case or accent only when none matches exactly', () => {
    expect(folderNamed(['Tech', 'tech'], ' tech ')).toBe('tech');
    expect(folderNamed(['Tech'], 'tech')).toBe('Tech');
    expect(folderNamed(['Café'], 'cafe')).toBe('Café');
    expect(folderNamed(['Tech'], 'Cooking')).toBe('Cooking');
    expect(folderNamed(['Tech'], '  ')).toBeNull();
});
