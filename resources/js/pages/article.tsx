import { useQuery } from '@tanstack/react-query';
import { Link, useParams } from '@tanstack/react-router';
import { useEffect, useRef } from 'react';

import { ArticleBody } from '../article-body';
import { formatDateTime, httpUrl } from '../links';
import { articleQuery, useEntryState } from '../queries';
import { useShortcuts } from '../shortcuts';

/** An article on a page of its own, for a direct link to `/app/entries/<id>`. */
export function ArticlePage() {
    const { entryId } = useParams({ from: '/reader/entries/$entryId' });

    return (
        <div className="px-4 py-6 sm:px-8">
            <Link to="/" className="link text-sm">
                All articles
            </Link>
            <ArticleView id={entryId} focusOnOpen />
        </div>
    );
}

/** One article: opening it marks it read, `m` toggles read and `s` toggles the star. */
export function ArticleView({ id, focusOnOpen = false }: { id: number; focusOnOpen?: boolean }) {
    const article = useQuery(articleQuery(id));
    const state = useEntryState();
    const heading = useRef<HTMLHeadingElement>(null);
    const markedOnOpen = useRef<number | null>(null);
    const entry = article.data;

    useEffect(() => {
        if (!entry || markedOnOpen.current === entry.id) return;
        markedOnOpen.current = entry.id;
        if (!entry.is_read) state.mutate({ id: entry.id, change: { read: true } });
    }, [entry, state.mutate]);

    useEffect(() => {
        if (focusOnOpen && entry) heading.current?.focus();
    }, [focusOnOpen, entry?.id]);

    useShortcuts({
        m: () => entry && state.mutate({ id: entry.id, change: { read: !entry.is_read } }),
        s: () => entry && state.mutate({ id: entry.id, change: { starred: !entry.is_starred } }),
    });

    if (article.isPending) {
        return (
            <p className="mx-auto max-w-[38rem] py-16 text-muted" aria-live="polite">
                Loading the article…
            </p>
        );
    }
    if (article.isError) {
        return (
            <div role="alert" className="mx-auto max-w-[38rem] py-16">
                <p>This article couldn't load: {article.error.message}</p>
                <button type="button" className="button-quiet mt-4" onClick={() => void article.refetch()}>
                    Try again
                </button>
            </div>
        );
    }

    const original = httpUrl(article.data.url);
    const site = httpUrl(article.data.site_url);
    const { title, feed_title, author, published_at, first_seen_at, is_read, is_starred, content_html } = article.data;

    return (
        <article aria-labelledby={`article-${id}`} className="mx-auto max-w-[38rem] py-8">
            <header>
                <p className="font-serif text-base italic text-muted">
                    {site ? (
                        <a href={site} target="_blank" rel="noopener noreferrer" className="hover:underline">
                            {feed_title}
                        </a>
                    ) : (
                        feed_title
                    )}
                </p>
                <h2
                    id={`article-${id}`}
                    ref={heading}
                    tabIndex={-1}
                    className="mt-2 font-serif text-3xl leading-tight text-ink focus:outline-none sm:text-4xl"
                >
                    {original ? (
                        <a href={original} target="_blank" rel="noopener noreferrer" className="hover:underline">
                            {title || 'Untitled article'}
                        </a>
                    ) : (
                        title || 'Untitled article'
                    )}
                </h2>
                <p className="mt-3 text-sm text-muted">
                    {author && <span>{author}, </span>}
                    <time dateTime={published_at ?? first_seen_at}>
                        {formatDateTime(published_at ?? first_seen_at)}
                    </time>
                </p>
                <div className="mt-5 h-0.5 w-12 bg-accent" />
                <div role="toolbar" aria-label="Article" className="mt-5 flex flex-wrap gap-2">
                    <button
                        type="button"
                        className="button-quiet"
                        aria-keyshortcuts="m"
                        onClick={() => state.mutate({ id, change: { read: !is_read } })}
                    >
                        {is_read ? 'Mark unread' : 'Mark read'}
                    </button>
                    <button
                        type="button"
                        className="button-quiet"
                        aria-pressed={is_starred}
                        aria-keyshortcuts="s"
                        onClick={() => state.mutate({ id, change: { starred: !is_starred } })}
                    >
                        <span aria-hidden="true" className={is_starred ? 'text-star' : 'text-muted'}>
                            ★
                        </span>{' '}
                        {is_starred ? 'Starred' : 'Star'}
                    </button>
                    {original && (
                        <a href={original} target="_blank" rel="noopener noreferrer" className="button-quiet">
                            Open the original
                        </a>
                    )}
                </div>
                {state.isError && (
                    <p role="alert" className="mt-3 text-sm text-danger">
                        That change didn't save: {state.error.message}
                    </p>
                )}
            </header>
            <div className="mt-8">
                <ArticleBody html={content_html} originalUrl={original} />
            </div>
        </article>
    );
}
