import { useQuery } from '@tanstack/react-query';
import { Outlet, useNavigate } from '@tanstack/react-router';
import { useState, useSyncExternalStore } from 'react';

import { AccentPicker } from '../accent';
import type { Subscription } from '../api';
import { SetupDialog, SubscribeDialog } from '../dialogs';
import { feedGroups, type Library } from '../library';
import { StreamLink, useOpenStream } from '../links';
import { Chevron, Wordmark } from '../marks';
import { currentNotice, onNoticeChange, showNotice } from '../notices';
import { sessionQuery, useLibrary, useSignOut } from '../queries';
import { ALL, type Stream } from '../stream';
import { BUTTON, PRIMARY, QUIET } from '../ui';

type Dialog = 'subscribe' | 'setup' | null;

/** The frame every signed-in page shares: the feeds down the left, the open page on the right. */
export function ReaderLayout() {
    const { library, error, retry } = useLibrary();
    const session = useQuery(sessionQuery);
    const signOut = useSignOut();
    const navigate = useNavigate();
    const openStream = useOpenStream();
    const [dialog, setDialog] = useState<Dialog>(null);
    const [navOpen, setNavOpen] = useState(false);
    const email = session.data?.user.email ?? '';

    return (
        <div className="min-h-screen bg-bg font-ui text-[14px] text-ink md:grid md:h-screen md:grid-cols-[18rem_minmax(0,1fr)]">
            <nav
                aria-label="Feeds"
                className="flex flex-col border-rule max-md:border-b md:overflow-y-auto md:border-r"
            >
                <div className="flex items-center justify-between px-4 pt-5 pb-4">
                    <Wordmark className="text-[1.9rem]" />
                    <button
                        type="button"
                        className={`${BUTTON} md:hidden`}
                        aria-expanded={navOpen}
                        onClick={() => setNavOpen(!navOpen)}
                    >
                        Feeds
                    </button>
                </div>
                <div className="px-3 pb-4">
                    <button type="button" className={`${PRIMARY} w-full`} onClick={() => setDialog('subscribe')}>
                        Subscribe to a feed
                    </button>
                </div>

                <div className={`flex-1 pb-3 ${navOpen ? '' : 'max-md:hidden'}`}>
                    {library ? (
                        <FeedNav library={library} onNavigate={() => setNavOpen(false)} />
                    ) : error ? (
                        <div className="px-4">
                            <p role="alert" className="mb-2 text-alert">
                                Your feeds couldn't load.
                            </p>
                            <button type="button" className={BUTTON} onClick={retry}>
                                Try again
                            </button>
                        </div>
                    ) : (
                        <p className="px-4 text-muted">Loading your feeds</p>
                    )}
                </div>

                <div className={`border-t border-rule px-2 py-2 ${navOpen ? '' : 'max-md:hidden'}`}>
                    <div className="flex items-center justify-between gap-2 pr-1">
                        <button type="button" className={QUIET} onClick={() => setDialog('setup')}>
                            Set up a reader
                        </button>
                        <AccentPicker />
                    </div>
                    <div className="flex items-center justify-between gap-2">
                        <span className="min-w-0 truncate pl-3 text-[13px] text-muted" title={email}>
                            {email}
                        </span>
                        <button
                            type="button"
                            className={QUIET}
                            disabled={signOut.isPending}
                            onClick={() =>
                                signOut.mutate(undefined, { onSuccess: () => void navigate({ to: '/login' }) })
                            }
                        >
                            Sign out
                        </button>
                    </div>
                </div>
            </nav>

            <main className="min-w-0 bg-surface md:overflow-y-auto">
                <Notice />
                <Outlet />
            </main>

            {dialog === 'subscribe' && (
                <SubscribeDialog
                    folders={library?.folders.map((folder) => folder.name) ?? []}
                    onClose={() => setDialog(null)}
                    onSubscribed={(feedId) => {
                        setDialog(null);
                        openStream({ kind: 'feed', feedId });
                    }}
                />
            )}
            {dialog === 'setup' && <SetupDialog email={email} onClose={() => setDialog(null)} />}
        </div>
    );
}

/** A change that failed where there was no form to say so. */
function Notice() {
    const message = useSyncExternalStore(onNoticeChange, currentNotice);
    if (!message) return null;

    return (
        <div
            role="alert"
            className="flex items-center gap-3 border-b border-alert/25 bg-alert-wash px-5 py-2 text-alert"
        >
            <span className="min-w-0 flex-1">{message}</span>
            <button type="button" className={BUTTON} onClick={() => showNotice(null)}>
                Dismiss
            </button>
        </div>
    );
}

const ITEM =
    'flex h-[30px] w-full items-center gap-2 rounded-md pr-2 pl-7 hover:bg-wash data-[status=active]:bg-selected data-[status=active]:font-semibold';

/** All articles, starred, then each folder with its feeds and their unread counts. A folder folds away. */
function FeedNav({ library, onNavigate }: { library: Library; onNavigate: () => void }) {
    const [closed, setClosed] = useState<string[]>([]);

    const item = (stream: Stream, name: string, unread: number, mark: 'folder' | 'failing' | null = null) => (
        <StreamLink
            stream={stream}
            className={ITEM}
            onClick={onNavigate}
            label={[name, mark === 'failing' && 'failing', unread > 0 && `${unread} unread`].filter(Boolean).join(', ')}
        >
            <span className={`min-w-0 flex-1 truncate ${mark === 'folder' ? 'font-medium' : ''}`}>
                {name}
                {mark === 'failing' && (
                    <span className="ml-1.5 inline-block size-1.5 -translate-y-px rounded-full bg-alert" />
                )}
            </span>
            {unread > 0 && <span className="text-[12px] font-medium tabular-nums">{unread}</span>}
        </StreamLink>
    );
    const feed = (subscription: Subscription) => (
        <li key={subscription.feed_id}>
            {item(
                { kind: 'feed', feedId: subscription.feed_id },
                subscription.title,
                subscription.unread,
                subscription.status.state === 'failing' ? 'failing' : null,
            )}
        </li>
    );

    return (
        <>
            <ul className="px-2">
                <li>
                    {item(
                        ALL,
                        'All articles',
                        library.subscriptions.reduce((sum, subscription) => sum + subscription.unread, 0),
                    )}
                </li>
                <li>{item({ kind: 'starred' }, 'Starred', 0)}</li>
            </ul>

            {feedGroups(library).map(({ folder, feeds }) => {
                const open = folder === null || !closed.includes(folder.name);
                return (
                    <ul key={folder?.name ?? ''} className="mt-3 px-2">
                        {folder && (
                            <li className="relative">
                                <button
                                    type="button"
                                    aria-label={`${open ? 'Collapse' : 'Expand'} ${folder.name}`}
                                    aria-expanded={open}
                                    onClick={() =>
                                        setClosed(
                                            open
                                                ? [...closed, folder.name]
                                                : closed.filter((name) => name !== folder.name),
                                        )
                                    }
                                    className="absolute top-1/2 left-1 grid size-5 -translate-y-1/2 place-items-center rounded text-muted hover:bg-wash hover:text-ink"
                                >
                                    <Chevron open={open} />
                                </button>
                                {item({ kind: 'folder', name: folder.name }, folder.name, folder.unread, 'folder')}
                            </li>
                        )}
                        {open && feeds.map(feed)}
                    </ul>
                );
            })}
        </>
    );
}
