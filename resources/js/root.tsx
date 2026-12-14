import { QueryClientProvider } from '@tanstack/react-query';
import { type RouterHistory, RouterProvider } from '@tanstack/react-router';
import { type ReactElement, useState } from 'react';

import { createQueryClient } from './queries';
import { createAppRouter, signedInAddress, signInAddress } from './router';
import { noteStartingOver, pageLoader, type StartOver, StartingOver } from './starting-over';

/** `history` lets a test start at an address, and `startOver` lets it stand in for the browser loading a
 * page. */
export function createApp(history?: RouterHistory, startOver: StartOver = pageLoader()): ReactElement {
    return <App history={history} startOver={startOver} />;
}

function App({ history, startOver }: { history: RouterHistory | undefined; startOver: StartOver }) {
    const [leaving, setLeaving] = useState(false);
    const [{ queryClient, router, leave }] = useState(() => {
        const leave: StartOver = (address) => {
            setLeaving(true);
            startOver(address);
        };
        const queryClient = createQueryClient({
            sessionEnded: () => leave(signInAddress(router)),
            // The other account may not have the page this one was on, so it starts at the front page.
            accountChanged: () => {
                noteStartingOver();
                leave(signedInAddress(router, undefined));
            },
        });
        const router = createAppRouter(queryClient, history);

        return { queryClient, router, leave };
    });

    // A page that is leaving shows nothing of the account it was drawn for, and asks for nothing more, while
    // the next page loads. That holds too if a browser shows the page again after it left.
    if (leaving) return null;

    return (
        <StartingOver value={leave}>
            <QueryClientProvider client={queryClient}>
                <RouterProvider router={router} />
            </QueryClientProvider>
        </StartingOver>
    );
}
