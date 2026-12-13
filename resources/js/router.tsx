import type { QueryClient } from '@tanstack/react-query';
import {
    createRootRouteWithContext,
    createRoute,
    createRouter,
    type ErrorComponentProps,
    Link,
    Outlet,
    redirect,
    type RouterHistory,
} from '@tanstack/react-router';

import { ApiError } from './api';
import { LoginPage } from './pages/login';
import { ReaderLayout } from './pages/reader-layout';
import { StreamPage } from './pages/stream';
import { sessionQuery } from './queries';
import { ALL, parseFeedId } from './stream';
import { BUTTON } from './ui';

/** Whether an account is signed in. Any failure other than "signed out" is left to the error page. */
async function signedIn(client: QueryClient): Promise<boolean> {
    try {
        await client.ensureQueryData(sessionQuery);
        return true;
    } catch (error) {
        if (error instanceof ApiError && error.status === 401) return false;
        throw error;
    }
}

/** A page inside the app to return to after signing in, never another site's. */
function returnPath(value: unknown): string | undefined {
    return typeof value === 'string' && /^\/(?!\/|login)/.test(value) ? value : undefined;
}

const rootRoute = createRootRouteWithContext<{ queryClient: QueryClient }>()({ component: Outlet });

const loginRoute = createRoute({
    getParentRoute: () => rootRoute,
    path: '/login',
    validateSearch: (search: Record<string, unknown>): { redirect?: string } => {
        const path = returnPath(search.redirect);
        return path ? { redirect: path } : {};
    },
    beforeLoad: async ({ context }) => {
        if (await signedIn(context.queryClient)) throw redirect({ to: '/' });
    },
    component: LoginPage,
});

/** Every page that needs an account. Their addresses share the "unread only" choice. */
const readerRoute = createRoute({
    getParentRoute: () => rootRoute,
    id: 'reader',
    validateSearch: (search: Record<string, unknown>): { show?: 'unread' } =>
        search.show === 'unread' ? { show: 'unread' } : {},
    beforeLoad: async ({ context, location }) => {
        if (!(await signedIn(context.queryClient))) {
            throw redirect({ to: '/login', search: { redirect: returnPath(location.href) } });
        }
    },
    component: ReaderLayout,
});

const allRoute = createRoute({
    getParentRoute: () => readerRoute,
    path: '/',
    component: () => <StreamPage stream={ALL} />,
});

const starredRoute = createRoute({
    getParentRoute: () => readerRoute,
    path: '/starred',
    component: () => <StreamPage stream={{ kind: 'starred' }} />,
});

const feedRoute = createRoute({
    getParentRoute: () => readerRoute,
    path: '/feeds/$feedId',
    component: function FeedPage() {
        const feedId = parseFeedId(feedRoute.useParams().feedId);

        return feedId === null ? <NotFound /> : <StreamPage stream={{ kind: 'feed', feedId }} />;
    },
});

const folderRoute = createRoute({
    getParentRoute: () => readerRoute,
    path: '/folders/$name',
    component: function FolderPage() {
        return <StreamPage stream={{ kind: 'folder', name: folderRoute.useParams().name }} />;
    },
});

function NotFound() {
    return (
        <div className="mx-auto max-w-[46rem] px-5 pt-8 font-ui text-[14px] text-ink">
            <h1 className="text-[24px] leading-tight font-semibold tracking-[-0.015em]">There's no page here</h1>
            <p className="mt-1 mb-5 text-muted">The address may be mistyped, or the feed or folder may be gone.</p>
            <Link to="/" className={BUTTON}>
                Go to all articles
            </Link>
        </div>
    );
}

function Failed({ error, reset }: ErrorComponentProps) {
    return (
        <div className="mx-auto max-w-[46rem] px-5 pt-8 font-ui text-[14px] text-ink">
            <h1 className="text-[24px] leading-tight font-semibold tracking-[-0.015em]">offprint couldn't load</h1>
            <p role="alert" className="mt-1 mb-5 text-muted">
                {error instanceof ApiError
                    ? error.message
                    : "The server couldn't be reached. Check your connection and try again."}
            </p>
            <button type="button" className={BUTTON} onClick={reset}>
                Try again
            </button>
        </div>
    );
}

const routeTree = rootRoute.addChildren([
    loginRoute,
    readerRoute.addChildren([allRoute, starredRoute, feedRoute, folderRoute]),
]);

export function createAppRouter(queryClient: QueryClient, history?: RouterHistory) {
    return createRouter({
        routeTree,
        history,
        basepath: '/app',
        context: { queryClient },
        defaultNotFoundComponent: NotFound,
        defaultErrorComponent: Failed,
    });
}

declare module '@tanstack/react-router' {
    interface Register {
        router: ReturnType<typeof createAppRouter>;
    }
}
