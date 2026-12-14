import { describe, expect, it } from 'vite-plus/test';

import { serverPort } from './vite.config';

describe('serverPort', () => {
    it('picks SERVER_PORT, else PORT, else 8000, as the Rust server does', () => {
        expect(serverPort({ SERVER_PORT: '8100', PORT: '8200' })).toBe('8100');
        expect(serverPort({ SERVER_PORT: '', PORT: '8200' })).toBe('8200');
        expect(serverPort({})).toBe('8000');
    });

    it('ignores a PORT that is not a port', () => {
        for (const PORT of ['abc', '0', '65536', '8e3', '-1', '']) {
            expect(serverPort({ PORT })).toBe('8000');
        }
    });
});
