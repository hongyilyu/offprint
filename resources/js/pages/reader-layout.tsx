import { useMutation, useQuery } from '@tanstack/react-query';
import { Link, Outlet, useNavigate, useRouteContext, useRouterState } from '@tanstack/react-router';
import { useEffect, useState } from 'react';

import { ApiError, type Folder, type Subscription, errorMessage } from '../api';
import { describeFeedStatus } from '../feed-status';
import { foldersQuery, sessionQuery, signOutMutation, subscriptionsQuery } from '../queries';

const activeNavItem = { 'aria-current': 'page', className: 'nav-item-active' } as const;

/** The signed-in reader: feeds and folders beside the page, in a panel of their own on narrow screens. */
export function ReaderLayout() {
    const [feedsOpen, setFeedsOpen] = useState(false);
    const path = useRouterState({ select: (state) => state.location.pathname });

    useEffect(() => setFeedsOpen(false), [path]);

    return (
        <div className="min-h-dvh bg-paper text-ink lg:grid lg:grid-cols-[16rem_1fr]">
            <a href="#main" className="skip-link">
                Skip to articles
            </a>
            <div className="flex items-center justify-between border-b border-rule px-4 py-3 lg:hidden">
                <Link to="/" className="font-serif text-xl italic">
                    offprint
                </Link>
                <button
                    type="button"
                    className="button-quiet"
                    aria-expanded={feedsOpen}
                    aria-controls="sidebar"
                    onClick={() => setFeedsOpen((open) => !open)}
                >
                    Feeds
                </button>
            </div>
            <Sidebar open={feedsOpen} />
            <main id="main" tabIndex={-1} className="min-w-0 focus:outline-none">
                <Outlet />
            </main>
        </div>
    );
}

function Sidebar({ open }: { open: boolean }) {
    const subscriptions = useQuery(subscriptionsQuery);
    const folders = useQuery(foldersQuery);
    const total = subscriptions.data?.reduce((sum, subscription) => sum + subscription.unread, 0);
    const unfiled = subscriptions.data?.filter((subscription) => subscription.folder === null) ?? [];

    return (
        <aside
            id="sidebar"
            className={`${open ? 'block' : 'hidden'} border-b border-rule lg:sticky lg:top-0 lg:flex lg:h-dvh lg:flex-col lg:border-b-0 lg:border-r`}
        >
            <div className="hidden px-5 pb-2 pt-6 lg:block">
                <Link to="/" className="font-serif text-2xl italic">
                    offprint
                </Link>
            </div>
            <nav aria-label="Feeds" className="flex-1 overflow-y-auto px-3 py-3 text-sm">
                <ul className="space-y-0.5">
                    <li>
                        <NavItem to="/" label="All articles" unread={total} exact />
                    </li>
                    <li>
                        <NavItem to="/starred" label="Starred" />
                    </li>
                </ul>
                {subscriptions.isError && (
                    <p role="alert" className="mt-4 px-2 text-danger">
                        Your feeds couldn't load.
                    </p>
                )}
                {folders.data?.map((folder) => (
                    <FolderGroup key={folder.name} folder={folder} subscriptions={subscriptions.data ?? []} />
                ))}
                {unfiled.length > 0 && (
                    <ul className="mt-4 space-y-0.5">
                        {unfiled.map((subscription) => (
                            <li key={subscription.feed_id}>
                                <FeedItem subscription={subscription} />
                            </li>
                        ))}
                    </ul>
                )}
            </nav>
            <Account />
        </aside>
    );
}

function FolderGroup({ folder, subscriptions }: { folder: Folder; subscriptions: Subscription[] }) {
    const feeds = subscriptions.filter((subscription) => subscription.folder === folder.name);

    return (
        <div className="mt-4">
            <Link
                to="/folders/$name"
                params={{ name: folder.name }}
                className="nav-item font-semibold"
                activeProps={activeNavItem}
            >
                <span className="truncate">{folder.name}</span>
                <Count unread={folder.unread} />
            </Link>
            {feeds.length > 0 && (
                <ul className="ml-3 mt-0.5 space-y-0.5 border-l border-rule pl-2">
                    {feeds.map((subscription) => (
                        <li key={subscription.feed_id}>
                            <FeedItem subscription={subscription} />
                        </li>
                    ))}
                </ul>
            )}
        </div>
    );
}

function FeedItem({ subscription }: { subscription: Subscription }) {
    return (
        <Link
            to="/feeds/$feedId"
            params={{ feedId: subscription.feed_id }}
            className="nav-item"
            activeProps={activeNavItem}
            title={subscription.status.state === 'failing' ? describeFeedStatus(subscription.status) : undefined}
        >
            <span className="truncate">{subscription.title}</span>
            {subscription.status.state === 'failing' && (
                <>
                    <span aria-hidden="true" className="text-danger">
                        !
                    </span>
                    <span className="sr-only">, last fetch failed</span>
                </>
            )}
            <Count unread={subscription.unread} />
        </Link>
    );
}

function NavItem({
    to,
    label,
    unread,
    exact,
}: {
    to: '/' | '/starred';
    label: string;
    unread?: number;
    exact?: boolean;
}) {
    return (
        <Link
            to={to}
            className="nav-item"
            activeOptions={{ exact: !!exact, includeSearch: false }}
            activeProps={activeNavItem}
        >
            <span>{label}</span>
            {unread !== undefined && <Count unread={unread} />}
        </Link>
    );
}

function Count({ unread }: { unread: number }) {
    if (unread === 0) return null;

    return (
        <span className="ml-auto tabular-nums text-muted">
            {unread}
            <span className="sr-only"> unread</span>
        </span>
    );
}

function Account() {
    const session = useQuery(sessionQuery);
    const { accounts } = useRouteContext({ from: '/reader' });
    const navigate = useNavigate();
    const signOut = useMutation(
        signOutMutation(async () => {
            await navigate({ to: '/login' });
            accounts.signedOut();
        }),
    );
    // A 401 is the account cache's to answer: the session had already ended...
    const failure = signOut.error instanceof ApiError && signOut.error.status === 401 ? null : signOut.error;

    return (
        <div className="space-y-2 border-t border-rule px-5 py-4 text-sm">
            <Link to="/subscriptions" className="link" activeProps={{ 'aria-current': 'page' }}>
                Manage feeds
            </Link>
            <p className="truncate text-muted">{session.data?.user.email}</p>
            <button type="button" className="link" onClick={() => signOut.mutate()} disabled={signOut.isPending}>
                {failure ? 'Try signing out again' : 'Sign out'}
            </button>
            {failure && (
                <p role="alert" className="text-danger">
                    You're still signed in. {errorMessage(failure)}
                </p>
            )}
        </div>
    );
}
