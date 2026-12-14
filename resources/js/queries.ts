import {
    hashKey,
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
    type Entry,
    errorMessage,
    type Folder,
    isOtherAccount,
    isSignedOut,
    pinAccount,
    type StateChange,
    type Subscription,
    type SubscriptionChange,
} from './api';
import {
    answeredMove,
    type AskedPage,
    type AnsweredChange,
    type ConfirmedEntries,
    type EntryChange,
    listAfterChanges,
    pendingMoves,
    type ShownEntry,
    shownEntries,
} from './entry-changes';
import { type Library, withUnreadMoved } from './library';
import { nextMoment } from './moments';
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

/** The library is not read while a change to an article is on its way. The change is laid over the counts
 * until it is answered, and a read taken meanwhile might already count it, which would show it twice. */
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
            const askedAt = nextMoment();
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
    /** Every article change answered on this page, for a list that lands later to be judged against. */
    answered: AnsweredChange[];
    /** When the lists last changed as a whole: a stream marked read, a feed fetched, renamed, moved or
     * removed, or a folder renamed or removed. A list asked for before then is read again at once. */
    listsAt: number;
};

const NOTHING_CONFIRMED: Confirmed = { entries: {}, answered: [], listsAt: 0 };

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

type Refusals = { sessionEnded: () => void; accountChanged: () => void };

/** The cache for one page, which is drawn for one account. `sessionEnded` runs when a signed-in account's
 * request is refused as signed out, because it signed out in another tab or its session ran out.
 * `accountChanged` runs when a request is refused because another account signed in from another tab. Both
 * are expected to start the page over. */
export function createQueryClient(onRefusal: Refusals): QueryClient {
    const client: QueryClient = new QueryClient({
        queryCache: new QueryCache({
            onError: (error, query) => {
                account.refused(error);
                lists.failed(query);
            },
            onSuccess: (_, query) => lists.landed(query),
        }),
        mutationCache: new MutationCache({ onError: (error) => account.refused(error) }),
        defaultOptions: {
            queries: {
                staleTime: 20_000,
                retry: (failures, error) => !(error instanceof ApiError && error.status < 500) && failures < 2,
            },
        },
    });
    const account = followAccount(client, onRefusal);
    const lists = rereadStaleLists(client);
    followArticleChanges(client);

    return client;
}

/** Pin the page's requests to whoever the session first names, for as long as the page lives. A page is
 * drawn for one account, and starts over for the next. Returns what to do when a request is refused. */
function followAccount(
    client: QueryClient,
    { sessionEnded, accountChanged }: Refusals,
): { refused: (error: Error) => void } {
    let account: number | null = null;
    client.getQueryCache().subscribe((event) => {
        if (account !== null || event.query.queryKey[0] !== SESSION[0]) return;
        // Only the first account is pinned, and the pin stays when the session ends. A page that is leaving,
        // or that a browser shows again after it left, must not make a request as whoever is signed in by then.
        account = client.getQueryData(sessionQuery.queryKey)?.user.id ?? null;
        pinAccount(account);
    });

    return {
        refused(error) {
            if (isSignedOut(error) && account !== null) sessionEnded();
            // The server refuses every request this page makes from now on. The page drops the changes it
            // had still to send and starts over as the account that is signed in.
            if (isOtherAccount(error)) {
                client.getMutationCache().clear();
                accountChanged();
            }
            // A write is refused with 403 when its CSRF token is stale, which an ended session also causes.
            // Asking who is signed in tells the two apart and renews the token.
            if (error instanceof ApiError && error.status === 403) {
                void client.invalidateQueries({ queryKey: SESSION });
            }
        },
    };
}

type ListQuery = { queryKey: readonly unknown[]; queryHash: string };

function listPages(client: QueryClient, query: ListQuery): AskedPage[] {
    if (query.queryKey[0] !== ENTRIES[0]) return [];

    return client.getQueryData<InfiniteData<AskedPage>>(query.queryKey)?.pages ?? [];
}

function holding(pages: AskedPage[]): (entryId: number) => boolean {
    return (entryId) => pages.some((page) => page.entries.some((entry) => entry.id === entryId));
}

/** A list being read when something changed is left to finish. These run when it has. */
function rereadStaleLists(client: QueryClient): {
    landed: (query: ListQuery) => void;
    failed: (query: ListQuery) => void;
} {
    // The list-wide change each list was last read again for after a failed read, so a server that stays down
    // is asked once for each change, not forever.
    const rereadFor = new Map<string, number>();

    /** What a list missed since it was asked for, and the list-wide change it is judged against. A query
     * that isn't a list, or a list with nothing read, missed nothing. */
    function missed(query: ListQuery): { verdict: 'read' | 'due' | 'fresh'; listsAt: number; listWide: boolean } {
        const { listsAt, answered } = client.getQueryData(confirmedQuery.queryKey) ?? NOTHING_CONFIRMED;
        const pages = listPages(client, query);
        if (pages.length === 0) return { verdict: 'fresh', listsAt, listWide: false };
        const askedAt = Math.min(...pages.map((page) => page.askedAt));
        const listWide = askedAt <= listsAt;

        return {
            verdict: listWide ? 'read' : listAfterChanges(query.queryHash, askedAt, answered, holding(pages)),
            listsAt,
            listWide,
        };
    }

    return {
        /** A list judged `read` is read again now. One that is only `due` is left for the next time it is
         * opened. */
        landed(query) {
            const { verdict } = missed(query);
            if (verdict === 'fresh') return;
            void client.invalidateQueries({
                queryKey: query.queryKey,
                exact: true,
                refetchType: verdict === 'read' ? 'active' : 'none',
            });
        },
        /** A list whose read failed after a list-wide change is read again, once for that change. An article
         * change it missed leaves it as it is: the failed read left it due a re-read. */
        failed(query) {
            const { listWide, listsAt } = missed(query);
            if (!listWide || rereadFor.get(query.queryHash) === listsAt) return;
            rereadFor.set(query.queryHash, listsAt);
            void client.invalidateQueries({ queryKey: query.queryKey, exact: true });
        },
    };
}

/** What a mutation under `ENTRY_STATE` carries: the change, and once answered the article as the server has
 * it. The mutation cache's types say neither. */
function entryChange(mutation: Mutation): EntryChange {
    return mutation.state.variables as EntryChange;
}

function answeredEntry(mutation: Mutation): Entry {
    return mutation.state.data as Entry;
}

/** What follows each step of a change to an article, in one place. `afterArticleChanges` is the other half:
 * it keeps library reads waiting while a change is on its way. */
function followArticleChanges(client: QueryClient) {
    client.getMutationCache().subscribe((event) => {
        if (event.type !== 'updated' || event.mutation.options.mutationKey?.[0] !== ENTRY_STATE[0]) return;
        const step = event.action.type;

        // A count read that began before this change would land with the old count after the change is
        // confirmed. Reads that begin later wait for it.
        if (step === 'pending') {
            void client.cancelQueries({ queryKey: subscriptionsQuery.queryKey });
            void client.cancelQueries({ queryKey: foldersQuery.queryKey });
        }
        // This runs in the step that takes the change out of those still on their way, so the counts and the
        // rows never show it twice or not at all.
        if (step === 'success')
            articleChangeAnswered(client, entryChange(event.mutation), answeredEntry(event.mutation));
        // A refused change may mean the article is gone, so the lists are due a re-read.
        if (step === 'error') void client.invalidateQueries({ queryKey: ENTRIES }, { cancelRefetch: false });
        // The stored counts were moved as each change was answered. Once the last one in flight is, the
        // server's are read again.
        const answered = step === 'success' || step === 'error';
        if (answered && client.isMutating({ mutationKey: ENTRY_STATE }) === 0) void refreshLibrary(client);
    });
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

    const at = nextMoment();
    const answer: AnsweredChange = { entryId: saved.id, from: made.from, at };
    confirm(client, (confirmed) => ({
        ...confirmed,
        entries: {
            ...confirmed.entries,
            [saved.id]: { is_read: saved.is_read, is_starred: saved.is_starred, at },
        },
        answered: [...confirmed.answered, answer],
    }));
    // The article may now belong in a list that lacks it, or not belong in one that holds it. Every list is
    // due a re-read the next time it is opened, and `listAfterChanges` says which on screen is read again now.
    // Every list on screen was asked for before this answer, so each is judged as one that missed it. One still
    // being read is left to land, and `rereadStaleLists` asks the same question of it then.
    void client.invalidateQueries({ queryKey: ENTRIES, refetchType: 'none' });
    void client.invalidateQueries(
        {
            queryKey: ENTRIES,
            type: 'active',
            predicate: (query) =>
                listAfterChanges(query.queryHash, at, [answer], holding(listPages(client, query))) === 'read',
        },
        { cancelRefetch: false },
    );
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
    confirm(client, (confirmed) => ({ ...confirmed, listsAt: nextMoment() }));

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

// Signing in and signing out are each followed by starting the page over, which the caller does.

export function useSignIn() {
    return useMutation({ mutationFn: api.signIn });
}

export function useSignOut() {
    return useMutation({ mutationFn: api.signOut, meta: { failure: "You weren't signed out." } });
}

function usePendingEntryChanges(): EntryChange[] {
    return useMutationState({ filters: { mutationKey: ENTRY_STATE, status: 'pending' }, select: entryChange });
}

/** A stream's loaded articles as the page shows them, each with how it stands on the server for a change to
 * start from. */
export function useShownEntries(stream: Stream, unreadOnly: boolean, pages: AskedPage[] | undefined): ShownEntry[] {
    const list = hashKey(entriesQuery(stream, unreadOnly).queryKey);

    return shownEntries(list, pages ?? [], useQuery(confirmedQuery).data.entries, usePendingEntryChanges());
}

/** Mark one article read or unread, or star or unstar it, from a row `useShownEntries` gave. Changes to one
 * article are sent one after another, so the last click is what the server ends up with.
 * `followArticleChanges` does what follows each step. */
export function useChangeEntryState({ list, settled, settledAt }: ShownEntry): (change: StateChange) => void {
    const { mutate } = useMutation({
        mutationKey: ENTRY_STATE,
        scope: { id: `entry-${settled.id}` },
        mutationFn: ({ entry, change }: EntryChange) => api.changeState(entry.id, change),
        meta: { failure: "That change wasn't saved." },
    });

    return (change) => mutate({ entry: settled, entryAt: settledAt, from: list, change });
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

// The hooks below start the reads that follow a change without waiting for them. Each is called by a page or
// dialog that leaves, or whose button goes, in its own `onSuccess`. Waiting for the reads would hold that
// back, or unmount the caller first, which drops the callback.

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
            void refreshEverything(client);
        },
    });
}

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
