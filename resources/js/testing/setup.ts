import { focusManager } from '@tanstack/react-query';
import { cleanup } from '@testing-library/react';
import { afterEach, vi } from 'vitest';

// jsdom has no layout, so it reports the router's scroll restoration as "not implemented" on every navigation.
window.scrollTo = () => {};

afterEach(() => {
    cleanup();
    // A test that leaves the window puts it back for the next one.
    focusManager.setFocused(undefined);
    vi.unstubAllGlobals();
    window.localStorage.clear();
    delete document.documentElement.dataset.theme;
});
