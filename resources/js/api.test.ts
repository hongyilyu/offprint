import { describe, expect, it } from 'vite-plus/test';

import { xsrfToken } from './api';

describe('xsrfToken', () => {
    it('reads and decodes the XSRF-TOKEN cookie among others', () => {
        expect(xsrfToken('laravel_session=abc; XSRF-TOKEN=eyJ2IjoiMSJ9%3D; theme=dark')).toBe('eyJ2IjoiMSJ9=');
    });

    it('is null without the cookie', () => {
        expect(xsrfToken('laravel_session=abc')).toBeNull();
        expect(xsrfToken('')).toBeNull();
    });
});
