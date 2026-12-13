import { type InfiniteData, useInfiniteQuery, type UseInfiniteQueryResult } from '@tanstack/react-query';
import { getRouteApi, Link, useNavigate } from '@tanstack/react-router';
import { useEffect, useState } from 'react';

import { entryLink, errorMessage, type Subscription } from '../api';
import { FeedSettingsDialog, FolderSettingsDialog } from '../dialogs';
import type { AskedPage, ShownEntry } from '../entry-changes';
import { ago, byDay, describeStatus } from '../format';
import { isFailing, type Library, streamView, type StreamView } from '../library';
import { focusArticles, StreamLink, useOpenStream } from '../links';
import { Star } from '../marks';
import {
    entriesQuery,
    useArticleChanging,
    useChangeEntryState,
    useLoadedLibrary,
    useMarkStreamRead,
    useRefreshFeed,
    useShownEntries,
    useStreamChanging,
} from '../queries';
import { ALL, type Stream, streamKey } from '../stream';
import { Button, BUTTON, PageMessage, Segmented } from '../ui';

const reader = getRouteApi('/reader');
const MISSING = "This isn't in your library";

export function StreamPage({ stream }: { stream: Stream }) {
    const library = useLoadedLibrary();
    const view = streamView(library, stream);
    const title = view?.title ?? MISSING;

    useEffect(() => {
        document.title = `${title} - offprint`;
    }, [title]);

    if (!view) {
        return (
            <PageMessage
                title={MISSING}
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
    const articleChanging = useArticleChanging();
    const [settingsOpen, setSettingsOpen] = useState(false);

    const articles = useShownEntries(entries.data?.pages);
    const unread = view.unread ?? articles.filter(({ shown }) => !shown.is_read).length;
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
                <Button className={BUTTON} unavailable={!canMarkRead} onClick={() => cutoff && markRead.mutate(cutoff)}>
                    Mark all read
                </Button>
            </div>

            <ArticleList
                entries={entries}
                articles={articles}
                empty={unreadOnly ? 'Everything here is read.' : view.empty}
                namesFeeds={view.namesFeeds}
            />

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

/** A stream's articles by day, or what stands in for them: loading, a failure, or nothing to list. */
function ArticleList({
    entries,
    articles,
    empty,
    namesFeeds,
}: {
    entries: UseInfiniteQueryResult<InfiniteData<AskedPage>>;
    articles: ShownEntry[];
    /** What to say when the stream lists nothing. */
    empty: string;
    namesFeeds: boolean;
}) {
    return (
        <>
            {entries.isRefetchError && (
                <p role="alert" className="mt-3 flex flex-wrap items-center gap-x-3 gap-y-1 text-alert">
                    <span className="min-w-0 flex-1 basis-56">
                        This list may be out of date. {errorMessage(entries.error)}
                    </span>
                    <Button
                        className={BUTTON}
                        unavailable={entries.isRefetching}
                        // When it works this notice goes, and the keyboard with it.
                        onClick={() => void entries.refetch().then(({ isSuccess }) => isSuccess && focusArticles())}
                    >
                        Read it again
                    </Button>
                </p>
            )}

            <div className="-mx-3 mt-2">
                {entries.data === undefined ? (
                    entries.isError ? (
                        <div className="px-3 py-8">
                            <p role="alert" className="mb-2 text-alert">
                                The articles couldn't load. {errorMessage(entries.error)}
                            </p>
                            <button
                                type="button"
                                className={BUTTON}
                                onClick={() => {
                                    void entries.refetch();
                                    focusArticles();
                                }}
                            >
                                Try again
                            </button>
                        </div>
                    ) : (
                        <p className="px-3 py-8 text-muted">Loading articles</p>
                    )
                ) : articles.length === 0 ? (
                    <p className="px-3 py-8 text-muted">{empty}</p>
                ) : (
                    <>
                        {byDay(articles, ({ shown }) => shown.first_seen_at).map(({ day, items }) => (
                            <section key={day}>
                                <h2 className="px-3 pt-4 pb-1.5 text-[12px] font-medium text-muted">{day}</h2>
                                <ul className="border-t border-rule">
                                    {items.map((article) => (
                                        <ArticleRow key={article.shown.id} {...article} namesFeed={namesFeeds} />
                                    ))}
                                </ul>
                            </section>
                        ))}
                        {entries.hasNextPage && (
                            <div className="flex flex-wrap items-center gap-3 px-3 pt-4">
                                <Button
                                    className={BUTTON}
                                    unavailable={entries.isFetchingNextPage}
                                    // When the last articles arrive this button goes, and the keyboard with it.
                                    onClick={() =>
                                        void entries.fetchNextPage().then(({ hasNextPage }) => {
                                            if (!hasNextPage) focusArticles();
                                        })
                                    }
                                >
                                    {entries.isFetchingNextPage ? 'Loading older articles' : 'Show older articles'}
                                </Button>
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
        </>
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

    return (
        <li className="flex flex-wrap items-center gap-x-3 gap-y-1 py-1">
            <span className="min-w-0 flex-1 basis-56">
                <StreamLink
                    stream={{ kind: 'feed', feedId: feed.feed_id }}
                    className="font-medium wrap-anywhere underline"
                >
                    {feed.title}
                </StreamLink>{' '}
                <span role="status" className="text-[13px]">
                    {refresh.error ? errorMessage(refresh.error) : describeStatus(feed.status)}
                </span>
            </span>
            <Button
                className={BUTTON}
                aria-label={`Try ${feed.title} again`}
                unavailable={refresh.isPending}
                // A feed that is fetched leaves this list, and its button with it.
                onClick={() =>
                    void refresh.mutateAsync().then(
                        (row) => !isFailing(row) && focusArticles(),
                        () => {},
                    )
                }
            >
                {refresh.isPending ? 'Fetching' : 'Try again'}
            </Button>
        </li>
    );
}

/** One article, as `useShownEntries` gives it. */
function ArticleRow({ namesFeed, ...article }: ShownEntry & { namesFeed: boolean }) {
    const { shown } = article;
    const change = useChangeEntryState(article);
    const streamChanging = useStreamChanging();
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
                onClick={() => change({ read: !shown.is_read })}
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
                onClick={() => change({ starred: !shown.is_starred })}
                className={`-mt-0.5 grid size-7 shrink-0 place-items-center ${
                    shown.is_starred ? 'text-ink' : 'text-muted/45 hover:text-ink'
                }`}
            >
                <Star filled={shown.is_starred} />
            </button>
        </li>
    );
}
