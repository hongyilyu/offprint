import {
    type InfiniteData,
    infiniteQueryOptions,
    MutationCache,
    QueryCache,
    QueryClient,
    queryOptions,
    useIsMutating,
    useMutation,
    useMutationState,
    useQuery,
    useQueryClient,
} from '@tanstack/react-query';
import { useEffect, useState } from 'react';

import {
    api,
    ApiError,
    type Entry,
    type EntryPage,
    errorMessage,
    type Folder,
    type StateChange,
    type Subscription,
    type SubscriptionChange,
} from './api';
import type { Library } from './library';
import { type Stream, streamKey } from './stream';

const LIBRARY_REFRESH_MS = 60_000;
const SESSION = ['session'] as const;
const ENTRIES = ['entries'] as const;
const ENTRY_STATE = ['entry-state'] as const;
const STREAM_READ = ['stream-read'] as const;

// Always stale, so returning to the tab asks again who is signed in: another tab may have signed out or
// signed a different account in.
export const sessionQuery = queryOptions({ queryKey: SESSION, queryFn: api.session, staleTime: 0, retry: false });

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

export function entriesQuery(stream: Stream, unreadOnly: boolean) {
    return infiniteQueryOptions({
        queryKey: [...ENTRIES, streamKey(stream), unreadOnly],
        queryFn: ({ pageParam }) => api.entries(stream, unreadOnly, pageParam),
        initialPageParam: null as number | null,
        getNextPageParam: (page) => page.next,
    });
}

/** A change made from a row or a toolbar has no form to show its failure in, so it names the sentence the
 * page shows instead. */
declare module '@tanstack/react-query' {
    interface Register {
        mutationMeta: { failure?: string };
    }
}

/** The cache for one browser tab. `sessionEnded` runs when a signed-in account's request is refused as signed
 * out, here or because it signed out in another tab. */
export function createQueryClient(sessionEnded: () => void): QueryClient {
    let account: number | null = null;

    const signedOut = (error: Error) => {
        if (!(error instanceof ApiError) || error.status !== 401) return;
        if (account === null) return;
        account = null;
        client.clear();
        sessionEnded();
    };

    const client: QueryClient = new QueryClient({
        queryCache: new QueryCache({
            onError: signedOut,
            onSuccess: (data, query) => {
                if (query.queryKey[0] !== SESSION[0]) return;
                const { user } = data as Awaited<ReturnType<typeof api.session>>;
                // Another account signed in from another tab: nothing read for the first one may stay.
                if (account !== null && account !== user.id) {
                    void client.resetQueries({ predicate: (other) => other.queryKey[0] !== SESSION[0] });
                }
                account = user.id;
            },
        }),
        mutationCache: new MutationCache({
            onError: (error) => {
                signedOut(error);
                // A write is refused with 403 when its CSRF token is stale, which an ended session also
                // causes. Asking who is signed in tells the two apart and renews the token.
                if (error instanceof ApiError && error.status === 403) {
                    void client.invalidateQueries({ queryKey: SESSION });
                }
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

/** The sentence for the latest change that failed with no form to say so, until it is dismissed. */
export function useFailedChange(): { message: string | null; dismiss: () => void } {
    const client = useQueryClient();
    const [message, setMessage] = useState<string | null>(null);

    useEffect(
        () =>
            client.getMutationCache().subscribe((event) => {
                if (event.type !== 'updated' || event.action.type !== 'error') return;
                const failure = event.mutation.meta?.failure;
                const { error } = event.action;
                if (failure && !(error instanceof ApiError && error.status === 401)) {
                    setMessage(`${failure} ${errorMessage(error)}`);
                }
            }),
        [client],
    );

    return { message, dismiss: () => setMessage(null) };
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

function editSubscriptions(client: QueryClient, edit: (subscription: Subscription) => Subscription) {
    client.setQueryData(subscriptionsQuery.queryKey, (subscriptions: Subscription[] | undefined) =>
        subscriptions?.map(edit),
    );
}

/** Sign in, starting from an empty cache so nothing read for another account is shown. */
export function useSignIn() {
    const client = useQueryClient();

    return useMutation({
        mutationFn: api.signIn,
        onSuccess: (session) => {
            client.clear();
            client.setQueryData(SESSION, session);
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

function applyChange(entry: Entry, change: StateChange): Entry {
    return { ...entry, is_read: change.read ?? entry.is_read, is_starred: change.starred ?? entry.is_starred };
}

/** The article as the page shows it: what the cache holds, with the changes still on their way to the server
 * laid over it in the order they were made. A change the server refuses simply stops being laid over. */
export function useShownEntry(entry: Entry): Entry {
    const pending = useMutationState({
        filters: { mutationKey: [...ENTRY_STATE, entry.id], status: 'pending' },
        select: (mutation) => mutation.state.variables as StateChange,
    });

    return pending.reduce(applyChange, entry);
}

/** Mark one article read or unread, or star or unstar it. `shown` is the article as `useShownEntry` gives it.
 * Changes to one article are sent one after another, so the last click is what the server ends up with. */
export function useChangeEntryState(shown: Entry) {
    const client = useQueryClient();

    return useMutation({
        mutationKey: [...ENTRY_STATE, shown.id],
        scope: { id: `entry-${shown.id}` },
        mutationFn: (change: StateChange) => api.changeState(shown.id, change),
        onMutate: async (change) => {
            const after = applyChange(shown, change);
            if (after.is_read === shown.is_read) return;
            // A count read that began before this change would put the old count back.
            await Promise.all([
                client.cancelQueries({ queryKey: subscriptionsQuery.queryKey }),
                client.cancelQueries({ queryKey: foldersQuery.queryKey }),
            ]);
            countUnread(client, shown.feed_id, after.is_read ? -1 : 1);
        },
        onSuccess: (saved) => {
            for (const [key, data] of client.getQueriesData<InfiniteData<EntryPage>>({ queryKey: ENTRIES })) {
                if (data?.pages.some((page) => page.entries.some((entry) => entry.id === saved.id))) {
                    client.setQueryData(key, withState(data, saved));
                }
            }
            // Writing a list marks it fresh, and a list read that began before the server saw this change
            // would put the old state back. So every list is due a re-read, and one in flight starts over.
            void client.invalidateQueries({ queryKey: ENTRIES, refetchType: 'none' });
            void client.refetchQueries({
                queryKey: ENTRIES,
                predicate: (query) => query.state.fetchStatus === 'fetching',
            });
        },
        onError: () => client.invalidateQueries({ queryKey: ENTRIES }),
        // The counts were adjusted by hand above. Read the server's once every change in flight has settled.
        onSettled: () => (client.isMutating({ mutationKey: ENTRY_STATE }) === 1 ? refreshLibrary(client) : undefined),
        meta: { failure: "That change wasn't saved." },
    });
}

/** The list with one article's read and starred state replaced. The list keeps its own name for the feed. */
function withState(data: InfiniteData<EntryPage>, saved: Entry): InfiniteData<EntryPage> {
    return {
        ...data,
        pages: data.pages.map((page) => ({
            ...page,
            entries: page.entries.map((entry) =>
                entry.id === saved.id ? { ...entry, is_read: saved.is_read, is_starred: saved.is_starred } : entry,
            ),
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

export function useMarkStreamRead(stream: Stream) {
    const client = useQueryClient();

    return useMutation({
        mutationKey: STREAM_READ,
        mutationFn: (cutoff: string) => api.markStreamRead(stream, cutoff),
        onSuccess: () => refreshEverything(client),
        meta: { failure: "The articles weren't marked read." },
    });
}

/** A change to one article and a change to a whole stream reach the server in no set order, so each kind
 * waits for the other. This says whether a change of `kind` is still on its way. */
export function useChangeInFlight(kind: 'article' | 'stream'): boolean {
    return useIsMutating({ mutationKey: kind === 'article' ? ENTRY_STATE : STREAM_READ }) > 0;
}

export function useSubscribe() {
    const client = useQueryClient();

    return useMutation({ mutationFn: api.subscribe, onSuccess: () => refreshLibrary(client) });
}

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

// The four hooks below start the reads that follow a change without waiting for them. Each is called by a
// page or dialog that leaves in its own `onSuccess`, and the reads would otherwise unmount it first, which
// drops that callback.

/** Rename a feed or move it. Its row changes as soon as the server accepts. */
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

export function useUnsubscribe(feedId: number) {
    const client = useQueryClient();

    return useMutation({
        mutationFn: () => api.unsubscribe(feedId),
        onSuccess: () => void refreshEverything(client),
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
