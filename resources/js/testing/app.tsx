import { createMemoryHistory } from '@tanstack/react-router';
import { render } from '@testing-library/react';
import userEvent from '@testing-library/user-event';

import { createApp } from '../root';

/** Open the interface at an address under /app, as a browser would. */
export function openApp(path = '/') {
    render(createApp(createMemoryHistory({ initialEntries: [`/app${path === '/' ? '' : path}`] })));

    return userEvent.setup();
}
