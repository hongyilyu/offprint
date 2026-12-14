import type { Folder, Subscription } from './api';
import { describeStatus, plural } from './format';
import type { Stream } from './stream';

export type Library = { subscriptions: Subscription[]; folders: Folder[] };

/** The account's folders, plus any folder a feed names that the folder list doesn't hold yet, as happens
 * between filing a feed in a new folder and the next read of the folders. */
function foldersOf(library: Library): Folder[] {
    const known = new Set(library.folders.map((folder) => folder.name));
    const named = new Set(library.subscriptions.map((feed) => feed.folder).filter((name) => name !== null));
    const pending = [...named]
        .filter((name) => !known.has(name))
        .map((name) => ({ name, unread: unreadOf(feedsIn(library, name)) }));

    return [...library.folders, ...pending];
}

function feedsIn(library: Library, folder: string | null): Subscription[] {
    return library.subscriptions.filter((feed) => feed.folder === folder);
}

function unreadOf(feeds: Subscription[]): number {
    return feeds.reduce((sum, feed) => sum + feed.unread, 0);
}

/** One feed's unread count going up or down, by a change to one of its articles. */
export type UnreadMove = { feedId: number; by: number };

/** The library with those moves made. No feed's count goes below zero, and each folder's count moves by as
 * much as its feeds' did. */
export function withUnreadMoved(library: Library, moves: UnreadMove[]): Library {
    const byFeed = new Map<number, number>();
    for (const { feedId, by } of moves) byFeed.set(feedId, (byFeed.get(feedId) ?? 0) + by);
    const subscriptions = library.subscriptions.map((feed) => ({
        ...feed,
        unread: Math.max(0, feed.unread + (byFeed.get(feed.feed_id) ?? 0)),
    }));
    const byFolder = new Map<string, number>();
    library.subscriptions.forEach((feed, index) => {
        if (feed.folder === null) return;
        byFolder.set(feed.folder, (byFolder.get(feed.folder) ?? 0) + subscriptions[index].unread - feed.unread);
    });

    return {
        subscriptions,
        folders: library.folders.map((folder) => ({
            ...folder,
            unread: Math.max(0, folder.unread + (byFolder.get(folder.name) ?? 0)),
        })),
    };
}

/** The feeds with no folder first, then each folder with its feeds. An empty folder is kept. */
export function feedGroups(library: Library): { folder: Folder | null; feeds: Subscription[] }[] {
    const unfiled = feedsIn(library, null);
    const filed = foldersOf(library).map((folder) => ({ folder, feeds: feedsIn(library, folder.name) }));

    return unfiled.length > 0 ? [{ folder: null, feeds: unfiled }, ...filed] : filed;
}

export function isFailing(feed: Subscription): boolean {
    return feed.status.state === 'failing';
}

// Two folder names are the same whatever their case or accents, as the folder field's list finds them.
// Punctuation still tells names apart, which the list ignores.
const names = new Intl.Collator(undefined, { usage: 'search', sensitivity: 'base' });

export function sameFolderName(a: string, b: string): boolean {
    return names.compare(a.trim(), b.trim()) === 0;
}

/** The folder a typed name means: the account's folder of that name, however its case and accents were
 * typed, or a new one. null for no folder. */
export function folderNamed(folders: string[], typed: string): string | null {
    const name = typed.trim();
    if (folders.includes(name)) return name;

    return folders.find((folder) => sameFolderName(folder, name)) ?? (name || null);
}

/** What a stream's page says about it. The sidebar's All articles and Starred lines say the same. */
export type StreamView = {
    title: string;
    /** The line under the title. `problem` says it reports a failure. */
    summary: string;
    problem: boolean;
    /** null for the starred list, which the server doesn't count. */
    unread: number | null;
    /** Whether each article names its feed, which one feed's page doesn't need. */
    namesFeeds: boolean;
    /** What the page says when the stream holds no articles at all. */
    empty: string;
    settings: { kind: 'feed'; feed: Subscription } | { kind: 'folder'; name: string; feedCount: number } | null;
    /** The failing feeds the page calls out: all of them on the front page, none elsewhere. */
    failing: Subscription[];
};

/** A stream as the library has it, or null for a feed or folder the account doesn't have. */
export function streamView(library: Library, stream: Extract<Stream, { kind: 'all' | 'starred' }>): StreamView;
export function streamView(library: Library, stream: Stream): StreamView | null;
export function streamView(library: Library, stream: Stream): StreamView | null {
    const nothingYet =
        library.subscriptions.length === 0
            ? 'You don\'t follow any feeds yet. Choose "Subscribe to a feed" to add one.'
            : 'Nothing has arrived here yet. New articles appear after the next fetch.';
    const list = { problem: false, namesFeeds: true, empty: nothingYet, settings: null, failing: [] };

    switch (stream.kind) {
        case 'all': {
            const unread = unreadOf(library.subscriptions);
            return {
                ...list,
                title: 'All articles',
                summary: `${unread} unread across ${plural(library.subscriptions.length, 'feed')}`,
                unread,
                failing: library.subscriptions.filter(isFailing),
            };
        }
        case 'starred':
            return {
                ...list,
                title: 'Starred',
                summary: 'Articles you starred here or in your reader',
                unread: null,
                empty: 'Nothing is starred. Star an article here or in your reader to keep it.',
            };
        case 'feed': {
            const feed = library.subscriptions.find((other) => other.feed_id === stream.feedId);
            if (!feed) return null;
            return {
                ...list,
                title: feed.title,
                summary: describeStatus(feed.status),
                problem: isFailing(feed),
                unread: feed.unread,
                namesFeeds: false,
                settings: { kind: 'feed', feed },
            };
        }
        case 'folder': {
            const folder = foldersOf(library).find((other) => other.name === stream.name);
            if (!folder) return null;
            const feedCount = feedsIn(library, folder.name).length;
            return {
                ...list,
                title: folder.name,
                summary: `${plural(feedCount, 'feed')}, ${folder.unread} unread`,
                unread: folder.unread,
                settings: { kind: 'folder', name: folder.name, feedCount },
            };
        }
    }
}
