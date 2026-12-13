import {
    focusManager,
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
import { createContext, use, useEffect, useState } from 'react';

import {
    api,
    ApiError,
    type Entry,
    type EntryPage,
    errorMessage,
    type Folder,
    isSignedOut,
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

// Another tab can sign out, or sign a different account in, and this tab's cookie changes with it. That takes
// the keyboard, so the page counts as left while its window is hidden or without the keyboard.
focusManager.setEventListener((setFocused) => {
    const left = () => setFocused(false);
    const returned = () => setFocused(true);
    const hidden = () => document.visibilityState === 'hidden' && setFocused(false);
    window.addEventListener('blur', left);
    window.addEventListener('focus', returned);
    document.addEventListener('visibilitychange', hidden);

    return () => {
        window.removeEventListener('blur', left);
        window.removeEventListener('focus', returned);
        document.removeEventListener('visibilitychange', hidden);
    };
});

// Who is signed in doesn't go stale with time. `useAccountCheckOnReturn` asks again when it could have changed.
export const sessionQuery = queryOptions({
    queryKey: SESSION,
    queryFn: api.session,
    staleTime: Infinity,
    retry: false,
});

/** Ask who is signed in each time the page is returned to. The cache's own refresh on return waits for the
 * changes still queued, and those are the ones that must not be sent as another account. */
export function useAccountCheckOnReturn() {
    const client = useQueryClient();

    useEffect(
        () =>
            focusManager.subscribe((returned) => {
                if (returned) void client.refetchQueries({ queryKey: SESSION });
            }),
        [client],
    );
}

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

/** The library, for the pages the layout draws only once it has loaded. */
export const LoadedLibrary = createContext<Library | null>(null);

export function useLoadedLibrary(): Library {
    const library = use(LoadedLibrary);
    if (!library) throw new Error('This page is drawn before the library has loaded.');

    return library;
}

/** A page of articles, with when it was asked for on this page's clock. */
type AskedPage = EntryPage & { askedAt: number };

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
 * asked for, each confirmed change says when it was answered, and the later of the two is what is true. */
type Confirmed = {
    /** The read and starred state of each article changed here. */
    entries: Record<number, Pick<Entry, 'is_read' | 'is_starred'> & { at: number }>;
    /** When the lists last changed as a whole: a stream marked read, or a feed fetched, renamed, moved or
     * removed. */
    listsAt: number;
};

const NOTHING_CONFIRMED: Confirmed = { entries: {}, listsAt: 0 };

// Kept in the cache so it is watched like any other data and emptied with it. It is never fetched.
const confirmedQuery = queryOptions({
    queryKey: ['confirmed'],
    queryFn: () => NOTHING_CONFIRMED,
    initialData: NOTHING_CONFIRMED,
    staleTime: Infinity,
    gcTime: Infinity,
});

function confirm(client: QueryClient, change: (confirmed: Confirmed) => Confirmed) {
    client.setQueryData(confirmedQuery.queryKey, (confirmed) => change(confirmed ?? NOTHING_CONFIRMED));
}

/** A change made from a row or a toolbar has no form to show its failure in, so it names the sentence the
 * page shows instead. A change to one article names the article. */
declare module '@tanstack/react-query' {
    interface Register {
        mutationMeta: { failure?: string; entryId?: number };
    }
}

/** The cache for one browser tab. `sessionEnded` runs when a signed-in account's request is refused as signed
 * out, here or because it signed out in another tab. `accountChanged` runs when another account turns out to
 * be signed in. */
export function createQueryClient({
    sessionEnded,
    accountChanged,
}: {
    sessionEnded: () => void;
    accountChanged: () => void;
}): QueryClient {
    // Who the cache was filled for.
    let account: number | null = null;

    const signedOut = (error: Error) => {
        if (!isSignedOut(error) || account === null) return;
        client.getMutationCache().clear();
        client.clear();
        sessionEnded();
    };

    const client: QueryClient = new QueryClient({
        queryCache: new QueryCache({
            onError: signedOut,
            onSuccess: (_, query) => {
                if (query.queryKey[0] !== ENTRIES[0]) return;
                // A list being read when the lists changed was left to finish. If any of it was asked for
                // before that change, it is read again now.
                const pages = client.getQueryData<InfiniteData<AskedPage>>(query.queryKey)?.pages ?? [];
                const { listsAt } = client.getQueryData(confirmedQuery.queryKey) ?? NOTHING_CONFIRMED;
                if (pages.some((page) => page.askedAt <= listsAt)) {
                    void client.invalidateQueries({ queryKey: query.queryKey, exact: true });
                }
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
    // It can be written before a page is there to watch it, and must outlast the wait.
    client.setQueryDefaults(confirmedQuery.queryKey, { gcTime: Infinity });

    client.getQueryCache().subscribe((event) => {
        if (event.query.queryKey[0] !== SESSION[0]) return;
        const before = account;
        account = client.getQueryData(sessionQuery.queryKey)?.user.id ?? null;
        if (before === null || account === null || before === account) return;
        // No change the first account made that is still waiting may be sent as the second.
        client.getMutationCache().clear();
        accountChanged();
    });

    // The unread counts are adjusted by hand as articles change. Once the last change in flight is answered,
    // the server's counts are read again.
    client.getMutationCache().subscribe((event) => {
        if (event.type !== 'updated' || event.mutation.options.mutationKey?.[0] !== ENTRY_STATE[0]) return;
        const answered = event.action.type === 'success' || event.action.type === 'error';
        if (answered && client.isMutating({ mutationKey: ENTRY_STATE }) === 0) void refreshLibrary(client);
    });

    return client;
}

/** Send a write as the account the page was drawn for, or not at all. Another account can only have signed
 * in while the page was left, so a write sent from a left page asks who is signed in first, and a write made
 * while the page is asking on its return waits for the answer. */
async function asAccount<T>(client: QueryClient, write: () => Promise<T>): Promise<T> {
    const drawnFor = client.getQueryData(sessionQuery.queryKey)?.user.id;
    if (!focusManager.isFocused() || client.isFetching({ queryKey: SESSION }) > 0) {
        const { user } = await client.fetchQuery({ ...sessionQuery, staleTime: 0 });
        if (user.id !== drawnFor) throw new ApiError(409, 'Another account is signed in now.');
    }

    return write();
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
            client.getMutationCache().clear();
            client.clear();
            client.setQueryData(SESSION, session);
        },
    });
}

export function useSignOut() {
    const client = useQueryClient();

    return useMutation({
        mutationFn: () => asAccount(client, api.signOut),
        onSuccess: () => {
            client.getMutationCache().clear();
            client.clear();
        },
        meta: { failure: "You weren't signed out." },
    });
}

function applyChange(entry: Entry, change: StateChange): Entry {
    return { ...entry, is_read: change.read ?? entry.is_read, is_starred: change.starred ?? entry.is_starred };
}

/** A stream's loaded articles as the page shows them: each as its page had it, or as the server confirmed it
 * if that is later, with the changes still on their way laid over in the order they were made. A change the
 * server refuses simply stops being laid over. */
export function useShownEntries(pages: AskedPage[] | undefined): Entry[] {
    const confirmed = useQuery(confirmedQuery).data.entries;
    const pending = useMutationState({
        filters: { mutationKey: ENTRY_STATE, status: 'pending' },
        select: (mutation) => ({ entryId: mutation.meta?.entryId, change: mutation.state.variables as StateChange }),
    });

    return (pages ?? []).flatMap((page) =>
        page.entries.map((entry) => {
            const later = confirmed[entry.id];
            const settled =
                later && later.at >= page.askedAt
                    ? { ...entry, is_read: later.is_read, is_starred: later.is_starred }
                    : entry;

            return pending
                .filter((change) => change.entryId === entry.id)
                .reduce((shown, { change }) => applyChange(shown, change), settled);
        }),
    );
}

/** Mark one article read or unread, or star or unstar it. `shown` is the article as `useShownEntries` gives
 * it. Changes to one article are sent one after another, so the last click is what the server ends up with. */
export function useChangeEntryState(shown: Entry) {
    const client = useQueryClient();

    return useMutation({
        mutationKey: [...ENTRY_STATE, shown.id],
        scope: { id: `entry-${shown.id}` },
        mutationFn: (change: StateChange) => asAccount(client, () => api.changeState(shown.id, change)),
        /** Returns how far it moved the unread counts, for a refusal to move them back. */
        onMutate: async (change) => {
            const after = applyChange(shown, change);
            if (after.is_read === shown.is_read) return 0;
            // A count read that began before this change would put the old count back.
            await Promise.all([
                client.cancelQueries({ queryKey: subscriptionsQuery.queryKey }),
                client.cancelQueries({ queryKey: foldersQuery.queryKey }),
            ]);
            const counted = after.is_read ? -1 : 1;
            countUnread(client, shown.feed_id, counted);

            return counted;
        },
        onSuccess: (saved) =>
            confirm(client, (confirmed) => ({
                ...confirmed,
                entries: {
                    ...confirmed.entries,
                    [saved.id]: { is_read: saved.is_read, is_starred: saved.is_starred, at: performance.now() },
                },
            })),
        onError: (_error, _change, counted) => {
            if (counted) countUnread(client, shown.feed_id, -counted);
            // A refused change may mean the article is gone, so the lists are due a re-read.
            void client.invalidateQueries({ queryKey: ENTRIES }, { cancelRefetch: false });
        },
        meta: { failure: "That change wasn't saved.", entryId: shown.id },
    });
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
        mutationFn: (cutoff: string) => asAccount(client, () => api.markStreamRead(stream, cutoff)),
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
        mutationFn: (input: Parameters<typeof api.subscribe>[0]) => asAccount(client, () => api.subscribe(input)),
        onSuccess: () => refreshLibrary(client),
    });
}

export function useRefreshFeed(feedId: number) {
    const client = useQueryClient();

    return useMutation({
        mutationFn: () => asAccount(client, () => api.refresh(feedId)),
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
        mutationFn: (change: SubscriptionChange) => asAccount(client, () => api.changeSubscription(feedId, change)),
        onSuccess: (_, change) => {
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
        mutationFn: () => asAccount(client, () => api.unsubscribe(feedId)),
        onSuccess: () => void refreshEverything(client),
    });
}

/** Rename a folder. The folder and its feeds carry the new name as soon as the server accepts, so the page at
 * the new address finds them. */
export function useRenameFolder(name: string) {
    const client = useQueryClient();

    return useMutation({
        mutationFn: (to: string) => asAccount(client, () => api.renameFolder(name, to)),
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
        mutationFn: () => asAccount(client, () => api.deleteFolder(name)),
        onSuccess: () => void refreshEverything(client),
    });
}
