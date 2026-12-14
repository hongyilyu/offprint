import { expect, test, vi } from 'vitest';

import { leaveNothingBehind, pageLoader } from './starting-over';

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

test('a page is emptied as the browser puts it away, so a kept copy holds nothing', () => {
    const location = browser();
    const empty = vi.fn();
    leaveNothingBehind(empty, location);

    window.dispatchEvent(new PageTransitionEvent('pagehide', { persisted: true }));

    expect(empty).toHaveBeenCalledOnce();
    expect(location.reload).not.toHaveBeenCalled();
});

test('a page the browser kept and shows again is emptied and loaded anew', () => {
    const location = browser();
    const empty = vi.fn();
    leaveNothingBehind(empty, location);

    window.dispatchEvent(new PageTransitionEvent('pageshow', { persisted: false }));
    expect(empty).not.toHaveBeenCalled();
    expect(location.reload).not.toHaveBeenCalled();
    window.dispatchEvent(new PageTransitionEvent('pageshow', { persisted: true }));

    expect(empty).toHaveBeenCalledOnce();
    expect(location.reload).toHaveBeenCalledOnce();
});

test('Back pressed while the next page is still on its way loads the page again where Back took it', () => {
    const location = browser();
    pageLoader(location)('/app/login');

    window.dispatchEvent(new PopStateEvent('popstate'));

    expect(location.reload).toHaveBeenCalledOnce();
});

test('Back on a page that has not been asked to start over loads nothing again', () => {
    const location = browser();
    pageLoader(location);
    leaveNothingBehind(vi.fn(), location);

    window.dispatchEvent(new PopStateEvent('popstate'));

    expect(location.reload).not.toHaveBeenCalled();
});

test('Back pressed again while that load is on its way loads the page again', () => {
    const location = browser();
    pageLoader(location)('/app/login');

    window.dispatchEvent(new PopStateEvent('popstate'));
    window.dispatchEvent(new PopStateEvent('popstate'));

    expect(location.reload).toHaveBeenCalledTimes(2);
});

test('Back pressed while a page shown again is loading anew loads it again where Back took it', () => {
    const location = browser();
    leaveNothingBehind(vi.fn(), location);
    window.dispatchEvent(new PageTransitionEvent('pageshow', { persisted: true }));

    window.dispatchEvent(new PopStateEvent('popstate'));

    expect(location.reload).toHaveBeenCalledTimes(2);
});
