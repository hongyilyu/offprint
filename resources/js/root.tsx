import { QueryClientProvider } from '@tanstack/react-query';
import { type RouterHistory, RouterProvider } from '@tanstack/react-router';
import { type ReactElement, useState } from 'react';

import { createQueryClient } from './queries';
import { createAppRouter, signedInAddress, signInAddress } from './router';
import { noteOtherAccount, pageLoader, type StartOver, StartingOver } from './starting-over';

/** `history` lets a test start at an address, and `startOver` lets it stand in for the browser loading a
 * page. */
export function createApp(history?: RouterHistory, startOver: StartOver = pageLoader()): ReactElement {
    return <App history={history} startOver={startOver} />;
}

function App({ history, startOver }: { history: RouterHistory | undefined; startOver: StartOver }) {
    const [{ queryClient, router, leave }] = useState(() => {
        let left = false;
        // A page leaves once. A request refused after that, as one still on its way at sign-out is, asks a
        // page that is already going.
        const leave = (address?: string, first?: () => void) => {
            if (left) return;
            left = true;
            first?.();
            startOver(address);
        };
        const queryClient = createQueryClient({
            sessionEnded: () => leave(signInAddress(router)),
            // The other account may not have the page this one was on, so it starts at the front page.
            accountChanged: () => leave(signedInAddress(router, undefined), noteOtherAccount),
        });
        const router = createAppRouter(queryClient, history);

        return { queryClient, router, leave };
    });

    return (
        <StartingOver value={(address) => leave(address)}>
            <QueryClientProvider client={queryClient}>
                <RouterProvider router={router} />
            </QueryClientProvider>
        </StartingOver>
    );
}
