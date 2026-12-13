import { QueryClientProvider } from '@tanstack/react-query';
import { type RouterHistory, RouterProvider } from '@tanstack/react-router';
import type { ReactElement } from 'react';

import { createQueryClient } from './queries';
import { createAppRouter, openSignIn } from './router';

/** `history` lets a test start at an address, and `reload` lets it see the page start over. */
export function createApp(history?: RouterHistory, reload = () => window.location.reload()): ReactElement {
    const queryClient = createQueryClient({
        sessionEnded: () => openSignIn(router),
        // Another account's page shares nothing with this one, so it starts from nothing.
        accountChanged: reload,
    });
    const router = createAppRouter(queryClient, history);

    return (
        <QueryClientProvider client={queryClient}>
            <RouterProvider router={router} />
        </QueryClientProvider>
    );
}
