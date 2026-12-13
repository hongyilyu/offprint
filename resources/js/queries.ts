/** Every read and write of the browser API as TanStack Query options and mutations, with the caches each
 * write makes stale. */

import {
    type InfiniteData,
    type QueryClient,
    infiniteQueryOptions,
    mutationOptions,
    queryOptions,
    useMutation,
    useQueryClient,
} from '@tanstack/react-query';

import { type Article, type Entry, type EntryPage, type StateChange, type Stream, api } from './api';

export const sessionQuery = queryOptions({
    queryKey: ['session'],
    queryFn: api.session,
    staleTime: Infinity,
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
        getNextPageParam: (page: EntryPage) => page.next,
    });
}

export function articleQuery(id: number) {
    return queryOptions({ queryKey: ['entry', id], queryFn: () => api.article(id) });
}

/** Mark an entry read or unread, star or unstar it. Lists keep the entry where it is until they're next
 * loaded, so it doesn't vanish from an unread-only list while it's being read. */
export function useEntryState() {
    return useMutation(entryStateMutation(useQueryClient()));
}

export function entryStateMutation(queryClient: QueryClient) {
    return mutationOptions({
        mutationFn: ({ id, change }: { id: number; change: StateChange }) => api.changeState(id, change),
        onMutate: ({ id, change }) => {
            const article = queryClient.getQueryData<Article>(['entry', id]);
            patchEntry(queryClient, id, {
                ...(change.read === undefined ? {} : { is_read: change.read }),
                ...(change.starred === undefined ? {} : { is_starred: change.starred }),
            });
            return { article };
        },
        onSuccess: (entry) => patchEntry(queryClient, entry.id, entry),
        onError: async (_error, { id }, context) => {
            if (context?.article) queryClient.setQueryData(['entry', id], context.article);
            await Promise.all([
                queryClient.invalidateQueries({ queryKey: ['entries'] }),
                queryClient.invalidateQueries({ queryKey: ['entry', id] }),
            ]);
        },
        onSettled: async () => {
            await queryClient.invalidateQueries({ queryKey: ['entries'], refetchType: 'none' });
            await refreshCounts(queryClient);
        },
    });
}

export function useMarkStreamRead() {
    const queryClient = useQueryClient();

    return useMutation({
        mutationFn: ({ stream, cutoff }: { stream: Stream; cutoff: string }) => api.markStreamRead(stream, cutoff),
        onSuccess: () => refreshLibrary(queryClient),
    });
}

/** A write to subscriptions or folders, which changes the sidebar, the lists and the articles' feed names. */
export function useLibraryChange<T, R>(write: (input: T) => Promise<R>) {
    const queryClient = useQueryClient();

    return useMutation({ mutationFn: write, onSuccess: () => refreshLibrary(queryClient) });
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
