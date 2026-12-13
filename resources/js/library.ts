/** Reading the account's feeds and folders as the sidebar and a stream's heading need them. */

import type { Folder, Subscription } from './api';
import type { Stream } from './stream';

export type Library = { subscriptions: Subscription[]; folders: Folder[] };

/** The feeds with no folder first, then each folder with its feeds. An empty folder is kept. */
export function feedGroups(library: Library): { folder: Folder | null; feeds: Subscription[] }[] {
    const unfiled = library.subscriptions.filter((feed) => feed.folder === null);
    const filed = library.folders.map((folder) => ({
        folder,
        feeds: library.subscriptions.filter((feed) => feed.folder === folder.name),
    }));

    return unfiled.length > 0 ? [{ folder: null, feeds: unfiled }, ...filed] : filed;
}

export function feedIn(library: Library, feedId: number): Subscription | undefined {
    return library.subscriptions.find((feed) => feed.feed_id === feedId);
}

export function failingFeeds(library: Library): Subscription[] {
    return library.subscriptions.filter((feed) => feed.status.state === 'failing');
}

/** How many unread articles a stream holds, or null for the starred list, which the server doesn't count. */
export function unreadIn(library: Library, stream: Stream): number | null {
    switch (stream.kind) {
        case 'all':
            return library.subscriptions.reduce((sum, feed) => sum + feed.unread, 0);
        case 'starred':
            return null;
        case 'feed':
            return feedIn(library, stream.feedId)?.unread ?? 0;
        case 'folder':
            return library.folders.find((folder) => folder.name === stream.name)?.unread ?? 0;
    }
}

/** Whether the feed or folder a stream names is in the library. The two lists always are. */
export function holds(library: Library, stream: Stream): boolean {
    switch (stream.kind) {
        case 'all':
        case 'starred':
            return true;
        case 'feed':
            return feedIn(library, stream.feedId) !== undefined;
        case 'folder':
            return library.folders.some((folder) => folder.name === stream.name);
    }
}

export function streamTitle(library: Library, stream: Stream): string {
    switch (stream.kind) {
        case 'all':
            return 'All articles';
        case 'starred':
            return 'Starred';
        case 'feed':
            return feedIn(library, stream.feedId)?.title ?? 'Feed';
        case 'folder':
            return stream.name;
    }
}
