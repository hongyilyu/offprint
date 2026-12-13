// @vitest-environment jsdom
import { describe, expect, it } from 'vite-plus/test';

import { sanitizedBody } from './article-body';

function hrefs(html: string): (string | null)[] {
    return [...sanitizedBody(html).querySelectorAll('a')].map((link) => link.getAttribute('href'));
}

describe('sanitizedBody', () => {
    it('keeps web and mail links, opening them in a new tab without access to the reader', () => {
        const body = sanitizedBody('<a href="https://example.org/a">web</a> <a href="mailto:me@example.org">mail</a>');

        expect([...body.querySelectorAll('a')].map((link) => link.outerHTML)).toEqual([
            '<a href="https://example.org/a" target="_blank" rel="noopener noreferrer">web</a>',
            '<a href="mailto:me@example.org" target="_blank" rel="noopener noreferrer">mail</a>',
        ]);
    });

    it('drops the address of any other link and keeps its text', () => {
        const html = ['ftp://example.org/f', 'tel:+15551234', 'irc://irc.example.org/c', '/relative', 'javascript:x()']
            .map((href) => `<a href="${href}">${href}</a>`)
            .join(' ');

        expect(hrefs(html)).toEqual([null, null, null, null, null]);
        expect(sanitizedBody(html).textContent).toContain('ftp://example.org/f');
    });
});
