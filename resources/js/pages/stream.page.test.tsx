// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vite-plus/test';

import { type RenderedReader, entry, library, renderReader, subscription } from '../testing/reader';

let reader: RenderedReader | undefined;

afterEach(() => {
    reader?.unmount();
    vi.unstubAllGlobals();
});

function rows(): string[] {
    return [...document.querySelectorAll('[data-entry-id]')].map((row) => row.textContent ?? '');
}

describe('a stream page', () => {
    it("lists an untitled entry by its body's opening words", async () => {
        reader = await renderReader(
            '/app/feeds/1',
            {
                ...library([subscription(1)]),
                'GET /entries?feed=1&unread=true': {
                    entries: [entry(2, { title: '', excerpt: 'Toot about feeds' }), entry(1)],
                    next: null,
                    as_of: '2026-12-13T12:00:00Z',
                },
            },
            { wide: true },
        );

        await vi.waitFor(() => expect(rows()).toHaveLength(2));
        expect(rows()[0]).toContain('Toot about feeds');
        expect(rows()[0]).not.toContain('Untitled article');
        expect(rows()[1]).toContain('Entry 1');
    });
});

describe('an empty feed page', () => {
    it('says a new feed is waiting for its first fetch rather than that everything is read', async () => {
        reader = await renderReader(
            '/app/feeds/1',
            {
                ...library([subscription(1, { status: { state: 'waiting' } })]),
                'GET /entries?feed=1&unread=true': { entries: [], next: null, as_of: '2026-12-13T12:00:00Z' },
            },
            { wide: true },
        );

        await vi.waitFor(() => expect(document.body.textContent).toContain('appear here after its first fetch'));
        expect(document.body.textContent).not.toContain("You've read everything here.");
    });
});
