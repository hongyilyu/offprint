import { Link } from '@inertiajs/react';
import { useState } from 'react';

import { Articles } from '../articles';
import { FeedSettingsDialog, FolderSettingsDialog, useFetchNow } from '../dialogs';
import { useKeyboardHandOff } from '../focus';
import { describeStatus } from '../format';
import { type Library, streamView } from '../library';
import { ReaderLayout } from '../reader-layout';
import { type Show, type Stream, streamHref } from '../stream';
import type { Entry, Subscription } from '../types';
import { Button, BUTTON, NotFound } from '../ui';

export default function StreamPage({
    stream,
    show,
    articles,
    as_of,
    library,
}: {
    stream: Stream;
    show: Show;
    articles: { data: Entry[] };
    as_of: string;
    library: Library;
}) {
    const [settingsOpen, setSettingsOpen] = useState(false);
    const view = streamView(library, stream);
    if (!view) return <NotFound />;

    const folders = library.folders.map((folder) => folder.name);
    const closeSettings = () => setSettingsOpen(false);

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

            {view.failing.length > 0 && <FailingFeeds feeds={view.failing} show={show} />}

            <Articles stream={stream} show={show} articles={articles.data} as_of={as_of} view={view} />

            {settingsOpen && view.settings?.kind === 'feed' && (
                <FeedSettingsDialog feed={view.settings.feed} folders={folders} onClose={closeSettings} />
            )}
            {settingsOpen && view.settings?.kind === 'folder' && (
                <FolderSettingsDialog
                    name={view.settings.name}
                    feedCount={view.settings.feedCount}
                    onClose={closeSettings}
                />
            )}
        </div>
    );
}

StreamPage.layout = ReaderLayout;

function FailingFeeds({ feeds, show }: { feeds: Subscription[]; show: Show }) {
    return (
        <section aria-label="Failing feeds" className="mt-5 rounded-lg border border-alert/25 bg-alert-wash px-4 py-3">
            <h2 className="font-semibold text-alert">
                {feeds.length === 1 ? '1 feed is failing' : `${feeds.length} feeds are failing`}
            </h2>
            <ul className="mt-1">
                {feeds.map((feed) => (
                    <FailingFeed key={feed.feed_id} feed={feed} show={show} />
                ))}
            </ul>
        </section>
    );
}

function FailingFeed({ feed, show }: { feed: Subscription; show: Show }) {
    const fetchNow = useFetchNow(feed.feed_id);
    // A feed that is fetched leaves this list, and its button with it.
    const row = useKeyboardHandOff<HTMLLIElement>();

    return (
        <li ref={row} className="flex flex-wrap items-center gap-x-3 gap-y-1 py-1">
            <span className="min-w-0 flex-1 basis-56">
                <Link
                    href={streamHref({ kind: 'feed', feed_id: feed.feed_id }, show)}
                    className="font-medium wrap-anywhere underline"
                >
                    {feed.title}
                </Link>{' '}
                <span role="status" className="text-[13px]">
                    {fetchNow.refused ?? describeStatus(feed.status)}
                </span>
            </span>
            <Button
                className={BUTTON}
                aria-label={`Try ${feed.title} again`}
                unavailable={fetchNow.fetching}
                onClick={fetchNow.fetch}
            >
                {fetchNow.fetching ? 'Fetching' : 'Try again'}
            </Button>
        </li>
    );
}
