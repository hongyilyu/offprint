import { expect, test, vi } from 'vitest';

import { pageLoader, reloadWhenRestored } from './starting-over';

const browser = () => ({ reload: vi.fn(), replace: vi.fn() });

test("starting over at an address takes the old page's place in history, so Back can't return to it", () => {
    const location = browser();

    pageLoader(location)('/app/login');

    expect(location.replace).toHaveBeenCalledWith('/app/login');
    expect(location.reload).not.toHaveBeenCalled();
});

test('starting over where the page is loads it again', () => {
    const location = browser();

    pageLoader(location)();

    expect(location.reload).toHaveBeenCalledOnce();
    expect(location.replace).not.toHaveBeenCalled();
});

test('a page the browser kept and shows again is loaded anew', () => {
    const location = browser();
    reloadWhenRestored(location);

    window.dispatchEvent(new PageTransitionEvent('pageshow', { persisted: false }));
    expect(location.reload).not.toHaveBeenCalled();
    window.dispatchEvent(new PageTransitionEvent('pageshow', { persisted: true }));

    expect(location.reload).toHaveBeenCalledOnce();
});
