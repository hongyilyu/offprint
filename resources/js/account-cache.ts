import { MutationCache, QueryCache, QueryClient } from '@tanstack/react-query';

import { ApiError, type Session } from './api';
import { sessionQuery } from './queries';

/** The query cache and the React tree reading it, for one signed-in account. */
export type AccountView = { client: QueryClient; generation: number };

/** What this tab read for the signed-in account. Signing in, signing out, or finding another account signed in
 * starts a new cache, so a request that answers after the change writes into the old one, which nothing reads.
 * A 401 from the current account's cache means its session ended, here or in another tab. */
export class AccountCache {
    #view: AccountView;
    #userId: number | null = null;
    readonly #listeners = new Set<() => void>();
    readonly #sessionEnded: () => Promise<void>;

    /** `sessionEnded` takes the reader to sign in again; the cache starts over once it resolves. */
    constructor(sessionEnded: () => Promise<void>) {
        this.#sessionEnded = sessionEnded;
        this.#view = { client: this.#create(), generation: 0 };
    }

    get client(): QueryClient {
        return this.#view.client;
    }

    readonly view = (): AccountView => this.#view;

    readonly subscribe = (listener: () => void): (() => void) => {
        this.#listeners.add(listener);
        return () => this.#listeners.delete(listener);
    };

    signedIn(session: Session) {
        this.#replace(session);
    }

    signedOut() {
        this.#replace(null);
    }

    #replace(session: Session | null) {
        const previous = this.#view.client;
        const client = this.#create();
        if (session) client.setQueryData(sessionQuery.queryKey, session);
        this.#userId = session?.user.id ?? null;
        this.#view = { client, generation: this.#view.generation + 1 };
        previous.clear();
        for (const listener of this.#listeners) listener();
    }

    #create(): QueryClient {
        const client: QueryClient = new QueryClient({
            queryCache: new QueryCache({
                onError: (error) => this.#failed(client, error),
                onSuccess: (data, query) => {
                    if (client === this.client && query.queryKey[0] === sessionQuery.queryKey[0]) {
                        this.#sessionChecked(data as Session);
                    }
                },
            }),
            mutationCache: new MutationCache({ onError: (error) => this.#failed(client, error) }),
            defaultOptions: {
                queries: {
                    retry: (failures, error) => !(error instanceof ApiError && error.status < 500) && failures < 2,
                },
            },
        });

        return client;
    }

    #sessionChecked(session: Session) {
        if (this.#userId === null) this.#userId = session.user.id;
        else if (session.user.id !== this.#userId) this.signedIn(session);
    }

    // Before anyone signed in, a 401 only says nobody is, and the reader route answers that itself...
    #failed(client: QueryClient, error: Error) {
        if (client !== this.client || this.#userId === null) return;
        if (!(error instanceof ApiError) || error.status !== 401) return;

        this.#userId = null;
        void this.#sessionEnded().then(() => this.signedOut());
    }
}
