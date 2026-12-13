import { useQuery } from '@tanstack/react-query';
import {
    Link,
    Outlet,
    type RouterHistory,
    createRootRouteWithContext,
    createRoute,
    createRouter,
    redirect,
    useParams,
} from '@tanstack/react-router';

import type { AccountCache } from './account-cache';
import { ApiError } from './api';
import { LoginPage } from './pages/login';
import { ReaderLayout } from './pages/reader-layout';
import { StreamPage } from './pages/stream';
import { SubscriptionsPage } from './pages/subscriptions';
import { foldersQuery, sessionQuery, subscriptionsQuery } from './queries';

/** The search of a reader page: the open article, and whether read articles are listed too. */
export type StreamSearch = { entry?: number; all?: true };

function streamSearch(search: Record<string, unknown>): StreamSearch {
    const entry = Number(search.entry);

    return {
        ...(Number.isSafeInteger(entry) && entry > 0 ? { entry } : {}),
        ...(search.all === true || search.all === 'true' ? { all: true as const } : {}),
    };
}

const rootRoute = createRootRouteWithContext<{ accounts: AccountCache }>()({
    component: Outlet,
    notFoundComponent: NotFound,
});

const loginRoute = createRoute({
    getParentRoute: () => rootRoute,
    path: '/login',
    validateSearch: (search: Record<string, unknown>): { redirect?: string } =>
        typeof search.redirect === 'string' ? { redirect: search.redirect } : {},
    component: LoginPage,
});

const readerRoute = createRoute({
    getParentRoute: () => rootRoute,
    id: 'reader',
    beforeLoad: async ({ context, location }) => {
        try {
            await context.accounts.client.ensureQueryData(sessionQuery);
        } catch (error) {
            if (error instanceof ApiError && error.status === 401) throw redirect(signInAgain(location.href));
            throw error;
        }
    },
    component: ReaderLayout,
});

/** Every page that lists a stream, sharing the search that opens an article and lists read ones too. */
const streamRoute = createRoute({
    getParentRoute: () => readerRoute,
    id: 'stream',
    validateSearch: streamSearch,
});

const allRoute = createRoute({
    getParentRoute: () => streamRoute,
    path: '/',
    component: () => <StreamPage stream={{ kind: 'all' }} />,
});

const starredRoute = createRoute({
    getParentRoute: () => streamRoute,
    path: '/starred',
    component: () => <StreamPage stream={{ kind: 'starred' }} />,
});

const feedRoute = createRoute({
    getParentRoute: () => streamRoute,
    path: '/feeds/$feedId',
    params: {
        parse: ({ feedId }) => ({ feedId: Number(feedId) }),
        stringify: ({ feedId }) => ({ feedId: String(feedId) }),
    },
    component: function FeedPage() {
        const { feedId } = useParams({ from: '/reader/stream/feeds/$feedId' });
        const subscriptions = useQuery(subscriptionsQuery);
        const unknown = subscriptions.data && !subscriptions.data.some((feed) => feed.feed_id === feedId);
        if (!Number.isSafeInteger(feedId) || unknown) return <NotFound />;

        return <StreamPage key={feedId} stream={{ kind: 'feed', feedId }} />;
    },
});

const folderRoute = createRoute({
    getParentRoute: () => streamRoute,
    path: '/folders/$name',
    component: function FolderPage() {
        const { name } = useParams({ from: '/reader/stream/folders/$name' });
        const folders = useQuery(foldersQuery);
        if (folders.data && !folders.data.some((folder) => folder.name === name)) return <NotFound />;

        return <StreamPage key={name} stream={{ kind: 'folder', name }} />;
    },
});

const subscriptionsRoute = createRoute({
    getParentRoute: () => readerRoute,
    path: '/subscriptions',
    component: SubscriptionsPage,
});

const routeTree = rootRoute.addChildren([
    loginRoute,
    readerRoute.addChildren([
        streamRoute.addChildren([allRoute, starredRoute, feedRoute, folderRoute]),
        subscriptionsRoute,
    ]),
]);

/** The sign-in page, coming back to `href` once signed in. */
export function signInAgain(href: string) {
    return { to: '/login', search: { redirect: href } } as const;
}

export function createReaderRouter(accounts: AccountCache, history?: RouterHistory) {
    return createRouter({
        routeTree,
        history,
        basepath: '/app',
        context: { accounts },
        defaultPreload: 'intent',
        scrollRestoration: true,
        // Each article opens at its top; back and forward still return to where the reader was...
        scrollToTopSelectors: ['#article-pane'],
    });
}

declare module '@tanstack/react-router' {
    interface Register {
        router: ReturnType<typeof createReaderRouter>;
    }
}

function NotFound() {
    return (
        <main className="mx-auto max-w-prose px-6 py-24">
            <h1 className="font-serif text-3xl">There's no page here.</h1>
            <p className="mt-4 text-muted">
                <Link to="/" className="link">
                    Go to all articles
                </Link>
            </p>
        </main>
    );
}
