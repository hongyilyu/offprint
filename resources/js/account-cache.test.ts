import { MutationObserver } from '@tanstack/react-query';
import { afterEach, describe, expect, it, vi } from 'vite-plus/test';

import { AccountCache } from './account-cache';
import type { Article, Session } from './api';
import { entryStateMutation, sessionQuery } from './queries';

const alice: Session = { user: { id: 1, name: 'Alice', email: 'alice@example.org' } };
const bob: Session = { user: { id: 2, name: 'Bob', email: 'bob@example.org' } };

function article(title: string): Article {
    return {
        id: 7,
        feed_id: 2,
        feed_title: 'Shared',
        title,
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
}

/** A fake server that holds every answer until the test gives it. */
function heldAnswers() {
    const answers: ((response: Response) => void)[] = [];
    vi.stubGlobal('document', { cookie: '' });
    vi.stubGlobal('fetch', () => new Promise<Response>((resolve) => answers.push(resolve)));

    return async (response: Response) => {
        await vi.waitFor(() => expect(answers).not.toHaveLength(0));
        answers.shift()?.(response);
    };
}

afterEach(() => {
    vi.unstubAllGlobals();
});

describe('AccountCache', () => {
    it("keeps a star that answers after sign-out and Bob's sign-in out of Bob's cache", async () => {
        const answer = heldAnswers();
        const accounts = new AccountCache(async () => {});
        accounts.signedIn(alice);
        const alices = accounts.client;
        alices.setQueryData(['entry', 7], article("Alice's view"));
        const star = new MutationObserver(alices, entryStateMutation()).mutate({ id: 7, change: { starred: true } });

        accounts.signedOut();
        accounts.signedIn(bob);
        accounts.client.setQueryData(['entry', 7], article("Bob's view"));
        await answer(Response.json({ ...article("Alice's view"), is_starred: true }));
        await star;

        expect(accounts.client.getQueryData(['entry', 7])).toEqual(article("Bob's view"));
        expect(accounts.client.getQueryData(sessionQuery.queryKey)).toEqual(bob);
    });

    it("keeps a failure that answers after Bob's sign-in from rolling back or signing out Bob", async () => {
        const answer = heldAnswers();
        const sessionEnded = vi.fn(async () => {});
        const accounts = new AccountCache(sessionEnded);
        accounts.signedIn(alice);
        const alices = accounts.client;
        alices.setQueryData(['entry', 7], article("Alice's view"));
        const star = new MutationObserver(alices, entryStateMutation()).mutate({ id: 7, change: { starred: true } });

        accounts.signedOut();
        accounts.signedIn(bob);
        accounts.client.setQueryData(['entry', 7], article("Bob's view"));
        await answer(Response.json({ message: 'Unauthenticated.' }, { status: 401 }));
        await expect(star).rejects.toThrow('Unauthenticated.');

        expect(accounts.client.getQueryData(['entry', 7])).toEqual(article("Bob's view"));
        expect(sessionEnded).not.toHaveBeenCalled();
    });

    it('ends a signed-in session once on a 401 and then starts an empty cache', async () => {
        const answer = heldAnswers();
        const sessionEnded = vi.fn(async () => {});
        const accounts = new AccountCache(sessionEnded);
        accounts.signedIn(alice);
        const alices = accounts.client;

        const reads = [
            alices.fetchQuery({ queryKey: ['a'], queryFn: sessionQuery.queryFn, retry: false }),
            alices.fetchQuery({ queryKey: ['b'], queryFn: sessionQuery.queryFn, retry: false }),
        ];
        await answer(Response.json({ message: 'Unauthenticated.' }, { status: 401 }));
        await answer(Response.json({ message: 'Unauthenticated.' }, { status: 401 }));
        await Promise.allSettled(reads);
        await vi.waitFor(() => expect(accounts.client).not.toBe(alices));

        expect(sessionEnded).toHaveBeenCalledTimes(1);
        expect(accounts.client.getQueryData(sessionQuery.queryKey)).toBeUndefined();
    });

    it('leaves a 401 before anyone signed in to the reader route', async () => {
        const answer = heldAnswers();
        const sessionEnded = vi.fn(async () => {});
        const accounts = new AccountCache(sessionEnded);

        const check = accounts.client.fetchQuery(sessionQuery);
        await answer(Response.json({ message: 'Unauthenticated.' }, { status: 401 }));
        await expect(check).rejects.toThrow('Unauthenticated.');

        expect(sessionEnded).not.toHaveBeenCalled();
    });

    it('starts a new cache when the session check finds another account signed in', async () => {
        const answer = heldAnswers();
        const accounts = new AccountCache(async () => {});
        accounts.signedIn(alice);
        const alices = accounts.client;
        alices.setQueryData(['entry', 7], article("Alice's view"));

        const check = alices.fetchQuery({ ...sessionQuery, staleTime: 0 });
        await answer(Response.json(bob));
        await check;

        expect(accounts.client).not.toBe(alices);
        expect(accounts.client.getQueryData(sessionQuery.queryKey)).toEqual(bob);
        expect(accounts.client.getQueryData(['entry', 7])).toBeUndefined();
    });
});
