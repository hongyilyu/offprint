/** A stream is one list of articles: everything, the starred ones, one feed's or one folder's. A page address,
 * a query to the server and a cache key are each one view of the same stream, so they are all derived here. */

export type Stream =
    | { kind: 'all' }
    | { kind: 'starred' }
    | { kind: 'feed'; feedId: number }
    | { kind: 'folder'; name: string };

export const ALL: Stream = { kind: 'all' };

/** A string that is equal for equal streams, for cache keys and for comparing two streams. */
export function streamKey(stream: Stream): string {
    switch (stream.kind) {
        case 'all':
        case 'starred':
            return stream.kind;
        case 'feed':
            return `feed:${stream.feedId}`;
        case 'folder':
            return `folder:${stream.name}`;
    }
}

/** The fields that select the stream in `GET /web-api/entries` and `POST /web-api/stream-reads`. */
export function streamFields(stream: Stream): Record<string, string> {
    switch (stream.kind) {
        case 'all':
            return {};
        case 'starred':
            return { starred: 'true' };
        case 'feed':
            return { feed: String(stream.feedId) };
        case 'folder':
            return { folder: stream.name };
    }
}

/** A feed's number from its page address, or null when the address holds something else. */
export function parseFeedId(raw: string): number | null {
    return /^[1-9]\d*$/.test(raw) && Number.isSafeInteger(Number(raw)) ? Number(raw) : null;
}
