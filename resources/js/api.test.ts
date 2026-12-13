import { afterEach, describe, expect, it, vi } from 'vite-plus/test';

import { ApiError, api, errorMessage, xsrfToken } from './api';

afterEach(() => {
    vi.unstubAllGlobals();
});

describe('xsrfToken', () => {
    it('reads and decodes the XSRF-TOKEN cookie among others', () => {
        expect(xsrfToken('laravel_session=abc; XSRF-TOKEN=eyJ2IjoiMSJ9%3D; theme=dark')).toBe('eyJ2IjoiMSJ9=');
    });

    it('is null without the cookie', () => {
        expect(xsrfToken('laravel_session=abc')).toBeNull();
        expect(xsrfToken('')).toBeNull();
    });
});

describe('a refused request', () => {
    it("carries the server's message and each field's first error", async () => {
        vi.stubGlobal('document', { cookie: '' });
        vi.stubGlobal('fetch', async () =>
            Response.json(
                { message: 'The url is invalid.', errors: { url: ['Enter a feed address.'] } },
                { status: 422 },
            ),
        );

        const error = await api.subscribe({ url: 'x', folder: null }).catch((error: unknown) => error);

        expect(error).toBeInstanceOf(ApiError);
        expect(errorMessage(error as ApiError, 'folder', 'url')).toBe('Enter a feed address.');
        expect(errorMessage(error as ApiError, 'folder')).toBe('The url is invalid.');
    });
});
