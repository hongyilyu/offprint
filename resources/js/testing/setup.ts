import { cleanup } from '@testing-library/react';
import { afterEach, vi } from 'vitest';

import { pinAccount } from '../api';

// jsdom has no layout, so it reports the router's scroll restoration as "not implemented" on every navigation.
window.scrollTo = () => {};

afterEach(() => {
    cleanup();
    // A page starts with no account pinned, and each test opens a new page.
    pinAccount(null);
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
    window.localStorage.clear();
    window.sessionStorage.clear();
    delete document.documentElement.dataset.theme;
});
