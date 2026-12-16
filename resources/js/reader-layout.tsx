import { Link, usePoll } from '@inertiajs/react';
import { type ReactNode, useState } from 'react';

import { AccentPicker } from './accent';
import { SetupDialog, SubscribeDialog } from './dialogs';
import { ARTICLES_ID, focusArticles } from './focus';
import { feedGroups, isFailing, type Library, streamView } from './library';
import { Chevron, Wordmark } from './marks';
import { RefreshButton, RefreshProvider } from './refresh';
import { ALL, type Show, STARRED, type Stream, streamHref } from './stream';
import type { Subscription } from './types';
import { BUTTON, PRIMARY, QUIET } from './ui';

const LIBRARY_REFRESH_MS = 60_000;

type Dialog = 'subscribe' | 'setup' | null;

/** The frame stays across visits, and with it which folders are closed, whether the phone menu is open and
 * which dialog is. The stream and its `show` choice are absent on an error page. */
export function ReaderLayout({
    library,
    user,
    stream,
    show = 'all',
    children,
}: {
    library: Library;
    user: { email: string };
    stream?: Stream;
    show?: Show;
    children: ReactNode;
}) {
    const [dialog, setDialog] = useState<Dialog>(null);
    const [menuOpen, setMenuOpen] = useState(false);
    usePoll(LIBRARY_REFRESH_MS, { only: ['library'] });

    function showArticles() {
        setMenuOpen(false);
        focusArticles();
    }

    return (
        <RefreshProvider library={library} stream={stream}>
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
                    <div className="flex gap-2 px-3 pb-4">
                        <button type="button" className={`${PRIMARY} flex-1`} onClick={() => setDialog('subscribe')}>
                            Subscribe to a feed
                        </button>
                        <RefreshButton target={ALL} />
                    </div>

                    <div className={`flex-1 pb-3 ${menuOpen ? '' : 'max-md:hidden'}`}>
                        <FeedNav library={library} current={stream} show={show} onNavigate={showArticles} />
                    </div>

                    <div className={`border-t border-rule px-2 py-2 ${menuOpen ? '' : 'max-md:hidden'}`}>
                        <div className="flex items-center justify-between gap-2 pr-1">
                            <button type="button" className={QUIET} onClick={() => setDialog('setup')}>
                                Set up a reader
                            </button>
                            <AccentPicker />
                        </div>
                        <div className="flex items-center justify-between gap-2">
                            <span className="min-w-0 truncate pl-3 text-[13px] text-muted" title={user.email}>
                                {user.email}
                            </span>
                            <Link href="/app/session" method="delete" as="button" className={QUIET}>
                                Sign out
                            </Link>
                        </div>
                    </div>
                </nav>

                <main
                    id={ARTICLES_ID}
                    tabIndex={-1}
                    scroll-region=""
                    className="min-w-0 bg-surface focus:outline-none max-md:flex-1 md:overflow-y-auto"
                >
                    {children}
                </main>

                {dialog === 'subscribe' && (
                    <SubscribeDialog
                        folders={library.folders.map((folder) => folder.name)}
                        onClose={() => setDialog(null)}
                    />
                )}
                {dialog === 'setup' && <SetupDialog email={user.email} onClose={() => setDialog(null)} />}
            </div>
        </RefreshProvider>
    );
}

function NavItem({
    stream,
    currentHref,
    show,
    name,
    unread,
    icon,
    failing = false,
    className = '',
    onNavigate,
}: {
    stream: Stream;
    currentHref: string | undefined;
    show: Show;
    name: string;
    unread: number | null;
    icon?: string | null;
    failing?: boolean;
    className?: string;
    onNavigate: () => void;
}) {
    const counted = unread !== null && unread > 0;
    const href = streamHref(stream, show);

    return (
        <Link
            href={href}
            onClick={onNavigate}
            aria-current={currentHref === href ? 'page' : undefined}
            aria-label={[name, failing && 'failing', counted && `${unread} unread`].filter(Boolean).join(', ')}
            className="flex h-[30px] w-full items-center gap-2 rounded-md pr-2 pl-7 hover:bg-wash aria-[current=page]:bg-selected aria-[current=page]:font-semibold"
        >
            {icon && <FeedIcon src={icon} />}
            <span className={`min-w-0 truncate ${className}`}>{name}</span>
            {/* Beside the name, not inside it, so a name too long to fit doesn't cut the mark off. */}
            {failing && <span className="size-1.5 shrink-0 rounded-full bg-alert" />}
            {counted && <span className="ml-auto text-[12px] font-medium tabular-nums">{unread}</span>}
        </Link>
    );
}

/** A feed's icon in its row's left padding, centred under a folder's chevron, so a feed's name starts at the same
 * place with or without one. It is placed against the row's `<li>`, not the link, because a positioned link would
 * paint over a folder row's chevron. */
function FeedIcon({ src }: { src: string }) {
    const [failed, setFailed] = useState(false);
    if (failed) {
        return null;
    }

    return (
        <img
            src={src}
            alt=""
            width={16}
            height={16}
            loading="lazy"
            decoding="async"
            onError={() => setFailed(true)}
            className="absolute top-[7px] left-1.5 size-4 rounded-xs bg-tile"
        />
    );
}

function FeedNav({
    library,
    current,
    show,
    onNavigate,
}: {
    library: Library;
    current: Stream | undefined;
    show: Show;
    onNavigate: () => void;
}) {
    const [closed, setClosed] = useState<string[]>([]);
    const all = streamView(library, ALL);
    const starred = streamView(library, STARRED);
    const item = { currentHref: current && streamHref(current, show), show, onNavigate };

    const feed = (subscription: Subscription) => (
        <li key={subscription.feed_id} className="relative">
            <NavItem
                {...item}
                stream={{ kind: 'feed', feed_id: subscription.feed_id }}
                name={subscription.title}
                unread={subscription.unread}
                icon={subscription.icon_url}
                failing={isFailing(subscription)}
            />
        </li>
    );

    return (
        <ul className="px-2">
            <li>
                <NavItem {...item} stream={ALL} name={all.title} unread={all.unread} />
            </li>
            <li>
                <NavItem {...item} stream={STARRED} name={starred.title} unread={starred.unread} />
            </li>
            {feedGroups(library).map(({ folder, feeds }) => {
                if (folder === null) {
                    return (
                        <li key="" className="mt-3">
                            <ul aria-label="Feeds without a folder">{feeds.map(feed)}</ul>
                        </li>
                    );
                }
                const expanded = !closed.includes(folder.name);
                return (
                    <li key={folder.name} className="relative mt-3">
                        <button
                            type="button"
                            aria-label={`${folder.name} folder`}
                            aria-expanded={expanded}
                            onClick={() =>
                                setClosed(
                                    expanded ? [...closed, folder.name] : closed.filter((name) => name !== folder.name),
                                )
                            }
                            className="absolute top-[5px] left-1 grid size-5 place-items-center rounded text-muted hover:bg-wash hover:text-ink"
                        >
                            <Chevron open={expanded} />
                        </button>
                        <NavItem
                            {...item}
                            stream={{ kind: 'folder', name: folder.name }}
                            name={folder.name}
                            unread={folder.unread}
                            className="font-medium"
                        />
                        {expanded && feeds.length > 0 && (
                            <ul aria-label={`Feeds in ${folder.name}`}>{feeds.map(feed)}</ul>
                        )}
                    </li>
                );
            })}
        </ul>
    );
}
