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
const unread: EntryChange = { entry: article, entryAt: 10, madeAt: 20, change: { read: false } };
const readAgain: EntryChange = { entry: article, entryAt: 10, madeAt: 21, change: { read: true } };
const states = (pages: AskedPage[], confirmed = {}, pending: EntryChange[] = []) =>
    shownEntries(pages, confirmed, pending).map(({ shown, settled, settledAt }) => [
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
    const answered = { 9: { is_read: false, is_starred: false, madeAt: 20, at: 30 } };

    expect(states([page(10)], answered)).toEqual([[false, false, 30]]);
    expect(states([page(40)], answered)).toEqual([[true, true, 40]]);
});

test('changes on their way move a count by where they leave the article, not by each click', () => {
    expect(pendingMoves([unread], {})).toEqual([{ feedId: 1, by: 1 }]);
    expect(pendingMoves([unread, readAgain], {})).toEqual([{ feedId: 1, by: 0 }]);
    expect(pendingMoves([{ ...unread, change: { starred: true } }], {})).toEqual([{ feedId: 1, by: 0 }]);
});

test('once the first of two changes is answered, the second moves the count from that answer', () => {
    const answered = { 9: { is_read: false, is_starred: false, madeAt: 20, at: 30 } };

    expect(pendingMoves([readAgain], answered)).toEqual([{ feedId: 1, by: -1 }]);
    expect(answeredMove(readAgain, answered, article)).toEqual({ feedId: 1, by: -1 });
});

test('an answer that leaves the article as it stood moves nothing, as after an earlier change was refused', () => {
    expect(pendingMoves([readAgain], {})).toEqual([{ feedId: 1, by: 0 }]);
    expect(answeredMove(readAgain, {}, article)).toEqual({ feedId: 1, by: 0 });
    expect(answeredMove(unread, {}, { ...article, is_read: false })).toEqual({ feedId: 1, by: 1 });
});

test('a change made from a row not yet drawn again after an answer starts from the answer', () => {
    const answered = { 9: { is_read: false, is_starred: false, madeAt: 20, at: 30 } };
    // The click came after the answer, from a row that still showed the article as its page had it.
    const stale: EntryChange = { entry: article, entryAt: 10, madeAt: 31, change: { read: true } };

    expect(pendingMoves([stale], answered)).toEqual([{ feedId: 1, by: -1 }]);
    expect(answeredMove(stale, answered, article)).toEqual({ feedId: 1, by: -1 });
});

test('a list is read again if it was asked for while any change was on its way, and is due if only before one', () => {
    const state = { is_read: true, is_starred: true };
    const confirmed = { 9: { ...state, madeAt: 20, at: 40 }, 8: { ...state, madeAt: 35, at: 50 } };

    expect(listAfterChanges(10, confirmed)).toBe('due');
    expect(listAfterChanges(30, confirmed)).toBe('read');
    expect(listAfterChanges(45, confirmed)).toBe('read');
    expect(listAfterChanges(60, confirmed)).toBe('fresh');
    expect(listAfterChanges(10, {})).toBe('fresh');
});
