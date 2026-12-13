// @vitest-environment jsdom
import { act } from 'react';
import { afterEach, describe, expect, it, vi } from 'vite-plus/test';

import {
    type FakeApi,
    type RenderedReader,
    article,
    entry,
    library,
    renderReader,
    subscription,
} from '../testing/reader';

const api: FakeApi = {
    ...library([subscription(1)]),
    'GET /entries?feed=1&unread=true': { entries: [entry(9), entry(8)], next: null, as_of: '2026-12-13T12:00:00Z' },
    'GET /entries/9': article(9),
    'GET /entries/8': article(8),
    'PATCH /entries/9/state': entry(9, { is_read: true }),
    'PATCH /entries/8/state': entry(8, { is_read: true }),
};

let reader: RenderedReader | undefined;

afterEach(() => {
    reader?.unmount();
    vi.unstubAllGlobals();
});

function row(id: number): HTMLElement {
    const element = document.querySelector<HTMLElement>(`[data-entry-id="${id}"]`);
    if (!element) throw new Error(`no row for entry ${id}`);
    return element;
}

async function shown(id: string): Promise<HTMLElement> {
    return vi.waitFor(() => {
        const element = document.getElementById(id);
        if (!element) throw new Error(`#${id} isn't shown`);
        return element;
    });
}

describe('the stream page', () => {
    it('on a narrow screen, moves focus to an opened article and back to its row', async () => {
        reader = await renderReader('/app/feeds/1', api, { wide: false });
        await vi.waitFor(() => row(8));

        await act(async () => row(8).click());
        const heading = await shown('article-8');
        await vi.waitFor(() => expect(document.activeElement).toBe(heading));

        const back = [...document.querySelectorAll('button')].find((button) =>
            button.textContent?.startsWith('Back to'),
        );
        await act(async () => back?.click());
        await vi.waitFor(() => expect(document.activeElement).toBe(row(8)));
        expect(reader.router.state.location.search).toEqual({});
    });

    it('on a wide screen, leaves focus on a clicked row but moves it to the article opened with j', async () => {
        reader = await renderReader('/app/feeds/1', api, { wide: true });
        await vi.waitFor(() => row(9));

        row(9).focus();
        await act(async () => row(9).click());
        await shown('article-9');
        expect(document.activeElement).toBe(row(9));

        await act(async () => window.dispatchEvent(new KeyboardEvent('keydown', { key: 'j' })));
        const heading = await shown('article-8');
        await vi.waitFor(() => expect(document.activeElement).toBe(heading));
    });
});
