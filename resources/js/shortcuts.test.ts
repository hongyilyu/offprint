// @vitest-environment jsdom
import { describe, expect, it } from 'vite-plus/test';

import { shortcutFor } from './shortcuts';

const handlers = { j: () => {}, s: () => {} };

function press(key: string, init: KeyboardEventInit = {}, target: EventTarget = document.body) {
    const event = new KeyboardEvent('keydown', { key, ...init });
    Object.defineProperty(event, 'target', { value: target });
    return shortcutFor(event, handlers, { repeat: false });
}

describe('shortcutFor', () => {
    it('runs a shortcut with Caps Lock on, but leaves Shift and other modifiers to the browser', () => {
        expect(press('j')).toBe(handlers.j);
        expect(press('J')).toBe(handlers.j);
        expect(press('J', { shiftKey: true })).toBeUndefined();
        expect(press('j', { ctrlKey: true })).toBeUndefined();
        expect(press('s', { metaKey: true })).toBeUndefined();
    });

    it('ignores a held key for shortcuts that toggle, and repeats the others', () => {
        const held = (key: string) => new KeyboardEvent('keydown', { key, repeat: true });

        expect(shortcutFor(held('s'), handlers, { repeat: false })).toBeUndefined();
        expect(shortcutFor(held('j'), handlers, { repeat: true })).toBe(handlers.j);
    });

    it('leaves keys typed into a field alone', () => {
        expect(press('j', {}, document.createElement('input'))).toBeUndefined();
        expect(press('s', {}, document.createElement('textarea'))).toBeUndefined();
    });
});
