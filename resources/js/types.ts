export type Subscription = {
    feed_id: number;
    title: string;
    url: string;
    folder: string | null;
    unread: number;
    status: FeedStatus;
    /** The feed's icon on offprint's own origin, or `null` when offprint stores none. */
    icon_url: string | null;
};

/** Where a feed's polling stands. `waiting` has never been fetched. */
export type FeedStatus =
    | { state: 'waiting' }
    | { state: 'failing'; error: string; retry_at: string; failures: number }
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

export type AppPassword = {
    id: number;
    label: string;
    created_at: string;
};

export type IssuedAppPassword = {
    id: number;
    label: string;
    secret: string;
    created_at: string;
};
