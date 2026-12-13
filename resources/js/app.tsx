import '../css/app.css';
import { QueryClientProvider } from '@tanstack/react-query';
import { RouterProvider } from '@tanstack/react-router';
import { StrictMode, useSyncExternalStore } from 'react';
import { createRoot } from 'react-dom/client';

import { AccountCache } from './account-cache';
import { createReaderRouter, signInAgain } from './router';

const accounts = new AccountCache(async () => {
    await router.navigate(signInAgain(router.state.location.href));
});
const router = createReaderRouter(accounts);

function Reader() {
    const { client, generation } = useSyncExternalStore(accounts.subscribe, accounts.view);

    // Each account's cache gets a tree of its own, because a mounted query or mutation keeps the client it
    // started with...
    return (
        <QueryClientProvider key={generation} client={client}>
            <RouterProvider router={router} />
        </QueryClientProvider>
    );
}

const root = document.getElementById('app');

if (root) {
    createRoot(root).render(
        <StrictMode>
            <Reader />
        </StrictMode>,
    );
}
