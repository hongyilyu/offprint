import { expect, test } from 'vitest';

import type { Entry } from './api';
import { type AskedPage, type EntryChange, shownEntries } from './entry-changes';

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
const unread: EntryChange = { entryId: 9, from: 'feed', change: { read: false } };
const readAgain: EntryChange = { entryId: 9, from: 'feed', change: { read: true } };
const states = (pages: AskedPage[], confirmed = {}, pending: EntryChange[] = []) =>
    shownEntries('feed', pages, confirmed, pending).map(({ shown }) => shown.is_read);

test('a row shows its page, then the changes still on their way in the order they were made', () => {
    expect(states([page(10)])).toEqual([true]);
    expect(states([page(10)], {}, [unread])).toEqual([false]);
    expect(states([page(10)], {}, [unread, readAgain])).toEqual([true]);
});

test("a row shows the server's answer over a page asked for before it, and a page asked for after it over the answer", () => {
    const answered = { 9: { is_read: false, is_starred: false, at: 30 } };

    expect(states([page(10)], answered)).toEqual([false]);
    expect(states([page(40)], answered)).toEqual([true]);
});
