/** A stream is one list of articles: everything, the starred ones, one feed's or one folder's. What selects it
 * in a request to the server and what keys it in the cache both derive from it here. */

export type Stream =
    | { kind: 'all' }
    | { kind: 'starred' }
    | { kind: 'feed'; feedId: number }
    | { kind: 'folder'; name: string };

export const ALL = { kind: 'all' } as const satisfies Stream;
export const STARRED = { kind: 'starred' } as const satisfies Stream;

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

/** The fields that select a stream in `GET /web-api/entries` and `POST /web-api/stream-reads`. */
export type StreamSelection = { feed?: number; folder?: string; starred?: true };

export function streamSelection(stream: Stream): StreamSelection {
    switch (stream.kind) {
        case 'all':
            return {};
        case 'starred':
            return { starred: true };
        case 'feed':
            return { feed: stream.feedId };
        case 'folder':
            return { folder: stream.name };
    }
}

/** A stream as "mark read" names it. The whole account is named too, so a request that lost its stream can't
 * be taken for one that meant everything. */
export function streamScope(stream: Stream): StreamSelection | { all: true } {
    return stream.kind === 'all' ? { all: true } : streamSelection(stream);
}

export function parseFeedId(raw: string): number | null {
    return /^[1-9]\d*$/.test(raw) && Number.isSafeInteger(Number(raw)) ? Number(raw) : null;
}
