// @vitest-environment jsdom
import { act } from 'react';
import { afterEach, describe, expect, it, vi } from 'vite-plus/test';

import { type RenderedReader, library, renderReader, subscription } from '../testing/reader';

let reader: RenderedReader | undefined;

afterEach(() => {
    reader?.unmount();
    vi.unstubAllGlobals();
});

function input(id: string): HTMLInputElement {
    const element = document.getElementById(id);
    if (!(element instanceof HTMLInputElement)) throw new Error(`no input #${id}`);
    return element;
}

function button(row: HTMLElement, name: string): HTMLButtonElement {
    const found = [...row.querySelectorAll('button')].find((button) => button.textContent === name);
    if (!found) throw new Error(`no ${name} button`);
    return found;
}

/** Type into a controlled input the way React sees a user do it: through the prototype's setter, because
 * React watches the element's own `value` property. */
function type(element: HTMLInputElement, value: string) {
    // oxlint-disable-next-line typescript/unbound-method -- the setter is called with the element as `this`.
    const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')?.set;
    setter?.call(element, value);
    element.dispatchEvent(new Event('input', { bubbles: true }));
}

const feeds = [subscription(1, { title: 'Daily', folder: ' News' }), subscription(2, { title: 'Weekly' })];
const api = {
    ...library(feeds),
    'PATCH /subscriptions/1': new Response(null, { status: 204 }),
    'DELETE /subscriptions/1': new Response(null, { status: 204 }),
};

function status(): string | null | undefined {
    return document.querySelector('[role="status"]')?.textContent;
}

describe('the manage feeds page', () => {
    it('renames a feed without refiling it, keeps focus on its name and says it saved', async () => {
        reader = await renderReader('/app/subscriptions', api, { wide: true });
        const name = await vi.waitFor(() => input('feed-1-title'));

        await act(async () => type(name, 'Daily news'));
        await act(async () => name.form?.requestSubmit());

        await vi.waitFor(() =>
            expect(reader?.requests.filter((request) => request.key === 'PATCH /subscriptions/1')).toEqual([
                { key: 'PATCH /subscriptions/1', body: { title: 'Daily news' } },
            ]),
        );
        await vi.waitFor(() => expect(status()).toBe('Saved.'));
        expect(document.activeElement).toBe(input('feed-1-title'));
    });

    it('moves focus to the next feed after an unsubscribe and says it was removed', async () => {
        vi.stubGlobal('confirm', () => true);
        reader = await renderReader('/app/subscriptions', api, { wide: true });
        const row = await vi.waitFor(() => input('feed-1-title').closest('li') as HTMLElement);

        await act(async () => button(row, 'Unsubscribe').click());

        await vi.waitFor(() => expect(status()).toBe('Removed.'));
        expect(document.activeElement).toBe(input('feed-2-title'));
    });
});
