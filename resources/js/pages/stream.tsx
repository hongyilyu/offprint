import { Articles } from '../articles';
import { describeStatus } from '../format';
import { type Library, streamView } from '../library';
import { StreamLink } from '../links';
import { ReaderLayout } from '../reader-layout';
import type { Show, Stream } from '../stream';
import type { Entry, Subscription } from '../types';
import { NotFound } from '../ui';

export default function StreamPage({
    stream,
    show,
    articles,
    library,
}: {
    stream: Stream;
    show: Show;
    articles: { data: Entry[] };
    library: Library;
}) {
    const view = streamView(library, stream);
    if (!view) return <NotFound />;

    return (
        <div className="mx-auto max-w-[46rem] px-5 pt-8 pb-24">
            <div className="flex flex-wrap items-start gap-x-2 gap-y-3">
                <div className="min-w-0 flex-1 basis-64">
                    <h1 className="text-[24px] leading-tight font-semibold tracking-[-0.015em] wrap-anywhere">
                        {view.title}
                    </h1>
                    <p className={`mt-1 ${view.problem ? 'text-alert' : 'text-muted'}`}>{view.summary}</p>
                </div>
            </div>

            {view.failing.length > 0 && <FailingFeeds feeds={view.failing} show={show} />}

            <Articles stream={stream} show={show} articles={articles.data} view={view} />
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
                    <li key={feed.feed_id} className="py-1">
                        <StreamLink
                            stream={{ kind: 'feed', feed_id: feed.feed_id }}
                            show={show}
                            className="font-medium wrap-anywhere underline"
                        >
                            {feed.title}
                        </StreamLink>{' '}
                        <span className="text-[13px]">{describeStatus(feed.status)}</span>
                    </li>
                ))}
            </ul>
        </section>
    );
}
