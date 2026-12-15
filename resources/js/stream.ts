/** A stream is one list of articles: everything, the starred ones, one feed's or one folder's, as the server
 * names the one a page shows. */
export type Stream =
    | { kind: 'all' }
    | { kind: 'starred' }
    | { kind: 'feed'; feed_id: number }
    | { kind: 'folder'; name: string };

/** Whether a stream's page lists every article or only the unread ones. */
export type Show = 'all' | 'unread';

export const ALL = { kind: 'all' } as const satisfies Stream;
export const STARRED = { kind: 'starred' } as const satisfies Stream;

/** The address of a stream's page, keeping the "unread only" choice. */
export function streamHref(stream: Stream, show: Show): string {
    const query = show === 'unread' ? '?show=unread' : '';
    switch (stream.kind) {
        case 'all':
            return `/app${query}`;
        case 'starred':
            return `/app/starred${query}`;
        case 'feed':
            return `/app/feeds/${stream.feed_id}${query}`;
        case 'folder':
            return `/app/folders/${encodeURIComponent(stream.name)}${query}`;
    }
}
