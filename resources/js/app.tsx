import '../css/app.css';
import { MutationCache, QueryCache, QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { RouterProvider } from '@tanstack/react-router';
import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';

import { ApiError } from './api';
import { createReaderRouter } from './router';

const queryClient = new QueryClient({
    queryCache: new QueryCache({ onError: signInAgainIfSignedOut }),
    mutationCache: new MutationCache({ onError: signInAgainIfSignedOut }),
    defaultOptions: {
        queries: {
            retry: (failures, error) => !(error instanceof ApiError && error.status < 500) && failures < 2,
            refetchOnWindowFocus: true,
        },
    },
});

const router = createReaderRouter(queryClient);

/** A 401 from any request means the session ended, here or on another tab: forget this account's data and
 * sign in again, coming back to the same page. */
function signInAgainIfSignedOut(error: Error) {
    if (!(error instanceof ApiError) || error.status !== 401) return;
    if (router.state.location.pathname === '/login') return;

    const back = router.state.location.href;
    queryClient.clear();
    void router.navigate({ to: '/login', search: { redirect: back } });
}

const root = document.getElementById('app');

if (root) {
    createRoot(root).render(
        <StrictMode>
            <QueryClientProvider client={queryClient}>
                <RouterProvider router={router} />
            </QueryClientProvider>
        </StrictMode>,
    );
}
