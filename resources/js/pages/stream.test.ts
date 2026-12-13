import { describe, expect, it, vi } from 'vite-plus/test';

import type { Entry } from '../api';
import { neighbor, step } from './stream';

/** Entries with these ids, newest first as a stream lists them. */
function entries(...ids: number[]): Entry[] {
    return ids.map((id) => ({
        id,
        feed_id: 1,
        feed_title: 'Feed',
        title: `Entry ${id}`,
        excerpt: '',
        url: null,
        author: null,
        published_at: null,
        first_seen_at: '2026-12-13T12:00:00Z',
        is_read: false,
        is_starred: false,
    }));
}

describe('neighbor', () => {
    it('moves to the next or previous entry, or opens the first when none is open', () => {
        expect(neighbor(entries(9, 7, 5), 7, 1)?.id).toBe(5);
        expect(neighbor(entries(9, 7, 5), 7, -1)?.id).toBe(9);
        expect(neighbor(entries(9, 7, 5), undefined, 1)?.id).toBe(9);
        expect(neighbor(entries(9, 7, 5), 5, 1)).toBeUndefined();
    });

    it('finds the neighbors by id when the open entry has left the list', () => {
        expect(neighbor(entries(9, 5, 3), 7, 1)?.id).toBe(5);
        expect(neighbor(entries(9, 5, 3), 7, -1)?.id).toBe(9);
        expect(neighbor(entries(5, 3), 7, -1)).toBeUndefined();
    });
});

describe('step', () => {
    it('loads the next page past the last entry and opens its first one, with one load', async () => {
        const more = vi.fn(async () => entries(9, 7, 5, 3));

        await expect(step(entries(9, 7), 7, 1, more)).resolves.toMatchObject({ id: 5 });
        expect(more).toHaveBeenCalledTimes(1);
    });

    it('stays put at the end, and never loads more for k', async () => {
        const more = vi.fn(async () => entries(9, 7));

        await expect(step(entries(9, 7), 7, 1, undefined)).resolves.toBeUndefined();
        await expect(step(entries(9, 7), 9, -1, more)).resolves.toBeUndefined();
        expect(more).not.toHaveBeenCalled();
    });
});
