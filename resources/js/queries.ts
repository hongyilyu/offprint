/** What the interface reads from the server and how each change reaches it, over the TanStack Query cache. */

import {
    type InfiniteData,
    infiniteQueryOptions,
    MutationCache,
    QueryCache,
    QueryClient,
    queryOptions,
    useMutation,
    useQuery,
    useQueryClient,
} from '@tanstack/react-query';

import {
    api,
    ApiError,
    type Entry,
    type EntryPage,
    type Folder,
    type Session,
    type StateChange,
    type Subscription,
    type SubscriptionChange,
} from './api';
import type { Library } from './library';
import { type Stream, streamKey } from './stream';

const LIBRARY_REFRESH_MS = 60_000;
const ENTRIES = ['entries'] as const;
const ENTRY_STATE = ['entry-state'] as const;

export const sessionQuery = queryOptions({
    queryKey: ['session'],
    queryFn: api.session,
    staleTime: 5 * 60_000,
    retry: false,
});

/** The account's feeds with their unread counts and fetch status, kept fresh while the page is open. */
const subscriptionsQuery = queryOptions({
    queryKey: ['subscriptions'],
    queryFn: api.subscriptions,
    refetchInterval: LIBRARY_REFRESH_MS,
});

const foldersQuery = queryOptions({
    queryKey: ['folders'],
    queryFn: api.folders,
    refetchInterval: LIBRARY_REFRESH_MS,
});

/** The feeds and folders together, once both have loaded. `error` is the first failure of either. */
export function useLibrary(): { library: Library | undefined; error: Error | null; retry: () => void } {
    const subscriptions = useQuery(subscriptionsQuery);
    const folders = useQuery(foldersQuery);

    return {
        library:
            subscriptions.data && folders.data
                ? { subscriptions: subscriptions.data, folders: folders.data }
                : undefined,
        error: subscriptions.error ?? folders.error,
        retry: () => {
            void subscriptions.refetch();
            void folders.refetch();
        },
    };
}

/** A stream's articles, a page at a time, newest first. */
export function entriesQuery(stream: Stream, unreadOnly: boolean) {
    return infiniteQueryOptions({
        queryKey: [...ENTRIES, streamKey(stream), unreadOnly],
        queryFn: ({ pageParam }) => api.entries(stream, unreadOnly, pageParam),
        initialPageParam: null as number | null,
        getNextPageParam: (page) => page.next,
    });
}

/** A change made from a row or a toolbar has no form to show its failure in, so it names the sentence to show
 * in the page's notice instead. */
declare module '@tanstack/react-query' {
    interface Register {
        mutationMeta: { failure?: string };
    }
}

/** The cache for one browser tab. `sessionEnded` runs when a signed-in account's request is refused as signed
 * out, here or because it signed out in another tab. `failed` receives the sentence for a change that has no
 * form of its own. */
export function createQueryClient(handlers: {
    sessionEnded: () => void;
    failed: (message: string) => void;
}): QueryClient {
    const refused = (error: Error) => {
        if (!(error instanceof ApiError) || error.status !== 401) return false;
        if (client.getQueryData(sessionQuery.queryKey)) {
            client.clear();
            handlers.sessionEnded();
        }
        return true;
    };

    const client: QueryClient = new QueryClient({
        queryCache: new QueryCache({ onError: refused }),
        mutationCache: new MutationCache({
            onError: (error, _variables, _context, mutation) => {
                if (refused(error)) return;
                const failure = mutation.meta?.failure;
                if (failure) handlers.failed(`${failure} ${error instanceof ApiError ? error.message : ''}`.trim());
            },
        }),
        defaultOptions: {
            queries: {
                staleTime: 20_000,
                retry: (failures, error) => !(error instanceof ApiError && error.status < 500) && failures < 2,
            },
        },
    });

    return client;
}

function refreshLibrary(client: QueryClient) {
    return Promise.all([
        client.invalidateQueries({ queryKey: subscriptionsQuery.queryKey }),
        client.invalidateQueries({ queryKey: foldersQuery.queryKey }),
    ]);
}

function refreshEverything(client: QueryClient) {
    return Promise.all([refreshLibrary(client), client.invalidateQueries({ queryKey: ENTRIES })]);
}

/** Sign in, starting from an empty cache so nothing read for another account is shown. */
export function useSignIn() {
    const client = useQueryClient();

    return useMutation({
        mutationFn: api.signIn,
        onSuccess: (session: Session) => {
            client.clear();
            client.setQueryData(sessionQuery.queryKey, session);
        },
    });
}

export function useSignOut() {
    const client = useQueryClient();

    return useMutation({
        mutationFn: api.signOut,
        onSuccess: () => client.clear(),
        meta: { failure: "You weren't signed out." },
    });
}

/** Mark one article read or unread, or star or unstar it. The row changes at once. Changes to one article are
 * sent in the order they were made, so the last click is what the server ends up with. */
export function useChangeEntryState(entry: Entry) {
    const client = useQueryClient();

    return useMutation({
        mutationKey: ENTRY_STATE,
        scope: { id: `entry-${entry.id}` },
        mutationFn: (change: StateChange) => api.changeState(entry.id, change),
        onMutate: async (change) => {
            await client.cancelQueries({ queryKey: ENTRIES });

            const before = cachedEntry(client, entry.id) ?? entry;
            const after: Entry = {
                ...before,
                is_read: change.read ?? before.is_read,
                is_starred: change.starred ?? before.is_starred,
            };
            client.setQueriesData<InfiniteData<EntryPage>>({ queryKey: ENTRIES }, (data) => withEntry(data, after));
            if (after.is_read !== before.is_read) countUnread(client, entry.feed_id, after.is_read ? -1 : 1);
        },
        onError: () => client.invalidateQueries({ queryKey: ENTRIES }),
        // The counts were adjusted by hand above. Read the server's once the last change in flight has settled.
        onSettled: () => (client.isMutating({ mutationKey: ENTRY_STATE }) === 1 ? refreshLibrary(client) : undefined),
        meta: { failure: "That change wasn't saved." },
    });
}

function cachedEntry(client: QueryClient, entryId: number): Entry | undefined {
    for (const [, data] of client.getQueriesData<InfiniteData<EntryPage>>({ queryKey: ENTRIES })) {
        for (const page of data?.pages ?? []) {
            const found = page.entries.find((entry) => entry.id === entryId);
            if (found) return found;
        }
    }

    return undefined;
}

function withEntry(data: InfiniteData<EntryPage> | undefined, changed: Entry): InfiniteData<EntryPage> | undefined {
    if (!data) return data;

    return {
        ...data,
        pages: data.pages.map((page) => ({
            ...page,
            entries: page.entries.map((entry) => (entry.id === changed.id ? changed : entry)),
        })),
    };
}

function countUnread(client: QueryClient, feedId: number, by: number) {
    const folder = client
        .getQueryData(subscriptionsQuery.queryKey)
        ?.find((subscription) => subscription.feed_id === feedId)?.folder;
    const moved = (unread: number) => Math.max(0, unread + by);

    editSubscriptions(client, (subscription) =>
        subscription.feed_id === feedId ? { ...subscription, unread: moved(subscription.unread) } : subscription,
    );
    client.setQueryData(foldersQuery.queryKey, (folders: Folder[] | undefined) =>
        folders?.map((other) => (other.name === folder ? { ...other, unread: moved(other.unread) } : other)),
    );
}

/** Mark a stream's articles read, up to the moment its list was read. */
export function useMarkStreamRead(stream: Stream) {
    const client = useQueryClient();

    return useMutation({
        mutationFn: (cutoff: string) => api.markStreamRead(stream, cutoff),
        onSuccess: () => refreshEverything(client),
        meta: { failure: "The articles weren't marked read." },
    });
}

export function useSubscribe() {
    const client = useQueryClient();

    return useMutation({ mutationFn: api.subscribe, onSuccess: () => refreshLibrary(client) });
}

/** Rename a feed or move it. Its row changes as soon as the server accepts, ahead of the reads that follow. */
export function useChangeSubscription(feedId: number) {
    const client = useQueryClient();

    return useMutation({
        mutationFn: (change: SubscriptionChange) => api.changeSubscription(feedId, change),
        onSuccess: (_saved, change) => {
            editSubscriptions(client, (subscription) =>
                subscription.feed_id === feedId ? { ...subscription, ...change } : subscription,
            );
            void refreshEverything(client);
        },
    });
}

// The three hooks below don't wait for the reads that follow: the page that asked moves to another address in
// its own `onSuccess`, and it must still be on screen to do so.

export function useUnsubscribe(feedId: number) {
    const client = useQueryClient();

    return useMutation({
        mutationFn: () => api.unsubscribe(feedId),
        onSuccess: () => void refreshEverything(client),
    });
}

/** Fetch a feed now. The answer replaces the feed's row, and its new articles are read again. */
export function useRefreshFeed(feedId: number) {
    const client = useQueryClient();

    return useMutation({
        mutationFn: () => api.refresh(feedId),
        onSuccess: (refreshed) => {
            editSubscriptions(client, (subscription) => (subscription.feed_id === feedId ? refreshed : subscription));
            return refreshEverything(client);
        },
    });
}

/** Rename a folder. The folder and its feeds carry the new name as soon as the server accepts, so the page at
 * the new address finds them. */
export function useRenameFolder(name: string) {
    const client = useQueryClient();

    return useMutation({
        mutationFn: (to: string) => api.renameFolder(name, to),
        onSuccess: (_saved, to) => {
            client.setQueryData(foldersQuery.queryKey, (folders: Folder[] | undefined) =>
                folders?.map((folder) => (folder.name === name ? { ...folder, name: to } : folder)),
            );
            editSubscriptions(client, (subscription) =>
                subscription.folder === name ? { ...subscription, folder: to } : subscription,
            );
            void refreshEverything(client);
        },
    });
}

export function useDeleteFolder(name: string) {
    const client = useQueryClient();

    return useMutation({
        mutationFn: () => api.deleteFolder(name),
        onSuccess: () => void refreshEverything(client),
    });
}

function editSubscriptions(client: QueryClient, edit: (subscription: Subscription) => Subscription) {
    client.setQueryData(subscriptionsQuery.queryKey, (subscriptions: Subscription[] | undefined) =>
        subscriptions?.map(edit),
    );
}
