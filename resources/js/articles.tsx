import { InfiniteScroll, router } from '@inertiajs/react';

import { ago, byDay, entryLink } from './format';
import type { StreamView } from './library';
import { useKeyboardHandOff } from './focus';
import { Star } from './marks';
import { type Show, type Stream, streamHref } from './stream';
import type { Entry } from './types';
import { Button, BUTTON, Segmented } from './ui';

export function Articles({
    stream,
    show,
    articles,
    view,
}: {
    stream: Stream;
    show: Show;
    articles: Entry[];
    view: StreamView;
}) {
    const unread = view.unread ?? articles.filter((article) => !article.is_read).length;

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
            </div>

            <div className="-mx-3 mt-2">
                {articles.length === 0 ? (
                    <p className="px-3 py-8 text-muted">
                        {show === 'unread' ? 'Everything here is read.' : view.empty}
                    </p>
                ) : (
                    <InfiniteScroll
                        // The All/Unread visit keeps component state so focus stays on its control. The key
                        // makes the list start again.
                        key={show}
                        data="articles"
                        manual
                        preserveUrl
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

function ArticleRow({ article, namesFeed }: { article: Entry; namesFeed: boolean }) {
    const title = article.title || 'Untitled article';
    const link = entryLink(article);
    const weight = article.is_read ? 'text-muted' : 'font-semibold';

    return (
        <li className="flex items-start gap-1.5 border-b border-rule px-2 py-2.5 hover:bg-wash/60">
            <span
                title={article.is_read ? 'Read' : 'Unread'}
                className="-mt-0.5 grid size-7 shrink-0 place-items-center"
            >
                <span
                    className={`size-2.5 rounded-full border ${article.is_read ? 'border-muted/45' : 'border-unread bg-unread'}`}
                />
                <span className="sr-only">{article.is_read ? 'Read' : 'Unread'}</span>
            </span>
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
            <span
                title={article.is_starred ? 'Starred' : 'Not starred'}
                className={`-mt-0.5 grid size-7 shrink-0 place-items-center ${
                    article.is_starred ? 'text-ink' : 'text-muted/45'
                }`}
            >
                <Star filled={article.is_starred} />
                {article.is_starred && <span className="sr-only">Starred</span>}
            </span>
        </li>
    );
}
