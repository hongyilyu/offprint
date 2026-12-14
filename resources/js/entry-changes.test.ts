import { expect, test } from 'vitest';

import type { Entry } from './api';
import {
    answeredMove,
    type AskedPage,
    type EntryChange,
    listAfterChanges,
    pendingMoves,
    shownEntries,
} from './entry-changes';

const article: Entry = {
    id: 9,
    feed_id: 1,
    feed_title: 'Planner Hints',
    title: 'Why the planner ignored your partial index',
    url: null,
    author: null,
    published_at: null,
    first_seen_at: '2026-12-13T08:00:00Z',
    is_read: true,
    is_starred: false,
};
const page = (askedAt: number, entry = article): AskedPage => ({ entries: [entry], next: null, as_of: '', askedAt });
const unread: EntryChange = { entry: article, entryAt: 10, from: 'feed', change: { read: false } };
const readAgain: EntryChange = { entry: article, entryAt: 10, from: 'feed', change: { read: true } };
const holds =
    (...held: number[]) =>
    (entryId: number) =>
        held.includes(entryId);
const states = (pages: AskedPage[], confirmed = {}, pending: EntryChange[] = []) =>
    shownEntries('feed', pages, confirmed, pending).map(({ shown, settled, settledAt }) => [
        shown.is_read,
        settled.is_read,
        settledAt,
    ]);

test('a row shows its page, then the changes still on their way in the order they were made', () => {
    expect(states([page(10)])).toEqual([[true, true, 10]]);
    expect(states([page(10)], {}, [unread])).toEqual([[false, true, 10]]);
    expect(states([page(10)], {}, [unread, readAgain])).toEqual([[true, true, 10]]);
});

test("a row shows the server's answer over a page asked for before it, and a page asked for after it over the answer", () => {
    const answered = { 9: { is_read: false, is_starred: false, at: 30 } };

    expect(states([page(10)], answered)).toEqual([[false, false, 30]]);
    expect(states([page(40)], answered)).toEqual([[true, true, 40]]);
});

test('changes on their way move a count by where they leave the article, not by each click', () => {
    expect(pendingMoves([unread], {})).toEqual([{ feedId: 1, by: 1 }]);
    expect(pendingMoves([unread, readAgain], {})).toEqual([{ feedId: 1, by: 0 }]);
    expect(pendingMoves([{ ...unread, change: { starred: true } }], {})).toEqual([{ feedId: 1, by: 0 }]);
});

test('once the first of two changes is answered, the second moves the count from that answer', () => {
    // The same holds whether the second click came before the answer, or after it from a row not yet drawn again.
    const answered = { 9: { is_read: false, is_starred: false, at: 30 } };

    expect(pendingMoves([readAgain], answered)).toEqual([{ feedId: 1, by: -1 }]);
    expect(answeredMove(readAgain, answered, article)).toEqual({ feedId: 1, by: -1 });
});

test('an answer that leaves the article as it stood moves nothing, as after an earlier change was refused', () => {
    expect(pendingMoves([readAgain], {})).toEqual([{ feedId: 1, by: 0 }]);
    expect(answeredMove(readAgain, {}, article)).toEqual({ feedId: 1, by: 0 });
    expect(answeredMove(unread, {}, { ...article, is_read: false })).toEqual({ feedId: 1, by: 1 });
});

test('a list that missed a change keeps its rows if the change was made from it, and is read again if not', () => {
    const answered = [{ entryId: 9, from: 'feed', at: 40 }];

    expect(listAfterChanges('feed', 10, answered, holds(9))).toBe('due');
    expect(listAfterChanges('feed', 30, answered, holds(9))).toBe('due');
    expect(listAfterChanges('starred', 10, answered, holds(9))).toBe('read');
    expect(listAfterChanges('starred', 40, answered, holds(9))).toBe('read');
    expect(listAfterChanges('feed', 41, answered, holds(9))).toBe('fresh');
    expect(listAfterChanges('starred', 41, answered, holds(9))).toBe('fresh');
    expect(listAfterChanges('feed', 10, [], holds(9))).toBe('fresh');
});

test('the list a change was made from is read again once it no longer holds the article', () => {
    const answered = [{ entryId: 9, from: 'feed', at: 40 }];

    expect(listAfterChanges('feed', 30, answered, holds(8))).toBe('read');
    expect(listAfterChanges('feed', 41, answered, holds(8))).toBe('fresh');
});

test('a list is judged against every change answered since it was asked for, not only the latest', () => {
    const answered = [
        { entryId: 9, from: 'starred', at: 30 },
        { entryId: 9, from: 'feed', at: 60 },
    ];

    expect(listAfterChanges('feed', 10, answered, holds(9))).toBe('read');
    expect(listAfterChanges('feed', 40, answered, holds(9))).toBe('due');
    expect(listAfterChanges('starred', 40, answered, holds(9))).toBe('read');
});
