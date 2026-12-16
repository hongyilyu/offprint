import { useState } from 'react';

import { Articles } from '../articles';
import { FeedSettingsDialog, FolderSettingsDialog } from '../dialogs';
import { fetchingLine, type Library, streamView } from '../library';
import { ReaderLayout } from '../reader-layout';
import { RefreshButton, useRefresh } from '../refresh';
import type { Show, Stream } from '../stream';
import type { Entry } from '../types';
import { BUTTON, NotFound } from '../ui';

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
    const { running } = useRefresh();
    const view = streamView(library, stream);
    if (!view) return <NotFound />;

    const fetching = fetchingLine(library, running, stream);
    const folders = library.folders.map((folder) => folder.name);
    const closeSettings = () => setSettingsOpen(false);

    return (
        <div className="mx-auto max-w-[46rem] px-5 pt-8 pb-24">
            <div className="flex flex-wrap items-start gap-x-2 gap-y-3">
                <div className="min-w-0 flex-1 basis-64">
                    <h1 className="text-[24px] leading-tight font-semibold tracking-[-0.015em] wrap-anywhere">
                        {view.title}
                    </h1>
                    <p className={`mt-1 ${!fetching && view.problem ? 'text-alert' : 'text-muted'}`}>
                        {fetching ?? view.summary}
                    </p>
                </div>
                <div className="flex flex-wrap items-center gap-2">
                    {(stream.kind === 'feed' || stream.kind === 'folder') && <RefreshButton target={stream} />}
                    {view.settings && (
                        <button type="button" className={BUTTON} onClick={() => setSettingsOpen(true)}>
                            {view.settings.kind === 'feed' ? 'Feed settings' : 'Folder settings'}
                        </button>
                    )}
                </div>
            </div>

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
