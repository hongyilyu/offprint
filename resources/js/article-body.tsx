import DOMPurify from 'dompurify';
import { useLayoutEffect, useRef, useState } from 'react';

/** An article's HTML, sanitized again here at the sink although the server sanitized it when it stored it.
 * Links open in a new tab without access to this page. If sanitizing fails, nothing of the HTML is shown. */
export function ArticleBody({ html, originalUrl }: { html: string; originalUrl: string | null }) {
    const container = useRef<HTMLDivElement>(null);
    const [failed, setFailed] = useState(false);

    useLayoutEffect(() => {
        const element = container.current;
        if (!element) return;

        try {
            if (!DOMPurify.isSupported) throw new Error('DOMPurify needs a browser DOM.');
            const body = DOMPurify.sanitize(html, { SANITIZE_NAMED_PROPS: true, RETURN_DOM_FRAGMENT: true });
            if (!body) throw new Error('DOMPurify returned nothing.');
            for (const link of body.querySelectorAll('a[href]')) {
                link.setAttribute('target', '_blank');
                link.setAttribute('rel', 'noopener noreferrer');
            }
            for (const image of body.querySelectorAll('img')) {
                image.setAttribute('loading', 'lazy');
            }
            element.replaceChildren(body);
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
