import { InfiniteScroll, router } from '@inertiajs/react';
import { useState } from 'react';

import { useKeyboardHandOff } from './focus';
import { ago, byDay, entryLink } from './format';
import type { StreamView } from './library';
import { Star } from './marks';
import { type Show, type Stream, streamHref, streamToMark } from './stream';
import type { Entry } from './types';
import { Button, BUTTON, Segmented } from './ui';

export function Articles({
    stream,
    show,
    articles,
    as_of,
    view,
}: {
    stream: Stream;
    show: Show;
    articles: Entry[];
    as_of: string;
    view: StreamView;
}) {
    const unread = view.unread ?? articles.filter((article) => !article.is_read).length;
    const [marking, setMarking] = useState(false);

    const markAllRead = () =>
        router.post(
            '/app/stream-reads',
            { ...streamToMark(stream), cutoff: as_of },
            {
                only: ['articles', 'as_of', 'library'],
                reset: ['articles'],
                preserveScroll: true,
                onStart: () => setMarking(true),
                onFinish: () => setMarking(false),
            },
        );

    return (
        <>
            <div className="mt-6 flex flex-wrap items-center justify-between gap-2">
                <Segmented
                    label="Show"
                    value={show}
                    onChange={(value) =>
                        router.visit(streamHref(stream, value), { replace: true, preserveState: true })
                    }
                    options={[
                        { value: 'all', label: 'All' },
                        { value: 'unread', label: unread > 0 ? `Unread ${unread}` : 'Unread' },
                    ]}
                />
                <Button className={BUTTON} unavailable={unread === 0 || marking} onClick={markAllRead}>
                    Mark all read
                </Button>
            </div>

            <div className="-mx-3 mt-2">
                {articles.length === 0 ? (
                    <p className="px-3 py-8 text-muted">
                        {show === 'unread' ? 'Everything here is read.' : view.empty}
                    </p>
                ) : (
                    <InfiniteScroll
                        // Some visits bring a new first page while the page keeps its state: the All/Unread
                        // control, which keeps focus that way, and a dialog's refused write. `as_of` changes
                        // with every new first page, so this key makes the list start again from it.
                        key={as_of}
                        data="articles"
                        manual
                        preserveUrl
                        // A refused write leaves its errors on the page. A request that kept them would count
                        // as failed, and the list would ask for the same page again.
                        params={{ preserveErrors: false }}
                        next={({ loading, fetch, hasMore }) =>
                            hasMore && <OlderArticles loading={loading} onClick={fetch} />
                        }
                    >
                        {byDay(articles, (article) => article.first_seen_at).map(({ day, items }) => (
                            <section key={day}>
                                <h2 className="px-3 pt-4 pb-1.5 text-[12px] font-medium text-muted">{day}</h2>
                                <ul className="border-t border-rule">
                                    {items.map((article) => (
                                        <ArticleRow key={article.id} article={article} namesFeed={view.namesFeeds} />
                                    ))}
                                </ul>
                            </section>
                        ))}
                    </InfiniteScroll>
                )}
            </div>
        </>
    );
}

function OlderArticles({ loading, onClick }: { loading: boolean; onClick: () => void }) {
    const more = useKeyboardHandOff<HTMLDivElement>();

    return (
        <div ref={more} className="px-3 pt-4">
            <Button className={BUTTON} unavailable={loading} onClick={onClick}>
                {loading ? 'Loading older articles' : 'Show older articles'}
            </Button>
        </div>
    );
}

// Only the library is read again: a reload naming `articles` would put any article newer than the rows on
// screen below the oldest of them.
function changeEntryState(article: Entry, change: { read?: boolean; starred?: boolean }) {
    router
        .optimistic<{ articles: { data: Entry[] } }>(({ articles }) => ({
            articles: {
                ...articles,
                data: articles.data.map((row) =>
                    row.id === article.id
                        ? { ...row, is_read: change.read ?? row.is_read, is_starred: change.starred ?? row.is_starred }
                        : row,
                ),
            },
        }))
        .patch(`/app/entries/${article.id}/state`, change, {
            only: ['library'],
            preserveScroll: true,
        });
}

function ArticleRow({ article, namesFeed }: { article: Entry; namesFeed: boolean }) {
    const title = article.title || 'Untitled article';
    const link = entryLink(article);
    const weight = article.is_read ? 'text-muted' : 'font-semibold';
    const readLabel = article.is_read ? 'Mark unread' : 'Mark read';

    return (
        <li className="flex items-start gap-1.5 border-b border-rule px-2 py-2.5 hover:bg-wash/60">
            <button
                type="button"
                aria-label={`${readLabel}: ${title}`}
                title={readLabel}
                onClick={() => changeEntryState(article, { read: !article.is_read })}
                className="-mt-0.5 grid size-7 shrink-0 place-items-center"
            >
                <span
                    className={`size-2.5 rounded-full border ${article.is_read ? 'border-muted/45' : 'border-unread bg-unread'}`}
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
                    {namesFeed && <span className="truncate">{article.feed_title}</span>}
                    <span className="shrink-0">{ago(article.published_at ?? article.first_seen_at)}</span>
                </p>
            </div>
            <button
                type="button"
                aria-label={`Star: ${title}`}
                title={article.is_starred ? 'Remove star' : 'Star'}
                aria-pressed={article.is_starred}
                onClick={() => changeEntryState(article, { starred: !article.is_starred })}
                className={`-mt-0.5 grid size-7 shrink-0 place-items-center ${
                    article.is_starred ? 'text-ink' : 'text-muted/45 hover:text-ink'
                }`}
            >
                <Star filled={article.is_starred} />
            </button>
        </li>
    );
}
