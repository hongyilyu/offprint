import { QueryClientProvider } from '@tanstack/react-query';
import { type RouterHistory, RouterProvider } from '@tanstack/react-router';
import type { ReactElement } from 'react';

import { createQueryClient } from './queries';
import { createAppRouter, signInAddress } from './router';
import { loadPage, noteStartingOver, type StartOver, StartingOver } from './starting-over';

/** `history` lets a test start at an address, and `startOver` lets it stand in for the browser loading a
 * page. */
export function createApp(history?: RouterHistory, startOver: StartOver = loadPage): ReactElement {
    const queryClient = createQueryClient({
        sessionEnded: () => startOver(signInAddress(router)),
        accountChanged: () => {
            noteStartingOver();
            startOver();
        },
    });
    const router = createAppRouter(queryClient, history);

    return (
        <StartingOver value={startOver}>
            <QueryClientProvider client={queryClient}>
                <RouterProvider router={router} />
            </QueryClientProvider>
        </StartingOver>
    );
}
