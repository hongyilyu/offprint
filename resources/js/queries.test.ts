import { expect, test, vi } from 'vitest';

import { api } from './api';
import { createQueryClient, sessionQuery } from './queries';
import { fakeServer } from './testing/fake-server';
import { BOB } from './testing/page';

test('a page stays pinned to its first account after its session ends, so nothing it asks is taken for the next', async () => {
    const server = fakeServer();
    const sessionEnded = vi.fn();
    const client = createQueryClient({ sessionEnded, accountChanged: vi.fn() });
    await client.fetchQuery(sessionQuery);

    server.state.signedIn = false;
    await client.fetchQuery({ ...sessionQuery, staleTime: 0 }).catch(() => {});
    expect(sessionEnded).toHaveBeenCalledOnce();

    server.state.signedIn = true;
    server.state.user = BOB;
    await expect(api.subscriptions()).rejects.toMatchObject({ status: 409 });
    expect(server.requests.at(-1)?.madeFor).toBe('1');

    // The cache lets go of what it knew of the session, as it does of anything nothing has watched for a while.
    client.removeQueries({ queryKey: sessionQuery.queryKey });
    await expect(api.subscriptions()).rejects.toMatchObject({ status: 409 });
    expect(server.requests.at(-1)?.madeFor).toBe('1');
});
