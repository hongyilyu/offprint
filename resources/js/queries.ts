/** Every read and write of the browser API as TanStack Query options and mutations, with the caches each
 * write makes stale. */

import {
    type InfiniteData,
    type QueryClient,
    infiniteQueryOptions,
    mutationOptions,
    queryOptions,
    useMutation,
} from '@tanstack/react-query';

import { type Article, type Entry, type EntryPage, type StateChange, type Stream, api } from './api';

/** Read again whenever the tab regains focus, so signing out or in as someone else on another tab shows here. */
export const sessionQuery = queryOptions({
    queryKey: ['session'],
    queryFn: api.session,
});

export const subscriptionsQuery = queryOptions({
    queryKey: ['subscriptions'],
    queryFn: async () => (await api.subscriptions()).subscriptions,
});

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
export function useEntryState() {
    return useMutation(entryStateMutation());
}

// Every write's callbacks use the cache it started in, `client`, which is no longer the page's once another
// account signs in...
export function entryStateMutation() {
    return mutationOptions({
        mutationFn: ({ id, change }: { id: number; change: StateChange }) => api.changeState(id, change),
        onMutate: ({ id, change }, { client }) => {
            const article = client.getQueryData<Article>(['entry', id]);
            patchEntry(client, id, {
                ...(change.read === undefined ? {} : { is_read: change.read }),
                ...(change.starred === undefined ? {} : { is_starred: change.starred }),
            });
            return { article };
        },
        onSuccess: (entry, _variables, _result, { client }) => patchEntry(client, entry.id, entry),
        onError: async (_error, { id }, result, { client }) => {
            if (result?.article) client.setQueryData(['entry', id], result.article);
            await Promise.all([
                client.invalidateQueries({ queryKey: ['entries'] }),
                client.invalidateQueries({ queryKey: ['entry', id] }),
            ]);
        },
        onSettled: async (_entry, _error, _variables, _result, { client }) => {
            await client.invalidateQueries({ queryKey: ['entries'], refetchType: 'none' });
            await refreshCounts(client);
        },
    });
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
