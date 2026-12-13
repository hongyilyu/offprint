import { MutationObserver, QueryClient } from '@tanstack/react-query';
import { afterEach, describe, expect, it, vi } from 'vite-plus/test';

import type { Article } from './api';
import { entryStateMutation } from './queries';

const article: Article = {
    id: 1,
    feed_id: 2,
    feed_title: 'Example',
    title: 'A post',
    url: null,
    author: null,
    published_at: null,
    first_seen_at: '2026-12-13T12:00:00Z',
    is_read: true,
    is_starred: false,
    content_html: '<p>Hello</p>',
    site_url: null,
    folder: null,
};

afterEach(() => {
    vi.unstubAllGlobals();
});

describe('entryStateMutation', () => {
    it('puts the open article back as it was when a change fails', async () => {
        vi.stubGlobal('document', { cookie: '' });
        vi.stubGlobal('fetch', async () => Response.json({ message: 'Server Error' }, { status: 500 }));
        const queryClient = new QueryClient();
        queryClient.setQueryData(['entry', article.id], article);

        const toggle = new MutationObserver(queryClient, entryStateMutation(queryClient));
        await expect(toggle.mutate({ id: article.id, change: { starred: true } })).rejects.toThrow('Server Error');

        expect(queryClient.getQueryData(['entry', article.id])).toEqual(article);
    });
});
