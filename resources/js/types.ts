export type Subscription = {
    feed_id: number;
    title: string;
    url: string;
    folder: string | null;
    unread: number;
    status: FeedStatus;
};

/** Where a feed's polling stands. `waiting` has never been fetched, and `queued` has and is due again or was
 * asked for. A failing feed says when its failures began. */
export type FeedStatus =
    | { state: 'waiting' }
    | { state: 'queued' }
    | { state: 'failing'; error: string; retry_at: string; since: string }
    | { state: 'fetched'; at: string };

export type Folder = { name: string; unread: number };

export type Entry = {
    id: number;
    feed_title: string;
    title: string;
    url: string | null;
    published_at: string | null;
    first_seen_at: string;
    is_read: boolean;
    is_starred: boolean;
};
