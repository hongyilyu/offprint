import {
    type InfiniteData,
    infiniteQueryOptions,
    type Mutation,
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
import { createContext, use, useEffect, useState } from 'react';

import {
    api,
    ApiError,
    drawFor,
    type Entry,
    errorMessage,
    type Folder,
    isOtherAccount,
    isSignedOut,
    type StateChange,
    type Subscription,
    type SubscriptionChange,
} from './api';
import {
    answeredMove,
    type AskedPage,
    type ConfirmedEntries,
    type EntryChange,
    pendingMoves,
    type ShownEntry,
    shownEntries,
} from './entry-changes';
import { type Library, withUnreadMoved } from './library';
import { type Stream, streamKey } from './stream';

const LIBRARY_REFRESH_MS = 60_000;
const SESSION = ['session'] as const;
const ENTRIES = ['entries'] as const;
const ENTRY_STATE = ['entry-state'] as const;
const STREAM_READ = ['stream-read'] as const;

// Who is signed in doesn't go stale with time. It is asked again each time the page is shown again, which is
// when another tab may have changed it.
export const sessionQuery = queryOptions({
    queryKey: SESSION,
    queryFn: api.session,
    staleTime: Infinity,
    refetchOnWindowFocus: 'always',
    retry: false,
});

/** The library is not read while a change to an article is on its way. Its unread counts were adjusted by
 * hand for that change, and a read taken meanwhile could put the old count back under the changed row. */
async function afterArticleChanges(client: QueryClient, signal: AbortSignal): Promise<void> {
    while (client.isMutating({ mutationKey: ENTRY_STATE }) > 0) {
        await new Promise<void>((resolve) => {
            const stop = client.getMutationCache().subscribe(() => {
                stop();
                resolve();
            });
        });
    }
    signal.throwIfAborted();
}

const subscriptionsQuery = queryOptions({
    queryKey: ['subscriptions'],
    queryFn: async ({ client, signal }) => {
        await afterArticleChanges(client, signal);
        return api.subscriptions();
    },
    refetchInterval: LIBRARY_REFRESH_MS,
});

const foldersQuery = queryOptions({
    queryKey: ['folders'],
    queryFn: async ({ client, signal }) => {
        await afterArticleChanges(client, signal);
        return api.folders();
    },
    refetchInterval: LIBRARY_REFRESH_MS,
});

/** The library as the page shows it: what the server last said, with the unread counts moved by the article
 * changes still on their way. */
export function useLibrary(): { library: Library | undefined; error: Error | null; retry: () => void } {
    const subscriptions = useQuery(subscriptionsQuery);
    const folders = useQuery(foldersQuery);
    const moves = pendingMoves(usePendingEntryChanges(), useQuery(confirmedQuery).data.entries);

    return {
        library:
            subscriptions.data && folders.data
                ? withUnreadMoved({ subscriptions: subscriptions.data, folders: folders.data }, moves)
                : undefined,
        error: subscriptions.error ?? folders.error,
        retry: () => {
            void subscriptions.refetch();
            void folders.refetch();
        },
    };
}

/** The library, for the pages the layout draws only once it has loaded. */
export const LoadedLibrary = createContext<Library | null>(null);

export function useLoadedLibrary(): Library {
    const library = use(LoadedLibrary);
    if (!library) throw new Error('This page is drawn before the library has loaded.');

    return library;
}

export function entriesQuery(stream: Stream, unreadOnly: boolean) {
    return infiniteQueryOptions({
        queryKey: [...ENTRIES, streamKey(stream), unreadOnly],
        queryFn: async ({ pageParam }): Promise<AskedPage> => {
            const askedAt = performance.now();
            return { ...(await api.entries(stream, unreadOnly, pageParam)), askedAt };
        },
        initialPageParam: null as number | null,
        getNextPageParam: (page) => page.next,
    });
}

/** What the server has confirmed to this page that a list may not hold yet, each with when it answered.
 *
 * A list can be asked for before the server sees a change and arrive after the change is confirmed. The
 * cache can't restart every such read: a first read isn't restarted, and restarting a load of older articles
 * throws those articles away. So no read is stopped or restarted for a change. Each page says when it was
 * asked for, each confirmed change says when it was answered, and the later of the two is what is true.
 * `entry-changes.ts` works out what a row and a count show from that. */
type Confirmed = {
    entries: ConfirmedEntries;
    /** When the latest of those was answered. A list asked for before then may hold an article it should no
     * longer hold, or lack one it should, so it is due a re-read the next time it is opened. */
    entriesAt: number;
    /** When the lists last changed as a whole: a stream marked read, a feed fetched, renamed, moved or
     * removed, or a folder renamed or removed. A list asked for before then is read again at once. */
    listsAt: number;
};

const NOTHING_CONFIRMED: Confirmed = { entries: {}, entriesAt: 0, listsAt: 0 };

const CONFIRMED = ['confirmed'] as const;

// Kept in the cache so it is watched like any other data and emptied with it. Nothing fetches it, and a fetch
// would give back what it holds.
const confirmedQuery = queryOptions({
    queryKey: CONFIRMED,
    queryFn: ({ client }) => client.getQueryData<Confirmed>(CONFIRMED) ?? NOTHING_CONFIRMED,
    initialData: NOTHING_CONFIRMED,
    staleTime: Infinity,
    gcTime: Infinity,
});

function confirm(client: QueryClient, change: (confirmed: Confirmed) => Confirmed) {
    client.setQueryData(confirmedQuery.queryKey, (confirmed) => change(confirmed ?? NOTHING_CONFIRMED));
}

/** A change made from a row or a toolbar has no form to show its failure in, so it names the sentence the
 * page shows instead. */
declare module '@tanstack/react-query' {
    interface Register {
        mutationMeta: { failure?: string };
    }
}

/** The cache for one browser tab. `sessionEnded` runs when a signed-in account's request is refused as signed
 * out, here or because it signed out in another tab. `accountChanged` runs when a request is refused because
 * another account signed in from another tab. */
export function createQueryClient({
    sessionEnded,
    accountChanged,
}: {
    sessionEnded: () => void;
    accountChanged: () => void;
}): QueryClient {
    drawFor(null);
    // Who the cache is filled for.
    let account: number | null = null;

    const signedOut = (error: Error) => {
        if (!isSignedOut(error) || account === null) return;
        client.clear();
        sessionEnded();
    };

    // The server refuses every request this page makes from now on. The page drops the changes it had still to
    // send and starts over as the account that is signed in.
    const replaced = (error: Error) => {
        if (!isOtherAccount(error)) return;
        client.getMutationCache().clear();
        accountChanged();
    };

    // The list-wide change each list was last read again for after a failed read, so a server that stays down
    // is asked once for each change, not forever.
    const rereadFor = new Map<string, number>();

    /** A list being read when something changed was left to finish. This runs when it has. If any of its
     * pages was asked for before the lists changed, it is read again now. If only an article changed since,
     * it is due a re-read the next time it is opened, as every other list became when that change was
     * confirmed. */
    function listRead(query: { queryKey: readonly unknown[]; queryHash: string }, failed: boolean) {
        if (query.queryKey[0] !== ENTRIES[0]) return;
        const pages = client.getQueryData<InfiniteData<AskedPage>>(query.queryKey)?.pages ?? [];
        const askedAt = Math.min(...pages.map((page) => page.askedAt));
        const { listsAt, entriesAt } = client.getQueryData(confirmedQuery.queryKey) ?? NOTHING_CONFIRMED;

        if (askedAt <= listsAt) {
            if (failed && rereadFor.get(query.queryHash) === listsAt) return;
            if (failed) rereadFor.set(query.queryHash, listsAt);
            void client.invalidateQueries({ queryKey: query.queryKey, exact: true });
        } else if (!failed && askedAt <= entriesAt) {
            void client.invalidateQueries({ queryKey: query.queryKey, exact: true, refetchType: 'none' });
        }
    }

    const client: QueryClient = new QueryClient({
        queryCache: new QueryCache({
            onError: (error, query) => {
                signedOut(error);
                replaced(error);
                listRead(query, true);
            },
            onSuccess: (_, query) => listRead(query, false),
        }),
        mutationCache: new MutationCache({
            onError: (error) => {
                signedOut(error);
                replaced(error);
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

    // The page is drawn for whoever the session names, from when that is known until signing out forgets it.
    client.getQueryCache().subscribe((event) => {
        if (event.query.queryKey[0] !== SESSION[0]) return;
        account = client.getQueryData(sessionQuery.queryKey)?.user.id ?? null;
        drawFor(account);
    });

    client.getMutationCache().subscribe((event) => {
        if (event.type !== 'updated' || event.mutation.options.mutationKey?.[0] !== ENTRY_STATE[0]) return;
        // This runs in the step that takes the change out of those still on their way, so the counts and the
        // rows never show it twice or not at all.
        if (event.action.type === 'success')
            articleChangeAnswered(client, entryChange(event.mutation), event.action.data);
        // The counts the page holds were moved by hand. Once the last change in flight is answered, the
        // server's are read again.
        const answered = event.action.type === 'success' || event.action.type === 'error';
        if (answered && client.isMutating({ mutationKey: ENTRY_STATE }) === 0) void refreshLibrary(client);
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
                if (failure && !isSignedOut(error)) {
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

/** Read the library and every list again after a change to what the lists hold. A list being read right now
 * is left to finish, and is read again once it lands. */
function refreshEverything(client: QueryClient) {
    confirm(client, (confirmed) => ({ ...confirmed, listsAt: performance.now() }));

    return Promise.all([
        refreshLibrary(client),
        client.invalidateQueries({ queryKey: ENTRIES }, { cancelRefetch: false }),
    ]);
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

/** The change a mutation under `ENTRY_STATE` carries. The mutation cache's types don't say. */
function entryChange(mutation: Mutation): EntryChange {
    return mutation.state.variables as EntryChange;
}

function usePendingEntryChanges(): EntryChange[] {
    return useMutationState({ filters: { mutationKey: ENTRY_STATE, status: 'pending' }, select: entryChange });
}

/** A stream's loaded articles as the page shows them, each with how it stands on the server for a change to
 * start from. */
export function useShownEntries(pages: AskedPage[] | undefined): ShownEntry[] {
    return shownEntries(pages ?? [], useQuery(confirmedQuery).data.entries, usePendingEntryChanges());
}

/** Mark one article read or unread, or star or unstar it. `settled` is the article as `useShownEntries` gives
 * it. Changes to one article are sent one after another, so the last click is what the server ends up with. */
export function useChangeEntryState(settled: Entry): (change: StateChange) => void {
    const client = useQueryClient();
    const { mutate } = useMutation({
        mutationKey: ENTRY_STATE,
        scope: { id: `entry-${settled.id}` },
        mutationFn: ({ change }: EntryChange) => api.changeState(settled.id, change),
        // A count read that began before this change would put the old count back once the change is
        // confirmed. Reads that begin later wait for it.
        onMutate: () =>
            Promise.all([
                client.cancelQueries({ queryKey: subscriptionsQuery.queryKey }),
                client.cancelQueries({ queryKey: foldersQuery.queryKey }),
            ]),
        // A refused change may mean the article is gone, so the lists are due a re-read.
        onError: () => void client.invalidateQueries({ queryKey: ENTRIES }, { cancelRefetch: false }),
        meta: { failure: "That change wasn't saved." },
    });

    return (change) => mutate({ entry: settled, at: performance.now(), change });
}

/** The server answered a change to an article with the article as it now stands. */
function articleChangeAnswered(client: QueryClient, made: EntryChange, saved: Entry) {
    const { entries } = client.getQueryData(confirmedQuery.queryKey) ?? NOTHING_CONFIRMED;
    const subscriptions = client.getQueryData(subscriptionsQuery.queryKey);
    const folders = client.getQueryData(foldersQuery.queryKey);
    if (subscriptions && folders) {
        const moved = withUnreadMoved({ subscriptions, folders }, [answeredMove(made, entries, saved)]);
        client.setQueryData(subscriptionsQuery.queryKey, moved.subscriptions);
        client.setQueryData(foldersQuery.queryKey, moved.folders);
    }

    const at = performance.now();
    confirm(client, (confirmed) => ({
        ...confirmed,
        entries: { ...confirmed.entries, [saved.id]: { is_read: saved.is_read, is_starred: saved.is_starred, at } },
        entriesAt: at,
    }));
    // The article may now belong in a list that lacks it, or not belong in one that holds it. The list on
    // screen keeps its rows; every list is read again the next time it is opened.
    void client.invalidateQueries({ queryKey: ENTRIES, refetchType: 'none' });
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

// A change to one article and a change to a whole stream reach the server in no set order, so each kind
// waits for the other. These say whether one is still on its way.

export function useArticleChanging(): boolean {
    return useIsMutating({ mutationKey: ENTRY_STATE }) > 0;
}

export function useStreamChanging(): boolean {
    return useIsMutating({ mutationKey: STREAM_READ }) > 0;
}

export function useSubscribe() {
    const client = useQueryClient();

    return useMutation({
        mutationFn: api.subscribe,
        onSuccess: () => refreshLibrary(client),
    });
}

export function useRefreshFeed(feedId: number) {
    const client = useQueryClient();

    return useMutation({
        mutationFn: () => api.refresh(feedId),
        onSuccess: (refreshed) => {
            // The row's count stays as it is here, where an article change still on its way may be laid over
            // it. The read that follows brings the server's.
            editSubscriptions(client, (subscription) =>
                subscription.feed_id === feedId ? { ...refreshed, unread: subscription.unread } : subscription,
            );
            return refreshEverything(client);
        },
    });
}

// The four hooks below start the reads that follow a change without waiting for them. Each is called by a
// page or dialog that leaves in its own `onSuccess`, and the reads would otherwise unmount it first, which
// drops that callback.

/** Rename a feed or move it. Its row changes as soon as the server accepts, except for a name given back to
 * the publisher, which the read that follows brings. */
export function useChangeSubscription(feedId: number) {
    const client = useQueryClient();

    return useMutation({
        mutationFn: (change: SubscriptionChange) => api.changeSubscription(feedId, change),
        onSuccess: (_, { title, ...moved }) => {
            editSubscriptions(client, (subscription) =>
                subscription.feed_id === feedId
                    ? { ...subscription, ...moved, title: title ?? subscription.title }
                    : subscription,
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
        onSuccess: (_, to) => {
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
