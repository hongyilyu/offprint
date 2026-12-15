import { Link } from '@inertiajs/react';
import { type ComponentProps, type RefObject, useLayoutEffect, useRef } from 'react';

import { type Show, type Stream, streamHref } from './stream';

/** The id of the region that holds a page's articles. */
export const ARTICLES_ID = 'articles';

/** Put the keyboard and a screen reader where the page's content is: after following a link in the sidebar,
 * or when the control that was pressed is about to go. */
export function focusArticles() {
    document.getElementById(ARTICLES_ID)?.focus();
}

/** For a part of the page that can go while it holds the keyboard, as the older-articles button does once
 * the last page is in. Give the returned ref to the part's outermost element. When the part goes, the
 * keyboard moves to the articles and not to nowhere. */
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

/** A link to a stream's page that keeps the "unread only" choice. */
export function StreamLink({
    stream,
    show,
    ...props
}: { stream: Stream; show: Show } & Omit<ComponentProps<typeof Link>, 'href'>) {
    return <Link href={streamHref(stream, show)} {...props} />;
}
