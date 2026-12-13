import { describe, expect, it } from 'vite-plus/test';

import { bodyLinkUrl, httpUrl } from './links';

describe('httpUrl', () => {
    it('keeps absolute http and https links', () => {
        expect(httpUrl('https://example.org/post?id=1#top')).toBe('https://example.org/post?id=1#top');
        expect(httpUrl('http://example.org')).toBe('http://example.org/');
    });

    it('drops every other scheme and anything that is not an absolute URL', () => {
        for (const raw of [
            'javascript:alert(1)',
            ' JavaScript:alert(1)',
            'data:text/html,<script>alert(1)</script>',
            'vbscript:msgbox(1)',
            'file:///etc/passwd',
            'mailto:someone@example.org',
            '/relative/path',
            '//example.org/protocol-relative',
            'not a url',
            '',
            null,
            undefined,
        ]) {
            expect(httpUrl(raw), String(raw)).toBeNull();
        }
    });
});

describe('bodyLinkUrl', () => {
    it('keeps web and mail links and drops every other scheme', () => {
        expect(bodyLinkUrl('mailto:someone@example.org')).toBe('mailto:someone@example.org');
        expect(bodyLinkUrl('https://example.org/a')).toBe('https://example.org/a');
        for (const raw of ['ftp://example.org/f', 'tel:+15551234', 'javascript:alert(1)', '/relative', null]) {
            expect(bodyLinkUrl(raw), String(raw)).toBeNull();
        }
    });
});
