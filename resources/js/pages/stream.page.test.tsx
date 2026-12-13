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

describe('state markers', () => {
    it('name starred rows and failing feeds in text, and toggle read articles with a pressed button', async () => {
        const failing = {
            state: 'failing',
            error: 'the server answered 503',
            retry_at: '2026-12-13T13:00:00Z',
        } as const;
        reader = await renderReader(
            '/app/feeds/1',
            {
                ...library([subscription(1, { status: failing })]),
                'GET /entries?feed=1&unread=true': {
                    entries: [entry(1, { is_starred: true })],
                    next: null,
                    as_of: '2026-12-13T12:00:00Z',
                },
                'GET /entries?feed=1': { entries: [], next: null, as_of: '2026-12-13T12:00:00Z' },
            },
            { wide: true },
        );

        await vi.waitFor(() => expect(rows()).toHaveLength(1));
        expect(rows()[0]).toContain(', starred');
        const sidebar = document.querySelector('nav[aria-label="Feeds"]');
        expect(sidebar?.textContent).toContain(', last fetch failed');
        expect(document.querySelectorAll('span[aria-label]')).toHaveLength(0);

        const toggle = [...document.querySelectorAll('button')].find(
            (button) => button.textContent === 'Show read articles',
        );
        expect(toggle?.getAttribute('aria-pressed')).toBe('false');
        toggle?.click();
        await vi.waitFor(() => expect(reader?.router.state.location.search).toEqual({ all: true }));
        await vi.waitFor(() => expect(toggle?.getAttribute('aria-pressed')).toBe('true'));
    });
});

describe('a feed or folder the account does not have', () => {
    for (const path of ['/app/feeds/999', '/app/feeds/abc', '/app/folders/Nope']) {
        it(`shows the not-found page at ${path}`, async () => {
            reader = await renderReader(path, library([subscription(1)]), { wide: true });

            await vi.waitFor(() => expect(document.querySelector('h1')?.textContent).toBe("There's no page here."));
            expect(document.body.textContent).not.toContain('Mark all as read');
            expect(reader.requests.filter((request) => request.key.includes('NaN'))).toEqual([]);
        });
    }
});
