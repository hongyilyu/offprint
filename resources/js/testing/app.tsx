import { createMemoryHistory } from '@tanstack/react-router';
import { render } from '@testing-library/react';
import userEvent from '@testing-library/user-event';

import { createApp } from '../root';

/** Open the interface at an address under /app, as a browser would. `address()` is where it is now. */
export function openApp(path = '/') {
    const history = createMemoryHistory({ initialEntries: [`/app${path === '/' ? '' : path}`] });
    render(createApp(history));

    return { user: userEvent.setup(), address: () => history.location.href };
}
