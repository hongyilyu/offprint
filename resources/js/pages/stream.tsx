import { useInfiniteQuery, useQuery } from '@tanstack/react-query';
import { Link, useNavigate, useSearch } from '@tanstack/react-router';
import { useEffect, useRef, useState } from 'react';

import { type Entry, type Stream, type Subscription, entryDate, entryTitle } from '../api';
import { formatDate } from '../dates';
import { useDocumentTitle } from '../document-title';
import { FeedStatusLine } from '../feed-status';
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
    const moving = useRef(false);
    // The article that takes focus when it shows: one opened from the keyboard, or any on a narrow screen,
    // where opening it hides the list that had focus...
    const [focused, setFocused] = useState(() => (search.entry !== undefined && !wideLayout() ? search.entry : null));

    const loaded = entries.data?.pages.flatMap((page) => page.entries) ?? [];
    const subscription =
        stream.kind === 'feed'
            ? subscriptions.data?.find((subscription) => subscription.feed_id === stream.feedId)
            : undefined;
    const title = streamTitle(stream, subscription);
    const selected = search.entry;
    const opened = loaded.find((entry) => entry.id === selected);
    useDocumentTitle(opened ? entryTitle(opened) : title);

    useEffect(() => {
        if (focused === null) heading.current?.focus();
    }, []);

    function row(entryId: number) {
        return list.current?.querySelector<HTMLElement>(`[data-entry-id="${entryId}"]`);
    }

    function open(entryId: number, fromKeyboard: boolean) {
        setFocused(fromKeyboard || !wideLayout() ? entryId : null);
        void navigate({ to: '.', search: withSearch({ entry: entryId }), replace: fromKeyboard });
        if (fromKeyboard) requestAnimationFrame(() => row(entryId)?.scrollIntoView({ block: 'nearest' }));
    }

    async function backToList(from: number) {
        await navigate({ to: '.', search: withSearch({ entry: undefined }), resetScroll: false });
        requestAnimationFrame(() => {
            row(from)?.focus();
            row(from)?.scrollIntoView({ block: 'center' });
        });
    }

    // One move at a time, so `j` pressed again while the next page loads doesn't open a second entry...
    async function move(by: 1 | -1) {
        if (moving.current) return;
        moving.current = true;
        try {
            const more = entries.hasNextPage
                ? async () =>
                      (await entries.fetchNextPage({ cancelRefetch: false })).data?.pages.flatMap(
                          (page) => page.entries,
                      ) ?? []
                : undefined;
            const next = await step(loaded, selected, by, more);
            if (next) open(next.id, true);
        } finally {
            moving.current = false;
        }
    }

    useShortcuts({ j: () => void move(1), k: () => void move(-1) });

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
                            <button
                                type="button"
                                className="button-quiet"
                                aria-pressed={!unreadOnly}
                                onClick={() =>
                                    void navigate({
                                        to: '.',
                                        search: withSearch({ all: unreadOnly ? true : undefined }),
                                    })
                                }
                            >
                                Show read articles
                            </button>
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
                    {subscription && subscription.status.state !== 'fetched' && (
                        <FeedStatusLine status={subscription.status} className="mt-3 text-sm" />
                    )}
                    {markRead.isError && (
                        <p role="alert" className="mt-2 text-sm text-danger">
                            Marking everything read didn't work: {markRead.error.message}
                        </p>
                    )}
                </header>
                <div
                    className="min-h-0 flex-1 overflow-y-auto"
                    aria-busy={entries.isFetching}
                    data-scroll-restoration-id={`entries-${streamKey(stream)}`}
                >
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
                        <EmptyStream stream={stream} subscription={subscription} unreadOnly={unreadOnly} />
                    )}
                    {loaded.length > 0 && (
                        <ol ref={list} className="divide-y divide-rule">
                            {loaded.map((entry) => (
                                <EntryRow
                                    key={entry.id}
                                    entry={entry}
                                    selected={entry.id === selected}
                                    onOpen={() => setFocused(wideLayout() ? null : entry.id)}
                                />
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
                id="article-pane"
                aria-label="Article"
                className={`${selected ? 'block' : 'hidden lg:block'} min-h-0 overflow-y-auto bg-sheet px-4 sm:px-8`}
            >
                {selected ? (
                    <>
                        <button
                            type="button"
                            className="link mt-4 text-sm lg:hidden"
                            onClick={() => void backToList(selected)}
                        >
                            Back to {title}
                        </button>
                        <ArticleView key={selected} id={selected} takeFocus={focused === selected} />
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

/** The entry `by` steps to from the open one in a newest-first list, or the first one when none is open. An open
 * entry that left the list, as a read one does when an unread-only list loads again, is placed by its id. */
export function neighbor(entries: Entry[], selected: number | undefined, by: 1 | -1): Entry | undefined {
    if (selected === undefined) return entries[0];

    const index = entries.findIndex((entry) => entry.id === selected);
    if (index !== -1) return entries[index + by];

    return by === 1 ? entries.find((entry) => entry.id < selected) : entries.findLast((entry) => entry.id > selected);
}

/** Where `j` or `k` goes: a neighbor in the loaded list, or past the last one, the first entry of the next page,
 * which `more` loads and returns with the rest. */
export async function step(
    entries: Entry[],
    selected: number | undefined,
    by: 1 | -1,
    more: (() => Promise<Entry[]>) | undefined,
): Promise<Entry | undefined> {
    const next = neighbor(entries, selected, by);
    if (next || by === -1 || !more) return next;

    return neighbor(await more(), selected, by);
}

function EntryRow({ entry, selected, onOpen }: { entry: Entry; selected: boolean; onOpen: () => void }) {
    return (
        <li>
            <Link
                to="."
                search={withSearch({ entry: entry.id })}
                onClick={onOpen}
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
                        {entry.title || !entry.excerpt ? (
                            <span className={`block ${entry.is_read ? 'text-muted' : 'font-semibold text-ink'}`}>
                                {entryTitle(entry)}
                            </span>
                        ) : (
                            <span className={`line-clamp-2 ${entry.is_read ? 'text-muted' : 'text-ink'}`}>
                                {entry.excerpt}
                            </span>
                        )}
                        <span className="mt-1 flex gap-3 text-xs text-muted">
                            <span className="truncate">{entry.feed_title}</span>
                            <time dateTime={entryDate(entry)} className="shrink-0">
                                {formatDate(entryDate(entry))}
                            </time>
                        </span>
                    </span>
                    {entry.is_starred && (
                        <>
                            <span aria-hidden="true" className="text-star">
                                ★
                            </span>
                            <span className="sr-only">, starred</span>
                        </>
                    )}
                    <span className="sr-only">{entry.is_read ? ', read' : ', unread'}</span>
                </span>
            </Link>
        </li>
    );
}

function EmptyStream({
    stream,
    subscription,
    unreadOnly,
}: {
    stream: Stream;
    subscription: Subscription | undefined;
    unreadOnly: boolean;
}) {
    if (subscription?.status.state === 'waiting') {
        return (
            <div className="px-4 py-12 text-center">
                <p className="text-ink">
                    This feed's articles appear here after its first fetch, within a minute or so.
                </p>
            </div>
        );
    }
    if (unreadOnly) {
        return (
            <div className="px-4 py-12 text-center">
                <p className="text-ink">You've read everything here.</p>
                <Link to="." search={withSearch({ all: true })} className="link mt-2 inline-block text-sm">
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

/** Whether the list and the article show side by side, at Tailwind's `lg` breakpoint. */
function wideLayout(): boolean {
    return window.matchMedia('(min-width: 64rem)').matches;
}

/** A name for the stream's list that scroll restoration keeps apart from every other stream's... */
function streamKey(stream: Stream): string {
    switch (stream.kind) {
        case 'all':
        case 'starred':
            return stream.kind;
        case 'feed':
            return `feed-${stream.feedId}`;
        case 'folder':
            return `folder-${encodeURIComponent(stream.name)}`;
    }
}

/** The page's search with these fields changed, for a link or a navigation that keeps the rest. */
function withSearch(patch: StreamSearch) {
    return (previous: StreamSearch): StreamSearch => ({ ...previous, ...patch });
}
