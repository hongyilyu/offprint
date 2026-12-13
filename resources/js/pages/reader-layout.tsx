import { useQuery } from '@tanstack/react-query';
import { Outlet, useRouter } from '@tanstack/react-router';
import { useState } from 'react';

import { AccentPicker } from '../accent';
import { errorMessage, type Subscription } from '../api';
import { SetupDialog, SubscribeDialog } from '../dialogs';
import { feedGroups, isFailing, type Library, streamView } from '../library';
import { ARTICLES_ID, focusArticles, StreamLink, useOpenStream } from '../links';
import { Chevron, Wordmark } from '../marks';
import { LoadedLibrary, sessionQuery, useFailedChange, useLibrary, useSignOut } from '../queries';
import { useStartedOver, useStartOver } from '../starting-over';
import { ALL, STARRED, type Stream } from '../stream';
import { Button, BUTTON, PRIMARY, QUIET } from '../ui';

type Dialog = 'subscribe' | 'setup' | null;

export function ReaderLayout() {
    const { library, error, retry } = useLibrary();
    const session = useQuery(sessionQuery);
    const signOut = useSignOut();
    const failed = useFailedChange();
    const started = useStartedOver();
    const startOver = useStartOver();
    const { basepath } = useRouter();
    const openStream = useOpenStream();
    const [dialog, setDialog] = useState<Dialog>(null);
    const [menuOpen, setMenuOpen] = useState(false);
    const email = session.data?.user.email ?? '';

    function showArticles() {
        setMenuOpen(false);
        focusArticles();
    }

    return (
        <div className="min-h-screen bg-bg font-ui text-[14px] text-ink max-md:flex max-md:flex-col md:grid md:h-screen md:grid-cols-[18rem_minmax(0,1fr)]">
            <a
                href={`#${ARTICLES_ID}`}
                className="sr-only focus:not-sr-only focus:fixed focus:top-2 focus:left-2 focus:z-20 focus:rounded-md focus:bg-surface focus:px-3 focus:py-2"
                onClick={(event) => {
                    event.preventDefault();
                    showArticles();
                }}
            >
                Skip to articles
            </a>

            <nav
                aria-label="Feeds"
                className="flex flex-col border-rule max-md:border-b md:overflow-y-auto md:border-r"
            >
                <div className="flex items-center justify-between px-4 pt-5 pb-4">
                    <Wordmark className="text-[1.9rem]" />
                    <button
                        type="button"
                        className={`${BUTTON} md:hidden`}
                        aria-expanded={menuOpen}
                        onClick={() => setMenuOpen(!menuOpen)}
                    >
                        Menu
                    </button>
                </div>
                <div className="px-3 pb-4">
                    <button type="button" className={`${PRIMARY} w-full`} onClick={() => setDialog('subscribe')}>
                        Subscribe to a feed
                    </button>
                </div>

                <div className={`flex-1 pb-3 ${menuOpen ? '' : 'max-md:hidden'}`}>
                    {library ? (
                        <FeedNav library={library} onNavigate={showArticles} />
                    ) : (
                        // A failure is said once, where the articles would be.
                        !error && <p className="px-4 text-muted">Loading your feeds</p>
                    )}
                </div>

                <div className={`border-t border-rule px-2 py-2 ${menuOpen ? '' : 'max-md:hidden'}`}>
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
                        <Button
                            className={QUIET}
                            unavailable={signOut.isPending}
                            onClick={() =>
                                signOut.mutate(undefined, { onSuccess: () => startOver(`${basepath}/login`) })
                            }
                        >
                            Sign out
                        </Button>
                    </div>
                </div>
            </nav>

            <main
                id={ARTICLES_ID}
                tabIndex={-1}
                className="min-w-0 bg-surface focus:outline-none max-md:flex-1 md:overflow-y-auto"
            >
                {started.startedOver && (
                    <div role="status" className="flex items-center gap-3 border-b border-rule bg-wash px-5 py-2">
                        <span className="min-w-0 flex-1 wrap-anywhere">
                            Another account signed in from another tab, so this page started over. It now shows {email}.
                        </span>
                        <button
                            type="button"
                            className={BUTTON}
                            onClick={() => {
                                started.dismiss();
                                focusArticles();
                            }}
                        >
                            Dismiss
                        </button>
                    </div>
                )}
                {failed.message && (
                    <div
                        role="alert"
                        className="sticky top-0 z-10 flex items-center gap-3 border-b border-alert/25 bg-alert-wash px-5 py-2 text-alert"
                    >
                        <span className="min-w-0 flex-1">{failed.message}</span>
                        <button
                            type="button"
                            className={BUTTON}
                            onClick={() => {
                                failed.dismiss();
                                focusArticles();
                            }}
                        >
                            Dismiss
                        </button>
                    </div>
                )}
                {library ? (
                    <LoadedLibrary value={library}>
                        <Outlet />
                    </LoadedLibrary>
                ) : error ? (
                    <div className="mx-auto max-w-[46rem] px-5 pt-8">
                        <p role="alert" className="mb-2 text-alert">
                            Your feeds couldn't load. {errorMessage(error)}
                        </p>
                        <button
                            type="button"
                            className={BUTTON}
                            onClick={() => {
                                retry();
                                focusArticles();
                            }}
                        >
                            Try again
                        </button>
                    </div>
                ) : (
                    <p className="mx-auto max-w-[46rem] px-5 pt-8 text-muted">Loading</p>
                )}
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

/** One line of the sidebar. A screen reader hears the name, then that it is failing, then its unread count. */
function NavItem({
    stream,
    name,
    unread,
    failing = false,
    className = '',
    onNavigate,
}: {
    stream: Stream;
    name: string;
    unread: number | null;
    failing?: boolean;
    className?: string;
    onNavigate: () => void;
}) {
    const counted = unread !== null && unread > 0;

    return (
        <StreamLink
            stream={stream}
            onClick={onNavigate}
            label={[name, failing && 'failing', counted && `${unread} unread`].filter(Boolean).join(', ')}
            className="flex h-[30px] w-full items-center gap-2 rounded-md pr-2 pl-7 hover:bg-wash data-[status=active]:bg-selected data-[status=active]:font-semibold"
        >
            <span className={`min-w-0 truncate ${className}`}>{name}</span>
            {/* Beside the name, not inside it, so a name too long to fit doesn't cut the mark off. */}
            {failing && <span className="size-1.5 shrink-0 rounded-full bg-alert" />}
            {counted && <span className="ml-auto text-[12px] font-medium tabular-nums">{unread}</span>}
        </StreamLink>
    );
}

function FeedNav({ library, onNavigate }: { library: Library; onNavigate: () => void }) {
    const [closed, setClosed] = useState<string[]>([]);
    const all = streamView(library, ALL);
    const starred = streamView(library, STARRED);

    const feed = (subscription: Subscription) => (
        <li key={subscription.feed_id}>
            <NavItem
                stream={{ kind: 'feed', feedId: subscription.feed_id }}
                name={subscription.title}
                unread={subscription.unread}
                failing={isFailing(subscription)}
                onNavigate={onNavigate}
            />
        </li>
    );

    return (
        <ul className="px-2">
            <li>
                <NavItem stream={ALL} name={all.title} unread={all.unread} onNavigate={onNavigate} />
            </li>
            <li>
                <NavItem stream={STARRED} name={starred.title} unread={starred.unread} onNavigate={onNavigate} />
            </li>
            {feedGroups(library).map(({ folder, feeds }) => {
                if (folder === null) {
                    return (
                        <li key="" className="mt-3">
                            <ul aria-label="Feeds without a folder">{feeds.map(feed)}</ul>
                        </li>
                    );
                }
                const open = !closed.includes(folder.name);
                return (
                    <li key={folder.name} className="relative mt-3">
                        <button
                            type="button"
                            aria-label={`${folder.name} folder`}
                            aria-expanded={open}
                            onClick={() =>
                                setClosed(
                                    open ? [...closed, folder.name] : closed.filter((name) => name !== folder.name),
                                )
                            }
                            className="absolute top-[5px] left-1 grid size-5 place-items-center rounded text-muted hover:bg-wash hover:text-ink"
                        >
                            <Chevron open={open} />
                        </button>
                        <NavItem
                            stream={{ kind: 'folder', name: folder.name }}
                            name={folder.name}
                            unread={folder.unread}
                            className="font-medium"
                            onNavigate={onNavigate}
                        />
                        {open && feeds.length > 0 && <ul aria-label={`Feeds in ${folder.name}`}>{feeds.map(feed)}</ul>}
                    </li>
                );
            })}
        </ul>
    );
}
