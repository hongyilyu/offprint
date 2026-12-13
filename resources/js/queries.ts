/** Every read and write of the browser API as TanStack Query options and mutations, with the caches each
 * write makes stale. */

import {
    type InfiniteData,
    type Query,
    type QueryClient,
    infiniteQueryOptions,
    mutationOptions,
    queryOptions,
    useMutation,
} from '@tanstack/react-query';

import { type Article, type Entry, type EntryPage, type StateChange, type Stream, type Subscription, api } from './api';

/** Read again whenever the tab regains focus, so signing out or in as someone else on another tab shows here. */
export const sessionQuery = queryOptions({
    queryKey: ['session'],
    queryFn: api.session,
});

const POLL_WHILE_FETCHING_MS = 15_000;

/** The account's feeds, checked again every 15 seconds while one waits for its first fetch or is refreshing.
 * Once a feed's fetch finishes, the lists load again, so a new feed's articles appear without a reload. */
export const subscriptionsQuery = queryOptions({
    queryKey: ['subscriptions'],
    queryFn: async ({ client }) => {
        const before = client.getQueryData<Subscription[]>(['subscriptions']);
        const { subscriptions } = await api.subscriptions();
        if (subscriptions.some((subscription) => justFetched(subscription, before))) {
            void client.invalidateQueries({ queryKey: ['entries'] });
        }

        return subscriptions;
    },
    refetchInterval: (query) => (query.state.data?.some(fetching) ? POLL_WHILE_FETCHING_MS : false),
});

function fetching(subscription: Subscription): boolean {
    return subscription.status.state === 'waiting' || subscription.status.state === 'refreshing';
}

function justFetched(subscription: Subscription, before: Subscription[] | undefined): boolean {
    const previous = before?.find((candidate) => candidate.feed_id === subscription.feed_id);

    return subscription.status.state === 'fetched' && !!previous && previous.status.state !== 'fetched';
}

export const foldersQuery = queryOptions({
    queryKey: ['folders'],
    queryFn: async () => (await api.folders()).folders,
});

export function entriesQuery(stream: Stream, unreadOnly: boolean) {
    return infiniteQueryOptions({
        queryKey: ['entries', stream, unreadOnly],
        queryFn: ({ pageParam }) => api.entries(stream, unreadOnly, pageParam),
        initialPageParam: null as number | null,
        getNextPageParam: (page) => page.next,
    });
}

export function articleQuery(id: number) {
    return queryOptions({ queryKey: ['entry', id], queryFn: () => api.article(id) });
}

/** Mark an entry read or unread, star or unstar it. Lists keep the entry where it is until they're next
 * loaded, so it doesn't vanish from an unread-only list while it's being read. */
export function useEntryState(id: number) {
    return useMutation(entryStateMutation(id));
}

// One entry's changes run one at a time, and each writes back only the fields it changed, so an answer
// that left before a later change can't undo it. Callbacks use the cache the write started in, `client`,
// which is no longer the page's once another account signs in...
export function entryStateMutation(id: number) {
    return mutationOptions({
        scope: { id: `entry-${id}` },
        mutationFn: (change: StateChange) => api.changeState(id, change),
        onMutate: async (change, { client }) => {
            // A first load is left to finish: cancelled, it would go back to having nothing and stay loading...
            const loaded = (query: Query) => query.state.data !== undefined;
            await Promise.all([
                client.cancelQueries({ queryKey: ['entry', id], predicate: loaded }),
                client.cancelQueries({ queryKey: ['entries'], predicate: loaded }),
            ]);
            const article = client.getQueryData<Article>(['entry', id]);
            patchEntry(client, id, stateFields(change, { is_read: change.read, is_starred: change.starred }));
            return { previous: article && stateFields(change, article) };
        },
        onSuccess: (entry, change, _result, { client }) => patchEntry(client, id, stateFields(change, entry)),
        onError: async (_error, _change, result, { client }) => {
            if (result?.previous) patchEntry(client, id, result.previous);
            await Promise.all([
                client.invalidateQueries({ queryKey: ['entries'] }),
                client.invalidateQueries({ queryKey: ['entry', id] }),
            ]);
        },
        onSettled: async (_entry, _error, _change, _result, { client }) => {
            await client.invalidateQueries({ queryKey: ['entries'], refetchType: 'none' });
            await refreshCounts(client);
        },
    });
}

/** The state fields a change writes, with their values from `state`. */
function stateFields(change: StateChange, state: { is_read?: boolean; is_starred?: boolean }): Partial<Entry> {
    return {
        ...(change.read === undefined ? {} : { is_read: state.is_read }),
        ...(change.starred === undefined ? {} : { is_starred: state.is_starred }),
    };
}

/** Sign out, leaving the reader only once the server ended the session. A 401 says it had already ended, and
 * the account cache takes that to sign-in like any other. */
export function signOutMutation(leave: () => Promise<void>) {
    return mutationOptions({ mutationFn: api.signOut, onSuccess: leave });
}

export function useMarkStreamRead() {
    return useMutation({
        mutationFn: ({ stream, cutoff }: { stream: Stream; cutoff: string }) => api.markStreamRead(stream, cutoff),
        onSuccess: (_data, _variables, _result, { client }) => refreshLibrary(client),
    });
}

/** A write to subscriptions or folders, which changes the sidebar, the lists and the articles' feed names. */
export function useLibraryChange<T, R>(write: (input: T) => Promise<R>) {
    return useMutation({
        mutationFn: write,
        onSuccess: (_data, _variables, _result, { client }) => refreshLibrary(client),
    });
}

function patchEntry(queryClient: QueryClient, id: number, fields: Partial<Entry>) {
    queryClient.setQueriesData<InfiniteData<EntryPage>>({ queryKey: ['entries'] }, (data) =>
        data
            ? {
                  ...data,
                  pages: data.pages.map((page) => ({
                      ...page,
                      entries: page.entries.map((entry) => (entry.id === id ? { ...entry, ...fields } : entry)),
                  })),
              }
            : data,
    );
    queryClient.setQueryData<Article>(['entry', id], (article) => (article ? { ...article, ...fields } : article));
}

async function refreshCounts(queryClient: QueryClient) {
    await Promise.all([
        queryClient.invalidateQueries({ queryKey: ['subscriptions'] }),
        queryClient.invalidateQueries({ queryKey: ['folders'] }),
    ]);
}

async function refreshLibrary(queryClient: QueryClient) {
    await Promise.all([
        refreshCounts(queryClient),
        queryClient.invalidateQueries({ queryKey: ['entries'] }),
        queryClient.invalidateQueries({ queryKey: ['entry'] }),
    ]);
}
