import { expect, test } from 'vitest';

import { returnPath } from './return-path';

test.each([
    '/../web-api/subscriptions',
    '/feeds/../../web-api/subscriptions',
    '/%2e%2e/web-api/subscriptions',
    '/.%2E/web-api/subscriptions',
    '/..\\web-api\\subscriptions',
    '/.\t./web-api/subscriptions',
    '/.\n./web-api/session',
    '/.\r./web-api/session',
    '/%2\te%2e/web-api/session',
    '/.. ',
    '/..',
    '/../appendix/feeds',
    '//elsewhere.example/feeds',
    '/login',
    '/login?redirect=%2Fstarred',
    'https://elsewhere.example/app/feeds/1',
    'starred',
    '',
    undefined,
    7,
])('a value that leads out of the app, or back to sign-in, is no page to return to: %j', (value) => {
    expect(returnPath(value, '/app')).toBeUndefined();
});

test.each([
    ['/', '/'],
    ['/starred', '/starred'],
    ['/feeds/1?show=unread', '/feeds/1?show=unread'],
    ['/folders/Caf%C3%A9%20%2F%20bar', '/folders/Caf%C3%A9%20%2F%20bar'],
    ['/feeds/../starred', '/starred'],
])('a page inside the app is returned to as a browser reads it: %j', (value, page) => {
    expect(returnPath(value, '/app')).toBe(page);
});
