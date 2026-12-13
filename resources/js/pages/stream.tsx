import { useInfiniteQuery } from '@tanstack/react-query';
import { getRouteApi, Link, useNavigate } from '@tanstack/react-router';
import { useEffect, useState } from 'react';

import type { Entry } from '../api';
import { FeedSettingsDialog, FolderSettingsDialog } from '../dialogs';
import { ago, byDay, describeStatus, plural } from '../format';
import { failingFeeds, feedIn, holds, type Library, streamTitle, unreadIn } from '../library';
import { StreamLink, useOpenStream } from '../links';
import { Star } from '../marks';
import { entriesQuery, useChangeEntryState, useLibrary, useMarkStreamRead, useRefreshFeed } from '../queries';
import { ALL, type Stream, streamKey } from '../stream';
import { BUTTON, Segmented } from '../ui';

const reader = getRouteApi('/reader');

/** One stream's page: its title, what can be done to it, and its articles under the day they arrived. */
export function StreamPage({ stream }: { stream: Stream }) {
    const { library } = useLibrary();
    const title = library ? streamTitle(library, stream) : '';

    useEffect(() => {
        if (title) document.title = `${title} - offprint`;
    }, [title]);

    if (!library) return <p className="px-5 pt-8 text-muted">Loading</p>;
    if (!holds(library, stream)) return <Missing stream={stream} />;

    return <Articles key={streamKey(stream)} library={library} stream={stream} />;
}

function Missing({ stream }: { stream: Stream }) {
    return (
        <div className="mx-auto max-w-[46rem] px-5 pt-8">
            <h1 className="text-[24px] leading-tight font-semibold tracking-[-0.015em]">
                {stream.kind === 'folder' ? "You don't have this folder" : "You don't follow this feed"}
            </h1>
            <p className="mt-1 mb-5 text-muted">It may have been removed here or in your reader.</p>
            <Link to="/" search className={BUTTON}>
                Go to all articles
            </Link>
        </div>
    );
}

function Articles({ library, stream }: { library: Library; stream: Stream }) {
    const { show } = reader.useSearch();
    const navigate = useNavigate();
    const openStream = useOpenStream();
    const unreadOnly = show === 'unread';
    const entries = useInfiniteQuery(entriesQuery(stream, unreadOnly));
    const markRead = useMarkStreamRead(stream);
    const [settings, setSettings] = useState(false);

    const feed = stream.kind === 'feed' ? feedIn(library, stream.feedId) : undefined;
    const folderFeeds =
        stream.kind === 'folder' ? library.subscriptions.filter((other) => other.folder === stream.name) : [];
    const loaded = entries.data?.pages.flatMap((page) => page.entries) ?? [];
    const unread = unreadIn(library, stream) ?? loaded.filter((entry) => !entry.is_read).length;
    const cutoff = entries.data?.pages[0]?.as_of;
    const folderNames = library.folders.map((folder) => folder.name);

    return (
        <div className="mx-auto max-w-[46rem] px-5 pt-8 pb-24">
            <div className="flex flex-wrap items-start gap-x-2 gap-y-3">
                <div className="min-w-0 flex-1 basis-64">
                    <h1 className="text-[24px] leading-tight font-semibold tracking-[-0.015em] break-words">
                        {streamTitle(library, stream)}
                    </h1>
                    <p className={`mt-1 ${feed?.status.state === 'failing' ? 'text-alert' : 'text-muted'}`}>
                        {summary(library, stream)}
                    </p>
                </div>
                {(feed || stream.kind === 'folder') && (
                    <button type="button" className={BUTTON} onClick={() => setSettings(true)}>
                        {feed ? 'Feed settings' : 'Folder settings'}
                    </button>
                )}
            </div>

            {stream.kind === 'all' && <FailingFeeds library={library} />}

            <div className="mt-6 flex flex-wrap items-center justify-between gap-2">
                <Segmented
                    label="Show"
                    value={unreadOnly ? 'unread' : 'all'}
                    onChange={(value) =>
                        void navigate({
                            to: '.',
                            search: (previous) => ({ ...previous, show: value === 'unread' ? 'unread' : undefined }),
                            replace: true,
                        })
                    }
                    options={[
                        { value: 'all', label: 'All' },
                        { value: 'unread', label: unread > 0 ? `Unread ${unread}` : 'Unread' },
                    ]}
                />
                <button
                    type="button"
                    className={BUTTON}
                    disabled={unread === 0 || !cutoff || markRead.isPending}
                    onClick={() => cutoff && markRead.mutate(cutoff)}
                >
                    Mark all read
                </button>
            </div>

            <div className="-mx-3 mt-2">
                {entries.isPending ? (
                    <p className="px-3 py-8 text-muted">Loading articles</p>
                ) : entries.isError ? (
                    <div className="px-3 py-8">
                        <p role="alert" className="mb-2 text-alert">
                            The articles couldn't load.
                        </p>
                        <button type="button" className={BUTTON} onClick={() => void entries.refetch()}>
                            Try again
                        </button>
                    </div>
                ) : loaded.length === 0 ? (
                    <p className="px-3 py-8 text-muted">{emptyText(library, stream, unreadOnly)}</p>
                ) : (
                    <>
                        {byDay(loaded, (entry) => entry.first_seen_at).map(({ day, items }) => (
                            <section key={day}>
                                <h2 className="px-3 pt-4 pb-1.5 text-[12px] font-medium text-muted">{day}</h2>
                                <ul className="border-t border-rule">
                                    {items.map((entry) => (
                                        <ArticleRow key={entry.id} entry={entry} showFeed={stream.kind !== 'feed'} />
                                    ))}
                                </ul>
                            </section>
                        ))}
                        {entries.hasNextPage && (
                            <div className="px-3 pt-4">
                                <button
                                    type="button"
                                    className={BUTTON}
                                    disabled={entries.isFetchingNextPage}
                                    onClick={() => void entries.fetchNextPage()}
                                >
                                    {entries.isFetchingNextPage ? 'Loading older articles' : 'Show older articles'}
                                </button>
                            </div>
                        )}
                    </>
                )}
            </div>

            {settings && feed && (
                <FeedSettingsDialog
                    feed={feed}
                    folders={folderNames}
                    onClose={() => setSettings(false)}
                    onUnsubscribed={() => openStream(ALL, { replace: true })}
                />
            )}
            {settings && stream.kind === 'folder' && (
                <FolderSettingsDialog
                    name={stream.name}
                    feedCount={folderFeeds.length}
                    onClose={() => setSettings(false)}
                    onRenamed={(name) => openStream({ kind: 'folder', name }, { replace: true })}
                    onRemoved={() => openStream(ALL, { replace: true })}
                />
            )}
        </div>
    );
}

/** The line under a stream's title: a feed's fetch status, or how much of a folder or the library is unread. */
function summary(library: Library, stream: Stream): string {
    switch (stream.kind) {
        case 'all':
            return `${unreadIn(library, stream)} unread across ${plural(library.subscriptions.length, 'feed')}`;
        case 'starred':
            return 'Articles you starred here or in your reader';
        case 'feed': {
            const feed = feedIn(library, stream.feedId);
            return feed ? describeStatus(feed.status) : '';
        }
        case 'folder': {
            const feeds = library.subscriptions.filter((feed) => feed.folder === stream.name).length;
            return `${plural(feeds, 'feed')}, ${unreadIn(library, stream)} unread`;
        }
    }
}

function emptyText(library: Library, stream: Stream, unreadOnly: boolean): string {
    if (library.subscriptions.length === 0)
        return 'You don\'t follow any feeds yet. Choose "Subscribe to a feed" to add one.';
    if (unreadOnly) return 'Everything here is read.';
    if (stream.kind === 'starred') return 'Nothing is starred. Star an article here or in your reader to keep it.';

    return 'Nothing has arrived here yet. New articles appear after the next fetch.';
}

/** Feeds that stopped answering, with the reason and a way to retry. Renders nothing when all is well. */
function FailingFeeds({ library }: { library: Library }) {
    const failing = failingFeeds(library);
    if (failing.length === 0) return null;

    return (
        <section aria-label="Failing feeds" className="mt-5 rounded-lg border border-alert/25 bg-alert-wash px-4 py-3">
            <h2 className="font-semibold text-alert">
                {failing.length === 1 ? '1 feed is failing' : `${failing.length} feeds are failing`}
            </h2>
            <ul className="mt-1">
                {failing.map((feed) => (
                    <FailingFeed
                        key={feed.feed_id}
                        feedId={feed.feed_id}
                        title={feed.title}
                        status={describeStatus(feed.status)}
                    />
                ))}
            </ul>
        </section>
    );
}

function FailingFeed({ feedId, title, status }: { feedId: number; title: string; status: string }) {
    const refresh = useRefreshFeed(feedId);

    return (
        <li className="flex flex-wrap items-center gap-x-3 gap-y-1 py-1">
            <span className="min-w-0 flex-1 basis-56">
                <StreamLink stream={{ kind: 'feed', feedId }} className="font-medium underline">
                    {title}
                </StreamLink>{' '}
                <span className="text-[13px]">{refresh.error ? refresh.error.message : status}</span>
            </span>
            <button
                type="button"
                className={BUTTON}
                aria-label={`Try ${title} again`}
                disabled={refresh.isPending}
                onClick={() => refresh.mutate()}
            >
                {refresh.isPending ? 'Fetching' : 'Try again'}
            </button>
        </li>
    );
}

/** One article: a dot that flips read, the title linking to the original, where it came from and when, and
 * a star. */
function ArticleRow({ entry, showFeed }: { entry: Entry; showFeed: boolean }) {
    const change = useChangeEntryState(entry);
    const title = entry.title || 'Untitled article';

    return (
        <li className="flex items-start gap-1.5 border-b border-rule px-2 py-2.5 hover:bg-wash/60">
            <button
                type="button"
                aria-label={`${entry.is_read ? 'Mark unread' : 'Mark read'}: ${title}`}
                title={entry.is_read ? 'Mark unread' : 'Mark read'}
                onClick={() => change.mutate({ read: !entry.is_read })}
                className="-mt-0.5 grid size-7 shrink-0 place-items-center"
            >
                <span
                    className={`size-2.5 rounded-full border ${entry.is_read ? 'border-muted/45' : 'border-unread bg-unread'}`}
                />
            </button>
            <div className="min-w-0 flex-1">
                {entry.url ? (
                    <a
                        href={entry.url}
                        target="_blank"
                        rel="noreferrer"
                        className={`text-[15px] leading-snug hover:underline ${entry.is_read ? 'text-muted' : 'font-semibold'}`}
                    >
                        {title}
                    </a>
                ) : (
                    <span className={`text-[15px] leading-snug ${entry.is_read ? 'text-muted' : 'font-semibold'}`}>
                        {title}
                    </span>
                )}
                <p className="mt-0.5 flex gap-3 text-[13px] text-muted">
                    {showFeed && <span className="truncate">{entry.feed_title}</span>}
                    <span className="shrink-0">{ago(entry.published_at ?? entry.first_seen_at)}</span>
                </p>
            </div>
            <button
                type="button"
                aria-label={`${entry.is_starred ? 'Remove star' : 'Star'}: ${title}`}
                title={entry.is_starred ? 'Remove star' : 'Star'}
                aria-pressed={entry.is_starred}
                onClick={() => change.mutate({ starred: !entry.is_starred })}
                className={`-mt-0.5 grid size-7 shrink-0 place-items-center ${
                    entry.is_starred ? 'text-ink' : 'text-muted/45 hover:text-ink'
                }`}
            >
                <Star filled={entry.is_starred} />
            </button>
        </li>
    );
}
