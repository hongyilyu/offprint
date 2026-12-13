import DOMPurify from 'dompurify';
import { useLayoutEffect, useRef, useState } from 'react';

import { bodyLinkUrl } from './links';

/** An article's HTML, sanitized again here at the sink although the server sanitized it when it stored it.
 * Only web and mail links keep their address, and they open in a new tab without access to this page. If
 * sanitizing fails, nothing of the HTML is shown. */
export function ArticleBody({ html, originalUrl }: { html: string; originalUrl: string | null }) {
    const container = useRef<HTMLDivElement>(null);
    const [failed, setFailed] = useState(false);

    useLayoutEffect(() => {
        const element = container.current;
        if (!element) return;

        try {
            element.replaceChildren(sanitizedBody(html));
            setFailed(false);
        } catch {
            element.replaceChildren();
            setFailed(true);
        }
    }, [html]);

    return (
        <>
            <div ref={container} className="article-body" hidden={failed} />
            {failed && (
                <p role="alert" className="text-muted">
                    This article can't be shown safely here.{' '}
                    {originalUrl && (
                        <a href={originalUrl} target="_blank" rel="noopener noreferrer" className="link">
                            Read it on the original site
                        </a>
                    )}
                </p>
            )}
        </>
    );
}

/** The article's HTML as a fragment to insert, or an error when it can't be sanitized. */
export function sanitizedBody(html: string): DocumentFragment {
    if (!DOMPurify.isSupported) throw new Error('DOMPurify needs a browser DOM.');
    const body = DOMPurify.sanitize(html, { SANITIZE_NAMED_PROPS: true, RETURN_DOM_FRAGMENT: true });
    if (!body) throw new Error('DOMPurify returned nothing.');
    for (const link of body.querySelectorAll('a[href]')) {
        if (!bodyLinkUrl(link.getAttribute('href'))) {
            link.removeAttribute('href');
            continue;
        }
        link.setAttribute('target', '_blank');
        link.setAttribute('rel', 'noopener noreferrer');
    }
    for (const image of body.querySelectorAll('img')) {
        image.setAttribute('loading', 'lazy');
    }

    return body;
}
