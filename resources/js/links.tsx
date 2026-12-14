import { Link, linkOptions, useNavigate } from '@tanstack/react-router';
import { type ReactNode, type RefObject, useLayoutEffect, useRef } from 'react';

import type { Stream } from './stream';

/** The id of the region that holds a page's articles. */
export const ARTICLES_ID = 'articles';

/** Put the keyboard and a screen reader where the page's content is: after moving to another page, or when
 * the control that was pressed is about to go. */
export function focusArticles() {
    document.getElementById(ARTICLES_ID)?.focus();
}

/** For a part of the page that can go while it holds the keyboard: a failure with its retry once the retry
 * works, a button that has done its work, a notice the page takes back by itself. Give the returned ref to the
 * part's outermost element. When the part goes, the keyboard moves to the articles and not to nowhere. */
export function useKeyboardHandOff<Element extends HTMLElement>(): RefObject<Element | null> {
    const part = useRef<Element>(null);
    // A layout effect is undone while the part is still in the page, so it can still be asked what it holds.
    useLayoutEffect(() => {
        const element = part.current;

        return () => {
            if (element?.contains(document.activeElement)) focusArticles();
        };
    }, []);

    return part;
}

/** Where a stream's page lives. The router reads the same addresses back into streams. */
function streamTarget(stream: Stream) {
    switch (stream.kind) {
        case 'all':
            return linkOptions({ to: '/' });
        case 'starred':
            return linkOptions({ to: '/starred' });
        case 'feed':
            return linkOptions({ to: '/feeds/$feedId', params: { feedId: String(stream.feedId) } });
        case 'folder':
            return linkOptions({ to: '/folders/$name', params: { name: stream.name } });
    }
}

/** A link to a stream's page that keeps the "unread only" choice. It marks itself while its page is open. */
export function StreamLink({
    stream,
    className,
    onClick,
    label,
    children,
}: {
    stream: Stream;
    className?: string;
    onClick?: () => void;
    /** What the link is called when its content alone doesn't say, as a count beside a name doesn't. */
    label?: string;
    children: ReactNode;
}) {
    return (
        <Link
            {...streamTarget(stream)}
            search
            activeOptions={{ exact: true, includeSearch: false }}
            className={className}
            onClick={onClick}
            aria-label={label}
        >
            {children}
        </Link>
    );
}

/** Go to a stream's page from code, after a change that made or moved it, or removed the page the account
 * was on. `replace` swaps the current history entry. The keyboard moves to the articles once the page and any
 * dialog closing behind the change have settled. */
export function useOpenStream(): (stream: Stream, options?: { replace?: boolean }) => void {
    const navigate = useNavigate();

    return (stream, options) =>
        void navigate({ ...streamTarget(stream), search: true, replace: options?.replace }).then(() =>
            requestAnimationFrame(focusArticles),
        );
}
