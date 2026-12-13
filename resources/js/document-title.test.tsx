// @vitest-environment jsdom
import { act } from 'react';
import { afterEach, describe, expect, it, vi } from 'vite-plus/test';

import { type RenderedReader, article, entry, library, renderReader, subscription } from './testing/reader';

let reader: RenderedReader | undefined;

afterEach(() => {
    reader?.unmount();
    vi.unstubAllGlobals();
});

const api = {
    ...library([subscription(1, { title: 'Rust Blog' })]),
    'GET /entries?feed=1&unread=true': { entries: [entry(8)], next: null, as_of: '2026-12-13T12:00:00Z' },
    'GET /entries/8': article(8),
    'PATCH /entries/8/state': entry(8, { is_read: true }),
};

describe('the page title', () => {
    it('names the feed, then the open article', async () => {
        reader = await renderReader('/app/feeds/1', api, { wide: true });
        await vi.waitFor(() => expect(document.title).toBe('Rust Blog — offprint'));

        await act(async () => document.querySelector<HTMLElement>('[data-entry-id="8"]')?.click());
        await vi.waitFor(() => expect(document.title).toBe('Entry 8 — offprint'));
    });

    it('names Manage feeds and the sign-in page', async () => {
        reader = await renderReader('/app/subscriptions', api, { wide: true });
        await vi.waitFor(() => expect(document.title).toBe('Manage feeds — offprint'));
        reader.unmount();

        reader = await renderReader('/app/login', {}, { wide: true });
        await vi.waitFor(() => expect(document.title).toBe('Sign in — offprint'));
    });
});
