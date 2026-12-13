import { MutationObserver, QueryClient } from '@tanstack/react-query';
import { afterEach, describe, expect, it, vi } from 'vite-plus/test';

import { AccountCache } from './account-cache';
import { signOutMutation } from './queries';

afterEach(() => {
    vi.unstubAllGlobals();
});

function server(answer: () => Promise<Response>) {
    vi.stubGlobal('document', { cookie: '' });
    vi.stubGlobal('fetch', answer);
}

describe('signOutMutation', () => {
    it('leaves the reader once the server ended the session', async () => {
        server(async () => new Response(null, { status: 204 }));
        const leave = vi.fn(async () => {});

        await new MutationObserver(new QueryClient(), signOutMutation(leave)).mutate();

        expect(leave).toHaveBeenCalledTimes(1);
    });

    it('stays signed in, with the error to show, when the request fails', async () => {
        const leave = vi.fn(async () => {});
        for (const answer of [
            async () => Promise.reject(new TypeError('Failed to fetch')),
            async () => Response.json({ message: 'Server Error' }, { status: 500 }),
            async () => Response.json({ message: 'CSRF token mismatch.' }, { status: 403 }),
        ]) {
            server(answer);
            const signOut = new MutationObserver(new QueryClient(), signOutMutation(leave));

            await expect(signOut.mutate()).rejects.toThrow();
            expect(signOut.getCurrentResult().isError).toBe(true);
        }

        expect(leave).not.toHaveBeenCalled();
    });

    it('takes a 401, a session that already ended, to sign-in through the account cache', async () => {
        server(async () => Response.json({ message: 'Unauthenticated.' }, { status: 401 }));
        const sessionEnded = vi.fn(async () => {});
        const accounts = new AccountCache(sessionEnded);
        accounts.signedIn({ user: { id: 1, name: 'Alice', email: 'alice@example.org' } });

        await expect(
            new MutationObserver(
                accounts.client,
                signOutMutation(async () => {}),
            ).mutate(),
        ).rejects.toThrow();

        expect(sessionEnded).toHaveBeenCalledTimes(1);
    });
});
