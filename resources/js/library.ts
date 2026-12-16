import type { Folder, Subscription } from './types';
import { describeStatus, FETCHING, plural } from './format';
import { type Refreshable, type Stream, streamHref } from './stream';

export type Library = { subscriptions: Subscription[]; folders: Folder[] };

function feedsIn(library: Library, folder: string | null): Subscription[] {
    return library.subscriptions.filter((feed) => feed.folder === folder);
}

function unreadOf(feeds: Subscription[]): number {
    return feeds.reduce((sum, feed) => sum + feed.unread, 0);
}

/** The feeds with no folder first, then each folder with its feeds. An empty folder is kept. */
export function feedGroups(library: Library): { folder: Folder | null; feeds: Subscription[] }[] {
    const unfiled = feedsIn(library, null);
    const filed = library.folders.map((folder) => ({ folder, feeds: feedsIn(library, folder.name) }));

    return unfiled.length > 0 ? [{ folder: null, feeds: unfiled }, ...filed] : filed;
}

export function isFailing(feed: Subscription): boolean {
    return feed.status.state === 'failing';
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
};

/** A stream as the library has it, or null for a feed or folder the library lacks. The server answers 404 first
 * when a feed or folder is gone, so null comes only from a removal that races one request. */
export function streamView(library: Library, stream: Extract<Stream, { kind: 'all' | 'starred' }>): StreamView;
export function streamView(library: Library, stream: Stream): StreamView | null;
export function streamView(library: Library, stream: Stream): StreamView | null {
    const nothingYet =
        library.subscriptions.length === 0
            ? 'You don\'t follow any feeds yet. Choose "Subscribe to a feed" to add one.'
            : 'Nothing has arrived here yet. New articles appear after the next fetch.';
    const list = { problem: false, namesFeeds: true, empty: nothingYet, settings: null };

    switch (stream.kind) {
        case 'all': {
            const unread = unreadOf(library.subscriptions);
            return {
                ...list,
                title: 'All articles',
                summary: `${unread} unread across ${plural(library.subscriptions.length, 'feed')}`,
                unread,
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
            const feed = library.subscriptions.find((other) => other.feed_id === stream.feed_id);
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
            const folder = library.folders.find((other) => other.name === stream.name);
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

/** A refresh under way: the stream it fetches, and that stream's feeds when it started, so a feed moved or a folder
 * renamed meanwhile still shows as being fetched. */
export type Refresh = { target: Refreshable; feedIds: number[] };

/** The ids of the feeds whose articles a page lists. Starred has none, since a refresh adds nothing starred. */
export function feedsOf(library: Library, stream: Stream): number[] {
    const ids = (feeds: Subscription[]) => feeds.map((feed) => feed.feed_id);

    switch (stream.kind) {
        case 'all':
            return ids(library.subscriptions);
        case 'starred':
            return [];
        case 'feed':
            return ids(library.subscriptions.filter((feed) => feed.feed_id === stream.feed_id));
        case 'folder':
            return ids(feedsIn(library, stream.name));
    }
}

/** The page's feeds the refresh under way fetches: what the line under the title and the reload at the end read. */
export function coveredFeeds(library: Library, running: Refresh | null, page: Stream): number[] {
    if (!running) return [];

    return feedsOf(library, page).filter((id) => running.feedIds.includes(id));
}

/** The reload that shows a stream's page afresh from its first page, after a write that changes what it lists. */
export const FIRST_PAGE = { only: ['articles', 'as_of', 'library'], reset: ['articles'] };

/** What the page shown when a refresh ends reloads: a page it covered shows what arrived from its first page, and
 * any other page only its library. An error page has no stream. */
export function reloadAfter(library: Library, running: Refresh, page: Stream | undefined) {
    return page && coveredFeeds(library, running, page).length > 0 ? FIRST_PAGE : { only: ['library'] };
}

/** Whether `target`'s button shows a refresh running: the refresh's own target does until it ends, even once its
 * scope gains a feed, and any other target does while the refresh fetches every one of its feeds. */
export function refreshes(library: Library, running: Refresh | null, target: Refreshable): boolean {
    if (!running) return false;
    if (streamHref(running.target, 'all') === streamHref(target, 'all')) return true;
    const feeds = feedsOf(library, target);

    return feeds.length > 0 && feeds.every((id) => running.feedIds.includes(id));
}

/** What a screen reader hears as a refresh starts. */
export function refreshingAnnouncement(library: Library, target: Refreshable): string {
    return target.kind === 'all'
        ? 'Refreshing all feeds.'
        : `Refreshing ${streamView(library, target)?.title ?? 'feeds'}.`;
}

/** The line under a page's title while the refresh under way fetches any of the page's feeds. */
export function fetchingLine(library: Library, running: Refresh | null, page: Stream): string | null {
    const covered = coveredFeeds(library, running, page).length;
    if (covered === 0) return null;

    return page.kind === 'feed' ? FETCHING : `Fetching ${plural(covered, 'feed')}.`;
}
