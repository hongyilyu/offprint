import { cleanup } from '@testing-library/react';
import { afterEach, vi } from 'vitest';

import { showNotice } from '../notices';

afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
    showNotice(null);
    window.localStorage.clear();
});
