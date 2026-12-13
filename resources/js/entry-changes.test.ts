import { expect, test } from 'vitest';

import type { Entry } from './api';
import { answeredMove, type AskedPage, type EntryChange, pendingMoves, shownEntries } from './entry-changes';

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
const unread: EntryChange = { entry: article, at: 20, change: { read: false } };
const readAgain: EntryChange = { entry: article, at: 21, change: { read: true } };
const states = (pages: AskedPage[], confirmed = {}, pending: EntryChange[] = []) =>
    shownEntries(pages, confirmed, pending).map(({ entry, settled }) => [entry.is_read, settled.is_read]);

test('a row shows its page, then the changes still on their way in the order they were made', () => {
    expect(states([page(10)])).toEqual([[true, true]]);
    expect(states([page(10)], {}, [unread])).toEqual([[false, true]]);
    expect(states([page(10)], {}, [unread, readAgain])).toEqual([[true, true]]);
});

test("a row shows the server's answer over a page asked for before it, and a page asked for after it over the answer", () => {
    const answered = { 9: { is_read: false, is_starred: false, at: 30 } };

    expect(states([page(10)], answered)).toEqual([[false, false]]);
    expect(states([page(40)], answered)).toEqual([[true, true]]);
});

test('changes on their way move a count by where they leave the article, not by each click', () => {
    expect(pendingMoves([unread], {})).toEqual([{ feedId: 1, by: 1 }]);
    expect(pendingMoves([unread, readAgain], {})).toEqual([{ feedId: 1, by: 0 }]);
    expect(pendingMoves([{ ...unread, change: { starred: true } }], {})).toEqual([{ feedId: 1, by: 0 }]);
});

test('once the first of two changes is answered, the second moves the count from that answer', () => {
    const answered = { 9: { is_read: false, is_starred: false, at: 30 } };

    expect(pendingMoves([readAgain], answered)).toEqual([{ feedId: 1, by: -1 }]);
    expect(answeredMove(readAgain, answered, article)).toEqual({ feedId: 1, by: -1 });
});

test('an answer that leaves the article as it stood moves nothing, as after an earlier change was refused', () => {
    expect(pendingMoves([readAgain], {})).toEqual([{ feedId: 1, by: 0 }]);
    expect(answeredMove(readAgain, {}, article)).toEqual({ feedId: 1, by: 0 });
    expect(answeredMove(unread, {}, { ...article, is_read: false })).toEqual({ feedId: 1, by: 1 });
});
