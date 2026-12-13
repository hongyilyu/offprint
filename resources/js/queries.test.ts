import { MutationObserver, QueryClient } from '@tanstack/react-query';
import { afterEach, describe, expect, it, vi } from 'vite-plus/test';

import type { Article, StateChange } from './api';
import { articleQuery, entryStateMutation } from './queries';

const article: Article = {
    id: 1,
    feed_id: 2,
    feed_title: 'Example',
    title: 'A post',
    excerpt: '',
    url: null,
    author: null,
    published_at: null,
    first_seen_at: '2026-12-13T12:00:00Z',
    is_read: false,
    is_starred: false,
    content_html: '<p>Hello</p>',
    site_url: null,
    folder: null,
};

afterEach(() => {
    vi.unstubAllGlobals();
});

/** A server that applies each state change as its request arrives and answers with the entry as it stood
 * then, but holds every answer until the test lets them go. */
function heldServer(entry: Article) {
    let state = entry;
    const held: (() => void)[] = [];
    vi.stubGlobal('document', { cookie: '' });
    vi.stubGlobal('fetch', async (_url: string, init: RequestInit) => {
        if (init.method === 'PATCH') {
            const change = JSON.parse(init.body as string) as StateChange;
            state = {
                ...state,
                ...(change.read === undefined ? {} : { is_read: change.read }),
                ...(change.starred === undefined ? {} : { is_starred: change.starred }),
            };
        }
        const answer = Response.json(state);
        return new Promise<Response>((resolve) => held.push(() => resolve(answer)));
    });

    return {
        /** Answer every request, the latest first whenever more than one is waiting. */
        async answerNewestFirst() {
            for (;;) {
                for (let turn = 0; turn < 5; turn++) await new Promise((resolve) => setTimeout(resolve, 0));
                const answer = held.pop();
                if (!answer) return;
                answer();
            }
        },
    };
}

function toggle(client: QueryClient, change: StateChange) {
    return new MutationObserver(client, entryStateMutation(article.id)).mutate(change);
}

describe('entryStateMutation', () => {
    it('puts the open article back as it was when a change fails', async () => {
        vi.stubGlobal('document', { cookie: '' });
        vi.stubGlobal('fetch', async () => Response.json({ message: 'Server Error' }, { status: 500 }));
        const client = new QueryClient();
        client.setQueryData(['entry', article.id], article);

        await expect(toggle(client, { starred: true })).rejects.toThrow('Server Error');

        expect(client.getQueryData(['entry', article.id])).toEqual(article);
    });

    it('leaves an entry read and starred whichever of the two answers comes back last', async () => {
        const server = heldServer(article);
        const client = new QueryClient();
        client.setQueryData(['entry', article.id], article);

        const writes = Promise.all([toggle(client, { read: true }), toggle(client, { starred: true })]);
        await server.answerNewestFirst();
        await writes;

        expect(client.getQueryData(['entry', article.id])).toMatchObject({ is_read: true, is_starred: true });
    });

    it('keeps a star when a read of the article that started before it answers after it', async () => {
        const server = heldServer(article);
        const client = new QueryClient();
        client.setQueryData(['entry', article.id], article);

        const reading = client.fetchQuery({ ...articleQuery(article.id), staleTime: 0 });
        const star = toggle(client, { starred: true });
        await server.answerNewestFirst();
        await Promise.allSettled([reading, star]);

        expect(client.getQueryData(['entry', article.id])).toMatchObject({ is_starred: true });
    });

    it('lets a list that is loading for the first time finish loading', async () => {
        const server = heldServer(article);
        const client = new QueryClient();
        client.setQueryData(['entry', article.id], article);

        const list = client.fetchQuery({
            queryKey: ['entries', { kind: 'all' }, true],
            queryFn: () => fetch('/x', {}),
        });
        const read = toggle(client, { read: true });
        await server.answerNewestFirst();
        await Promise.allSettled([list, read]);

        expect(client.getQueryState(['entries', { kind: 'all' }, true])?.status).toBe('success');
    });
});
