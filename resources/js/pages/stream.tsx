import { useInfiniteQuery } from '@tanstack/react-query';
import { getRouteApi, Link, useNavigate } from '@tanstack/react-router';
import { useEffect, useState } from 'react';

import { type Entry, entryLink, errorMessage, type Subscription } from '../api';
import { FeedSettingsDialog, FolderSettingsDialog } from '../dialogs';
import { ago, byDay, describeStatus } from '../format';
import { type Library, streamView, type StreamView } from '../library';
import { StreamLink, useOpenStream } from '../links';
import { Star } from '../marks';
import {
    entriesQuery,
    useChangeEntryState,
    useChangeInFlight,
    useLibrary,
    useMarkStreamRead,
    useRefreshFeed,
    useShownEntry,
} from '../queries';
import { ALL, type Stream, streamKey } from '../stream';
import { BUTTON, PageMessage, Segmented } from '../ui';

const reader = getRouteApi('/reader');

export function StreamPage({ stream }: { stream: Stream }) {
    const { library } = useLibrary();
    const view = library && streamView(library, stream);
    const title = view === null ? "This isn't in your library" : view?.title;

    useEffect(() => {
        if (title) document.title = `${title} - offprint`;
    }, [title]);

    if (!library) return null;
    if (!view) {
        return (
            <PageMessage
                title="This isn't in your library"
                action={
                    <Link to="/" search className={BUTTON}>
                        Go to all articles
                    </Link>
                }
            >
                The feed or folder may have been removed here or in your reader.
            </PageMessage>
        );
    }

    return <Articles key={streamKey(stream)} library={library} stream={stream} view={view} />;
}

function Articles({ library, stream, view }: { library: Library; stream: Stream; view: StreamView }) {
    const { show } = reader.useSearch();
    const navigate = useNavigate();
    const openStream = useOpenStream();
    const unreadOnly = show === 'unread';
    const entries = useInfiniteQuery(entriesQuery(stream, unreadOnly));
    const markRead = useMarkStreamRead(stream);
    const articleChanging = useChangeInFlight('article');
    const [settingsOpen, setSettingsOpen] = useState(false);

    const loaded = entries.data?.pages.flatMap((page) => page.entries) ?? [];
    const unread = view.unread ?? loaded.filter((entry) => !entry.is_read).length;
    const cutoff = entries.data?.pages[0]?.as_of;
    const canMarkRead = cutoff !== undefined && unread > 0 && !markRead.isPending && !articleChanging;
    const folderNames = library.folders.map((folder) => folder.name);

    return (
        <div className="mx-auto max-w-[46rem] px-5 pt-8 pb-24">
            <div className="flex flex-wrap items-start gap-x-2 gap-y-3">
                <div className="min-w-0 flex-1 basis-64">
                    <h1 className="text-[24px] leading-tight font-semibold tracking-[-0.015em] wrap-anywhere">
                        {view.title}
                    </h1>
                    <p className={`mt-1 ${view.problem ? 'text-alert' : 'text-muted'}`}>{view.summary}</p>
                </div>
                {view.settings && (
                    <button type="button" className={BUTTON} onClick={() => setSettingsOpen(true)}>
                        {view.settings.kind === 'feed' ? 'Feed settings' : 'Folder settings'}
                    </button>
                )}
            </div>

            {view.failing.length > 0 && <FailingFeeds feeds={view.failing} />}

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
                {/* Not `disabled`: the button would drop the keyboard's focus the moment its own click cleared
                    the unread count. */}
                <button
                    type="button"
                    className={BUTTON}
                    aria-disabled={!canMarkRead}
                    onClick={() => canMarkRead && markRead.mutate(cutoff)}
                >
                    Mark all read
                </button>
            </div>

            <div className="-mx-3 mt-2">
                {entries.data === undefined ? (
                    entries.isError ? (
                        <div className="px-3 py-8">
                            <p role="alert" className="mb-2 text-alert">
                                The articles couldn't load. {errorMessage(entries.error)}
                            </p>
                            <button type="button" className={BUTTON} onClick={() => void entries.refetch()}>
                                Try again
                            </button>
                        </div>
                    ) : (
                        <p className="px-3 py-8 text-muted">Loading articles</p>
                    )
                ) : loaded.length === 0 ? (
                    <p className="px-3 py-8 text-muted">{unreadOnly ? 'Everything here is read.' : view.empty}</p>
                ) : (
                    <>
                        {byDay(loaded, (entry) => entry.first_seen_at).map(({ day, items }) => (
                            <section key={day}>
                                <h2 className="px-3 pt-4 pb-1.5 text-[12px] font-medium text-muted">{day}</h2>
                                <ul className="border-t border-rule">
                                    {items.map((entry) => (
                                        <ArticleRow key={entry.id} entry={entry} namesFeed={view.namesFeeds} />
                                    ))}
                                </ul>
                            </section>
                        ))}
                        {(entries.hasNextPage || entries.isFetchNextPageError) && (
                            <div className="flex flex-wrap items-center gap-3 px-3 pt-4">
                                <button
                                    type="button"
                                    className={BUTTON}
                                    disabled={entries.isFetchingNextPage}
                                    onClick={() => void entries.fetchNextPage()}
                                >
                                    {entries.isFetchingNextPage ? 'Loading older articles' : 'Show older articles'}
                                </button>
                                {entries.isFetchNextPageError && (
                                    <span role="alert" className="text-alert">
                                        The older articles couldn't load. {errorMessage(entries.error)}
                                    </span>
                                )}
                            </div>
                        )}
                    </>
                )}
            </div>

            {settingsOpen && view.settings?.kind === 'feed' && (
                <FeedSettingsDialog
                    feed={view.settings.feed}
                    folders={folderNames}
                    onClose={() => setSettingsOpen(false)}
                    onUnsubscribed={() => openStream(ALL, { replace: true })}
                />
            )}
            {settingsOpen && view.settings?.kind === 'folder' && (
                <FolderSettingsDialog
                    name={view.settings.name}
                    feedCount={view.settings.feedCount}
                    onClose={() => setSettingsOpen(false)}
                    onRenamed={(name) => openStream({ kind: 'folder', name }, { replace: true })}
                    onRemoved={() => openStream(ALL, { replace: true })}
                />
            )}
        </div>
    );
}

function FailingFeeds({ feeds }: { feeds: Subscription[] }) {
    return (
        <section aria-label="Failing feeds" className="mt-5 rounded-lg border border-alert/25 bg-alert-wash px-4 py-3">
            <h2 className="font-semibold text-alert">
                {feeds.length === 1 ? '1 feed is failing' : `${feeds.length} feeds are failing`}
            </h2>
            <ul className="mt-1">
                {feeds.map((feed) => (
                    <FailingFeed key={feed.feed_id} feed={feed} />
                ))}
            </ul>
        </section>
    );
}

function FailingFeed({ feed }: { feed: Subscription }) {
    const refresh = useRefreshFeed(feed.feed_id);
    const name = feed.title || feed.url;

    return (
        <li className="flex flex-wrap items-center gap-x-3 gap-y-1 py-1">
            <span className="min-w-0 flex-1 basis-56">
                <StreamLink
                    stream={{ kind: 'feed', feedId: feed.feed_id }}
                    className="font-medium wrap-anywhere underline"
                >
                    {name}
                </StreamLink>{' '}
                <span role="status" className="text-[13px]">
                    {refresh.error ? errorMessage(refresh.error) : describeStatus(feed.status)}
                </span>
            </span>
            <button
                type="button"
                className={BUTTON}
                aria-label={`Try ${name} again`}
                disabled={refresh.isPending}
                onClick={() => refresh.mutate()}
            >
                {refresh.isPending ? 'Fetching' : 'Try again'}
            </button>
        </li>
    );
}

function ArticleRow({ entry, namesFeed }: { entry: Entry; namesFeed: boolean }) {
    const shown = useShownEntry(entry);
    const change = useChangeEntryState(shown);
    const streamChanging = useChangeInFlight('stream');
    const title = shown.title || 'Untitled article';
    const link = entryLink(shown);
    const weight = shown.is_read ? 'text-muted' : 'font-semibold';

    return (
        <li className="flex items-start gap-1.5 border-b border-rule px-2 py-2.5 hover:bg-wash/60">
            <button
                type="button"
                aria-label={`${shown.is_read ? 'Mark unread' : 'Mark read'}: ${title}`}
                title={shown.is_read ? 'Mark unread' : 'Mark read'}
                disabled={streamChanging}
                onClick={() => change.mutate({ read: !shown.is_read })}
                className="-mt-0.5 grid size-7 shrink-0 place-items-center"
            >
                <span
                    className={`size-2.5 rounded-full border ${shown.is_read ? 'border-muted/45' : 'border-unread bg-unread'}`}
                />
            </button>
            <div className="min-w-0 flex-1 text-[15px] leading-snug wrap-anywhere">
                {link ? (
                    <a href={link} target="_blank" rel="noreferrer" className={`hover:underline ${weight}`}>
                        {title}
                    </a>
                ) : (
                    <span className={weight}>{title}</span>
                )}
                <p className="mt-0.5 flex gap-3 text-[13px] text-muted">
                    {namesFeed && <span className="truncate">{shown.feed_title}</span>}
                    <span className="shrink-0">{ago(shown.published_at ?? shown.first_seen_at)}</span>
                </p>
            </div>
            <button
                type="button"
                aria-label={`Star: ${title}`}
                title={shown.is_starred ? 'Remove star' : 'Star'}
                aria-pressed={shown.is_starred}
                disabled={streamChanging}
                onClick={() => change.mutate({ starred: !shown.is_starred })}
                className={`-mt-0.5 grid size-7 shrink-0 place-items-center ${
                    shown.is_starred ? 'text-ink' : 'text-muted/45 hover:text-ink'
                }`}
            >
                <Star filled={shown.is_starred} />
            </button>
        </li>
    );
}
