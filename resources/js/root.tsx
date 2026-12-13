import { QueryClientProvider } from '@tanstack/react-query';
import { type RouterHistory, RouterProvider } from '@tanstack/react-router';
import type { ReactElement } from 'react';

import { createQueryClient } from './queries';
import { createAppRouter, openSignIn } from './router';

/** `history` lets a test start at an address. */
export function createApp(history?: RouterHistory): ReactElement {
    const queryClient = createQueryClient(() => openSignIn(router));
    const router = createAppRouter(queryClient, history);

    return (
        <QueryClientProvider client={queryClient}>
            <RouterProvider router={router} />
        </QueryClientProvider>
    );
}
