import {
    hashKey,
    infiniteQueryOptions,
    type Mutation,
    MutationCache,
    QueryCache,
    QueryClient,
    queryOptions,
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
    type AskedPage,
    type ConfirmedEntries,
    type EntryChange,
    type ShownEntry,
    shownEntries,
} from './entry-changes';
import type { Library } from './library';
import { nextMoment } from './moments';
import { type Stream, streamKey } from './stream';

const LIBRARY_REFRESH_MS = 60_000;
const SESSION = ['session'] as const;
const ENTRIES = ['entries'] as const;
const ENTRY_STATE = ['entry-state'] as const;

// Who is signed in doesn't go stale with time. It is asked again each time the page is shown again, which is
// when another tab may have changed it.
export const sessionQuery = queryOptions({
    queryKey: SESSION,
    queryFn: api.session,
    staleTime: Infinity,
    refetchOnWindowFocus: 'always',
    retry: false,
});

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

const NOTHING_CONFIRMED: ConfirmedEntries = {};

const CONFIRMED = ['confirmed'] as const;

/** What the server has confirmed to this page about each article changed here, with when it answered.
 *
 * A list can be asked for before the server sees a change and arrive after the change is confirmed. The
 * cache can't restart every such read: a first read isn't restarted, and restarting a load of older articles
 * throws those articles away. So no read is stopped or restarted for a change. Each page says when it was
 * asked for, each confirmed change says when it was answered, and the later of the two is what a row shows,
 * as `entry-changes.ts` works out.
 *
 * Kept in the cache so it is watched like any other data and emptied with it. Nothing fetches it, and a fetch
 * would give back what it holds. */
const confirmedQuery = queryOptions({
    queryKey: CONFIRMED,
    queryFn: ({ client }) => client.getQueryData<ConfirmedEntries>(CONFIRMED) ?? NOTHING_CONFIRMED,
    initialData: NOTHING_CONFIRMED,
    staleTime: Infinity,
    gcTime: Infinity,
});

function confirm(client: QueryClient, change: (confirmed: ConfirmedEntries) => ConfirmedEntries) {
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
            onError: (error) => account.refused(error),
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
            if (isOtherAccount(error)) accountChanged();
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

/** What follows each step of a change to an article, in one place. */
function followArticleChanges(client: QueryClient) {
    client.getMutationCache().subscribe((event) => {
        if (event.type !== 'updated' || event.mutation.options.mutationKey?.[0] !== ENTRY_STATE[0]) return;
        const step = event.action.type;

        // This runs in the step that takes the change out of those still on their way, so a row never shows it
        // twice or not at all.
        if (step === 'success')
            articleChangeAnswered(client, entryChange(event.mutation), answeredEntry(event.mutation));
        // A refused change may mean the article is gone, so the lists are due a re-read.
        if (step === 'error') void client.invalidateQueries({ queryKey: ENTRIES }, { cancelRefetch: false });
        // The counts are the server's, read again once the last change in flight is answered.
        const answered = step === 'success' || step === 'error';
        if (answered && client.isMutating({ mutationKey: ENTRY_STATE }) === 0) void refreshLibrary(client);
    });
}

/** The server answered a change to an article with the article as it now stands. */
function articleChangeAnswered(client: QueryClient, made: EntryChange, saved: Entry) {
    const at = nextMoment();
    confirm(client, (confirmed) => ({
        ...confirmed,
        [saved.id]: { is_read: saved.is_read, is_starred: saved.is_starred, at },
    }));
    // The article may now belong in a list that lacks it, or not belong in one that holds it. Every list is
    // due a re-read the next time it is opened. The list the change was made from keeps its rows, so the
    // clicked row stays under the pointer. Another list on screen has no clicked row, so it is read again now,
    // unless a read of it is already on its way.
    void client.invalidateQueries({ queryKey: ENTRIES, refetchType: 'none' });
    void client.invalidateQueries(
        { queryKey: ENTRIES, type: 'active', predicate: (query) => query.queryHash !== made.from },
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

/** Read the library and every list again after a change to what the lists hold. */
function refreshEverything(client: QueryClient) {
    return Promise.all([refreshLibrary(client), client.invalidateQueries({ queryKey: ENTRIES })]);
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

/** A stream's loaded articles as the page shows them. */
export function useShownEntries(stream: Stream, unreadOnly: boolean, pages: AskedPage[] | undefined): ShownEntry[] {
    const list = hashKey(entriesQuery(stream, unreadOnly).queryKey);

    return shownEntries(list, pages ?? [], useQuery(confirmedQuery).data, usePendingEntryChanges());
}

/** Mark one article read or unread, or star or unstar it, from a row `useShownEntries` gave. Changes to one
 * article are sent one after another, so the last click is what the server ends up with.
 * `followArticleChanges` does what follows each step. */
export function useChangeEntryState({ list, shown }: ShownEntry): (change: StateChange) => void {
    const { mutate } = useMutation({
        mutationKey: ENTRY_STATE,
        scope: { id: `entry-${shown.id}` },
        mutationFn: ({ entryId, change }: EntryChange) => api.changeState(entryId, change),
        meta: { failure: "That change wasn't saved." },
    });

    return (change) => mutate({ entryId: shown.id, from: list, change });
}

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
            editSubscriptions(client, (subscription) => (subscription.feed_id === feedId ? refreshed : subscription));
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
