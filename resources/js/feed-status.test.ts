import { describe, expect, it } from 'vite-plus/test';

import { describeFeedStatus } from './feed-status';

const now = Date.parse('2026-12-13T12:00:00Z');

describe('describeFeedStatus', () => {
    it('says a claimed refresh is running or interrupted, never that it failed', () => {
        const text = describeFeedStatus({ state: 'refreshing' }, now);

        expect(text).toBe('Refreshing now, or the last refresh was interrupted.');
        expect(text).not.toMatch(/fail/i);
    });

    it('gives a failed refresh its error and when it is tried again', () => {
        const failing = {
            state: 'failing',
            error: 'the server answered 503',
            retry_at: '2026-12-13T14:00:00Z',
        } as const;

        expect(describeFeedStatus(failing, now)).toBe(
            'The last fetch failed: the server answered 503. Next try in 2 hours.',
        );
        expect(describeFeedStatus({ ...failing, retry_at: '2026-12-13T11:00:00Z' }, now)).toBe(
            'The last fetch failed: the server answered 503. Next try soon.',
        );
    });

    it('says when a feed was fetched, or that it is waiting for its first fetch', () => {
        expect(describeFeedStatus({ state: 'fetched', at: '2026-12-13T11:30:00Z' }, now)).toBe(
            'Fetched 30 minutes ago.',
        );
        expect(describeFeedStatus({ state: 'waiting' }, now)).toBe('Waiting for the first fetch.');
    });
});
