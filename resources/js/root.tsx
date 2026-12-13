import { QueryClientProvider } from '@tanstack/react-query';
import { type RouterHistory, RouterProvider } from '@tanstack/react-router';
import type { ReactElement } from 'react';

import { showNotice } from './notices';
import { createQueryClient } from './queries';
import { createAppRouter } from './router';

/** The whole interface, wired to one cache and one router. `history` lets a test start at an address. */
export function createApp(history?: RouterHistory): ReactElement {
    const queryClient = createQueryClient({
        sessionEnded: () => void router.navigate({ to: '/login' }),
        failed: showNotice,
    });
    const router = createAppRouter(queryClient, history);

    return (
        <QueryClientProvider client={queryClient}>
            <RouterProvider router={router} />
        </QueryClientProvider>
    );
}
