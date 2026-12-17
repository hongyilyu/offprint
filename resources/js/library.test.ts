import { expect, test } from 'vitest';

import {
    feedsOf,
    fetchingLine,
    type Library,
    type Refresh,
    refreshes,
    refreshingAnnouncement,
    reloadAfter,
    streamView,
} from './library';
import { ALL, STARRED, type Stream } from './stream';
import type { FeedStatus } from './types';

test("a failing feed's own page is marked as a problem", () => {
    const feed = {
        feed_id: 7,
        title: 'Feed',
        url: 'https://example.com/feed',
        folder: null,
        unread: 0,
        icon_url: null,
    };
    const view = (status: FeedStatus) =>
        streamView({ subscriptions: [{ ...feed, status }], folders: [] }, { kind: 'feed', feed_id: 7 });

    expect(view({ state: 'failing', error: 'timed out', retry_at: '2026-01-01T01:00:00Z', failures: 1 })?.problem).toBe(
        true,
    );
    expect(view({ state: 'fetched', at: '2026-01-01T00:00:00Z' })?.problem).toBe(false);
});

const status: FeedStatus = { state: 'fetched', at: '2026-01-01T00:00:00Z' };
const subscription = (feed_id: number, folder: string | null) => ({
    feed_id,
    title: `Feed ${feed_id}`,
    url: `https://example.com/${feed_id}`,
    folder,
    unread: 0,
    status,
    icon_url: null,
});
const library: Library = {
    subscriptions: [subscription(1, null), subscription(2, 'Tech'), subscription(3, 'Tech')],
    folders: [
        { name: 'Tech', unread: 0 },
        { name: 'Empty', unread: 0 },
    ],
};
const tech = { kind: 'folder', name: 'Tech' } as const satisfies Stream;
const feed = (feed_id: number) => ({ kind: 'feed', feed_id }) as const satisfies Stream;
/** A refresh of `target` started on `library`. */
const refreshing = (target: Refresh['target']): Refresh => ({ target, feedIds: feedsOf(library, target) });

test("a page's feeds are those whose articles it lists", () => {
    expect(feedsOf(library, ALL)).toEqual([1, 2, 3]);
    expect(feedsOf(library, tech)).toEqual([2, 3]);
    expect(feedsOf(library, { kind: 'folder', name: 'Empty' })).toEqual([]);
    expect(feedsOf(library, feed(2))).toEqual([2]);
    expect(feedsOf(library, feed(9))).toEqual([]);
    expect(feedsOf(library, STARRED)).toEqual([]);
});

test('a page says it is fetching while the refresh under way covers any of its feeds', () => {
    expect(fetchingLine(library, refreshing(ALL), feed(1))).toBe('Fetching now.');
    expect(fetchingLine(library, refreshing(ALL), tech)).toBe('Fetching 2 feeds.');
    expect(fetchingLine(library, refreshing(tech), ALL)).toBe('Fetching 2 feeds.');
    expect(fetchingLine(library, refreshing(feed(2)), tech)).toBe('Fetching 1 feed.');
    expect(fetchingLine(library, refreshing(feed(2)), feed(2))).toBe('Fetching now.');
    expect(fetchingLine(library, refreshing(feed(2)), feed(1))).toBeNull();
    expect(fetchingLine(library, refreshing(tech), feed(1))).toBeNull();
    expect(fetchingLine(library, refreshing(ALL), STARRED)).toBeNull();
    expect(fetchingLine(library, null, feed(1))).toBeNull();
});

test('a refresh covers the feeds it started with, wherever they are filed since', () => {
    const running = refreshing(tech);
    const moved: Library = {
        subscriptions: [subscription(1, null), subscription(2, 'Science'), subscription(3, 'Tech')],
        folders: [
            { name: 'Science', unread: 0 },
            { name: 'Tech', unread: 0 },
        ],
    };

    expect(fetchingLine(moved, running, feed(2))).toBe('Fetching now.');
    expect(fetchingLine(moved, running, { kind: 'folder', name: 'Science' })).toBe('Fetching 1 feed.');
    expect(fetchingLine(moved, running, tech)).toBe('Fetching 1 feed.');
});

test('the page shown when a refresh ends reloads its articles only when the refresh covered it', () => {
    const arrivals = { only: ['articles', 'as_of', 'library'], reset: ['articles'] };
    const libraryOnly = { only: ['library'] };

    expect(reloadAfter(library, refreshing(feed(2)), tech)).toEqual(arrivals);
    expect(reloadAfter(library, refreshing(ALL), feed(1))).toEqual(arrivals);
    expect(reloadAfter(library, refreshing(tech), feed(1))).toEqual(libraryOnly);
    expect(reloadAfter(library, refreshing(ALL), STARRED)).toEqual(libraryOnly);
    expect(reloadAfter(library, refreshing(ALL), undefined)).toEqual(libraryOnly);
});

test('a screen reader hears what a refresh fetches as it starts', () => {
    expect(refreshingAnnouncement(library, ALL)).toBe('Refreshing all feeds.');
    expect(refreshingAnnouncement(library, tech)).toBe('Refreshing Tech.');
    expect(refreshingAnnouncement(library, feed(2))).toBe('Refreshing Feed 2.');
});

test('a refresh button shows it running while the refresh under way fetches every one of its feeds', () => {
    expect(refreshes(library, refreshing(ALL), feed(1))).toBe(true);
    expect(refreshes(library, refreshing(ALL), tech)).toBe(true);
    expect(refreshes(library, refreshing(tech), feed(2))).toBe(true);
    expect(refreshes(library, refreshing(tech), ALL)).toBe(false);
    expect(refreshes(library, refreshing(feed(2)), tech)).toBe(false);
    expect(refreshes(library, refreshing(ALL), { kind: 'folder', name: 'Empty' })).toBe(false);
    expect(refreshes(library, null, feed(1))).toBe(false);
});

test('the refresh under way keeps its own button running after its scope gains a feed, and starts no other', () => {
    const grown: Library = { ...library, subscriptions: [...library.subscriptions, subscription(4, 'Tech')] };

    expect(refreshes(grown, refreshing(ALL), ALL)).toBe(true);
    expect(refreshes(grown, refreshing(tech), tech)).toBe(true);
    expect(refreshes(grown, refreshing(ALL), feed(4))).toBe(false);
    expect(refreshes(grown, refreshing(ALL), tech)).toBe(false);
});
