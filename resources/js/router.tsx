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
    useRouterState,
} from '@tanstack/react-router';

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

/** A page inside the app to return to after signing in. Never another site's, and never one that `.` or `..`
 * would walk out of the app, since signing in loads the address as a new page. */
function returnPath(value: unknown): string | undefined {
    if (typeof value !== 'string' || !/^\/(?!\/|login)/.test(value)) return undefined;
    const steps = value.split(/[?#]/)[0].split(/[/\\]/);

    return steps.some((step) => /^(\.|%2e){1,2}$/i.test(step)) ? undefined : value;
}

const rootRoute = createRootRouteWithContext<{ queryClient: QueryClient }>()({ component: Outlet });

const loginRoute = createRoute({
    getParentRoute: () => rootRoute,
    path: '/login',
    // A refused value is set to undefined, not left out: a key left out keeps what the address said.
    validateSearch: (search: Record<string, unknown>): { redirect?: string } => ({
        redirect: returnPath(search.redirect),
    }),
    beforeLoad: async ({ context }) => {
        if (await signedIn(context.queryClient)) throw redirect({ to: '/' });
    },
    component: LoginPage,
});

/** Every page that needs an account. Their addresses share the "unread only" choice. */
const readerRoute = createRoute({
    getParentRoute: () => rootRoute,
    id: 'reader',
    validateSearch: (search: Record<string, unknown>): { show?: 'unread' } => ({
        show: search.show === 'unread' ? 'unread' : undefined,
    }),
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
    // This page is drawn afresh each time the load is tried, so the router says whether it is trying, and the
    // button takes the keyboard back each time.
    const trying = useRouterState({ select: (state) => state.isLoading });

    return (
        <PageMessage
            title="offprint couldn't load"
            action={
                // The check that failed ran before the page, so the page has to be loaded again, not redrawn.
                <Button autoFocus className={BUTTON} unavailable={trying} onClick={() => void router.invalidate()}>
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

// Addresses to start the page over at. Each is a whole address, with the app's base path.

/** The sign-in page, saying where the account was so that signing in again returns there, unless `returning`
 * is false. */
export function signInAddress(router: AppRouter, returning = true): string {
    const redirect = returning ? returnPath(router.state.location.href) : undefined;

    return router.buildLocation({ to: '/login', search: { redirect } }).href;
}

/** The page to open after signing in: the one first asked for, or the front page. */
export function signedInAddress(router: AppRouter, redirect: string | undefined): string {
    return `${router.basepath}${redirect ?? ''}`;
}

declare module '@tanstack/react-router' {
    interface Register {
        router: AppRouter;
    }
}
