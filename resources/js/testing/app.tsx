import { createMemoryHistory } from '@tanstack/react-router';
import { cleanup, render } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { vi } from 'vitest';

import { pinAccount } from '../api';
import { createApp } from '../root';

/** Open the interface at an address under /app, as a browser would. `address()` is where it is now.
 * `startOver` stands in for the browser loading a page: it closes the page and opens a new one, at the
 * address it is given or where the page was. With `loads: false` the browser never gets to the next page,
 * so the page that asked for it lingers as it left itself. */
export function openApp(path = '/', { loads = true } = {}) {
    let history = createMemoryHistory({ initialEntries: [`/app${path === '/' ? '' : path}`] });
    const startOver = vi.fn((address?: string) => {
        if (!loads) return;
        const at = address ?? history.location.href;
        // A browser loads the next page after the code that asked for it has run.
        setTimeout(() => {
            cleanup();
            // A new page has no account pinned.
            pinAccount(null);
            history = createMemoryHistory({ initialEntries: [at] });
            render(createApp(history, startOver));
        });
    });
    render(createApp(history, startOver));

    return { user: userEvent.setup(), address: () => history.location.href, startOver };
}
