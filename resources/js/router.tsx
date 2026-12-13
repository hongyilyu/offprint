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
    useRouter,
} from '@tanstack/react-router';
import { useState } from 'react';

import { errorMessage, isSignedOut } from './api';
import { LoginPage } from './pages/login';
import { ReaderLayout } from './pages/reader-layout';
import { StreamPage } from './pages/stream';
import { sessionQuery } from './queries';
import { ALL, parseFeedId, STARRED } from './stream';
import { Button, BUTTON, PageMessage } from './ui';

/** Whether an account is signed in. Any failure other than "signed out" is left to the error page. */
async function signedIn(client: QueryClient): Promise<boolean> {
    try {
        await client.ensureQueryData(sessionQuery);
        return true;
    } catch (error) {
        if (isSignedOut(error)) return false;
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
    component: () => <StreamPage stream={STARRED} />,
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
        <PageMessage
            title="There's no page here"
            action={
                <Link to="/" className={BUTTON}>
                    Go to all articles
                </Link>
            }
        >
            The address may be mistyped, or the feed or folder may be gone.
        </PageMessage>
    );
}

function Failed({ error }: ErrorComponentProps) {
    const router = useRouter();
    const [trying, setTrying] = useState(false);

    return (
        <PageMessage
            title="offprint couldn't load"
            action={
                <Button
                    className={BUTTON}
                    unavailable={trying}
                    onClick={() => {
                        setTrying(true);
                        // The check that failed ran before the page, so the page has to be loaded again, not
                        // redrawn.
                        void router.invalidate().finally(() => setTrying(false));
                    }}
                >
                    {trying ? 'Trying again' : 'Try again'}
                </Button>
            }
        >
            <p role="alert">{errorMessage(error)}</p>
        </PageMessage>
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

type AppRouter = ReturnType<typeof createAppRouter>;

/** Go to the sign-in page from wherever the account was, so signing in again returns there. */
export function openSignIn(router: AppRouter) {
    void router.navigate({ to: '/login', search: { redirect: returnPath(router.state.location.href) } });
}

declare module '@tanstack/react-router' {
    interface Register {
        router: AppRouter;
    }
}
