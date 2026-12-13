import { createMemoryHistory } from '@tanstack/react-router';
import { render } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { vi } from 'vitest';

import { createApp } from '../root';

/** Open the interface at an address under /app, as a browser would. `address()` is where it is now, and
 * `reload` is called when the page asks to start over. */
export function openApp(path = '/') {
    const history = createMemoryHistory({ initialEntries: [`/app${path === '/' ? '' : path}`] });
    const reload = vi.fn();
    render(createApp(history, reload));

    return { user: userEvent.setup(), address: () => history.location.href, reload };
}
