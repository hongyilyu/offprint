import { describe, expect, it } from 'vite-plus/test';

import { httpUrl } from './links';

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
