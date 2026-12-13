import { useInfiniteQuery, useQuery } from '@tanstack/react-query';
import { Link, useNavigate, useSearch } from '@tanstack/react-router';
import { useEffect, useRef } from 'react';

import type { Entry, Stream, Subscription } from '../api';
import { describeFeedStatus } from '../feed-status';
import { formatDate } from '../links';
import { entriesQuery, subscriptionsQuery, useMarkStreamRead } from '../queries';
import type { StreamSearch } from '../router';
import { useShortcuts } from '../shortcuts';
import { ArticleView } from './article';

/** A list of articles with the open one beside it, or in its place on narrow screens. `j` and `k` move
 * through the list. */
export function StreamPage({ stream }: { stream: Stream }) {
    const search: StreamSearch = useSearch({ strict: false });
    const navigate = useNavigate();
    const unreadOnly = stream.kind !== 'starred' && !search.all;
    const entries = useInfiniteQuery(entriesQuery(stream, unreadOnly));
    const subscriptions = useQuery(subscriptionsQuery);
    const markRead = useMarkStreamRead();
    const heading = useRef<HTMLHeadingElement>(null);
    const list = useRef<HTMLOListElement>(null);

    const loaded = entries.data?.pages.flatMap((page) => page.entries) ?? [];
    const subscription =
        stream.kind === 'feed'
            ? subscriptions.data?.find((subscription) => subscription.feed_id === stream.feedId)
            : undefined;
    const title = streamTitle(stream, subscription);
    const selected = search.entry;

    useEffect(() => {
        heading.current?.focus();
    }, []);

    function open(entryId: number | undefined, fromKeyboard = false) {
        void navigate({
            to: '.',
            search: (previous: StreamSearch): StreamSearch => ({ ...previous, entry: entryId }),
            replace: fromKeyboard,
        });
        if (fromKeyboard && entryId !== undefined) {
            requestAnimationFrame(() => {
                const row = list.current?.querySelector<HTMLElement>(`[data-entry-id="${entryId}"]`);
                row?.focus();
                row?.scrollIntoView({ block: 'nearest' });
            });
        }
    }

    function move(by: 1 | -1) {
        const index = loaded.findIndex((entry) => entry.id === selected);
        const next = loaded[index === -1 ? 0 : index + by];
        if (next) {
            open(next.id, true);
        } else if (by === 1 && entries.hasNextPage && !entries.isFetchingNextPage) {
            void entries.fetchNextPage();
        }
    }

    useShortcuts({ j: () => move(1), k: () => move(-1) });

    return (
        <div className="lg:grid lg:h-dvh lg:grid-cols-[minmax(18rem,26rem)_1fr]">
            <section
                aria-labelledby="stream-title"
                className={`${selected ? 'hidden lg:flex' : 'flex'} min-h-0 flex-col border-rule lg:border-r`}
            >
                <header className="border-b border-rule px-4 py-4">
                    <h1
                        id="stream-title"
                        ref={heading}
                        tabIndex={-1}
                        className="text-xl font-semibold focus:outline-none"
                    >
                        {title}
                    </h1>
                    <div className="mt-3 flex flex-wrap items-center gap-2">
                        {stream.kind !== 'starred' && (
                            <Link
                                to="."
                                search={(previous: StreamSearch): StreamSearch => ({
                                    ...previous,
                                    all: unreadOnly ? true : undefined,
                                })}
                                className="button-quiet"
                                aria-pressed={!unreadOnly}
                            >
                                Show read articles
                            </Link>
                        )}
                        <button
                            type="button"
                            className="button-quiet"
                            disabled={!entries.data || markRead.isPending}
                            onClick={() =>
                                entries.data && markRead.mutate({ stream, cutoff: entries.data.pages[0].as_of })
                            }
                        >
                            Mark all as read
                        </button>
                    </div>
                    {subscription && <FeedStatus subscription={subscription} />}
                    {markRead.isError && (
                        <p role="alert" className="mt-2 text-sm text-danger">
                            Marking everything read didn't work: {markRead.error.message}
                        </p>
                    )}
                </header>
                <div className="min-h-0 flex-1 overflow-y-auto" aria-busy={entries.isFetching}>
                    {entries.isPending && <p className="px-4 py-8 text-muted">Loading articles…</p>}
                    {entries.isError && (
                        <div role="alert" className="px-4 py-8">
                            <p>The articles couldn't load: {entries.error.message}</p>
                            <button type="button" className="button-quiet mt-3" onClick={() => void entries.refetch()}>
                                Try again
                            </button>
                        </div>
                    )}
                    {entries.isSuccess && loaded.length === 0 && (
                        <EmptyStream stream={stream} unreadOnly={unreadOnly} />
                    )}
                    {loaded.length > 0 && (
                        <ol ref={list} className="divide-y divide-rule">
                            {loaded.map((entry) => (
                                <EntryRow key={entry.id} entry={entry} selected={entry.id === selected} />
                            ))}
                        </ol>
                    )}
                    {entries.hasNextPage && (
                        <div className="px-4 py-4">
                            <button
                                type="button"
                                className="button-quiet w-full"
                                disabled={entries.isFetchingNextPage}
                                onClick={() => void entries.fetchNextPage()}
                            >
                                {entries.isFetchingNextPage ? 'Loading…' : 'Load more articles'}
                            </button>
                        </div>
                    )}
                </div>
            </section>
            <section
                aria-label="Article"
                className={`${selected ? 'block' : 'hidden lg:block'} min-h-0 overflow-y-auto bg-sheet px-4 sm:px-8`}
            >
                {selected ? (
                    <>
                        <button type="button" className="link mt-4 text-sm lg:hidden" onClick={() => open(undefined)}>
                            Back to {title}
                        </button>
                        <ArticleView key={selected} id={selected} />
                    </>
                ) : (
                    <p className="hidden py-24 text-center text-muted lg:block">
                        Choose an article, or press <kbd className="kbd">j</kbd> to open the first one.
                    </p>
                )}
            </section>
        </div>
    );
}

function EntryRow({ entry, selected }: { entry: Entry; selected: boolean }) {
    return (
        <li>
            <Link
                to="."
                search={(previous: StreamSearch): StreamSearch => ({ ...previous, entry: entry.id })}
                data-entry-id={entry.id}
                aria-current={selected ? 'true' : undefined}
                className={`entry-row ${selected ? 'entry-row-selected' : ''}`}
            >
                <span className="flex items-start gap-2">
                    <span
                        aria-hidden="true"
                        className={`mt-2 size-2 shrink-0 rounded-full ${entry.is_read ? 'bg-transparent' : 'bg-accent'}`}
                    />
                    <span className="min-w-0 flex-1">
                        <span className={`block ${entry.is_read ? 'text-muted' : 'font-semibold text-ink'}`}>
                            {entry.title || 'Untitled article'}
                        </span>
                        <span className="mt-1 flex gap-3 text-xs text-muted">
                            <span className="truncate">{entry.feed_title}</span>
                            <time dateTime={entry.published_at ?? entry.first_seen_at} className="shrink-0">
                                {formatDate(entry.published_at ?? entry.first_seen_at)}
                            </time>
                        </span>
                    </span>
                    {entry.is_starred && (
                        <span className="text-star" aria-label="starred">
                            ★
                        </span>
                    )}
                    <span className="sr-only">{entry.is_read ? ', read' : ', unread'}</span>
                </span>
            </Link>
        </li>
    );
}

function FeedStatus({ subscription }: { subscription: Subscription }) {
    const { status } = subscription;
    if (status.state === 'fetched') return null;

    return (
        <p className={`mt-3 text-sm ${status.state === 'failing' ? 'text-danger' : 'text-muted'}`}>
            {describeFeedStatus(status)}
        </p>
    );
}

function EmptyStream({ stream, unreadOnly }: { stream: Stream; unreadOnly: boolean }) {
    if (unreadOnly) {
        return (
            <div className="px-4 py-12 text-center">
                <p className="text-ink">You've read everything here.</p>
                <Link
                    to="."
                    search={(previous: StreamSearch): StreamSearch => ({ ...previous, all: true })}
                    className="link mt-2 inline-block text-sm"
                >
                    Show read articles
                </Link>
            </div>
        );
    }

    const message = {
        all: 'No articles yet.',
        starred: 'Star an article with s or its star button to keep it here.',
        feed: 'This feed has no articles yet.',
        folder: 'No articles in this folder yet.',
    }[stream.kind];

    return (
        <div className="px-4 py-12 text-center">
            <p className="text-ink">{message}</p>
            {stream.kind === 'all' && (
                <Link to="/subscriptions" className="link mt-2 inline-block text-sm">
                    Add a feed
                </Link>
            )}
        </div>
    );
}

function streamTitle(stream: Stream, subscription: Subscription | undefined): string {
    switch (stream.kind) {
        case 'all':
            return 'All articles';
        case 'starred':
            return 'Starred';
        case 'feed':
            return subscription?.title ?? 'Feed';
        case 'folder':
            return stream.name;
    }
}
