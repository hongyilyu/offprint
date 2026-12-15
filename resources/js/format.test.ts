import { expect, test } from 'vitest';

import { ago, byDay, describeStatus, entryLink, until } from './format';
import type { Entry } from './types';

const NOW = Date.parse('2026-12-13T12:00:00Z');
const back = (hours: number) => new Date(NOW - hours * 3_600_000).toISOString();

test('an age reads in the largest unit that fits', () => {
    expect([0.01, 1 / 60, 0.2, 3, 47, 72, 24 * 59, 24 * 90, 24 * 800].map((hours) => ago(back(hours), NOW))).toEqual([
        'just now',
        '1 min ago',
        '12 min ago',
        '3 hours ago',
        '47 hours ago',
        '3 days ago',
        '59 days ago',
        '3 months ago',
        '2 years ago',
    ]);
});

test('a time that has passed is "soon"', () => {
    expect(until(back(-0.5), NOW)).toBe('in 30 min');
    expect(until(back(1), NOW)).toBe('soon');
});

test('a failing feed says why, how many times it failed, and when it is tried again', () => {
    const status = {
        state: 'failing',
        error: 'the address answered 404 Not Found',
        retry_at: back(-2),
    } as const;

    expect(describeStatus({ ...status, failures: 1 }, NOW)).toBe(
        'The address answered 404 Not Found. Next try in 2 hours.',
    );
    expect(describeStatus({ ...status, failures: 4 }, NOW)).toBe(
        'The address answered 404 Not Found. Failed 4 times; next try in 2 hours.',
    );
});

test('articles group into runs that share a day, in the order given', () => {
    const noon = new Date(2026, 11, 13, 12).toISOString();
    const morning = new Date(2026, 11, 13, 8).toISOString();
    const dayBefore = new Date(2026, 11, 12, 23).toISOString();

    const days = byDay([noon, morning, dayBefore], (moment) => moment);

    expect(days.map((day) => day.items)).toEqual([[noon, morning], [dayBefore]]);
});

test('only a web address is offered as an article link', () => {
    const entry = { url: 'https://feeds.test/a' } as Entry;
    const others = ['javascript:alert(1)', 'data:text/html,x', 'ftp://feeds.test/a', '//feeds.test/a', null];

    expect(entryLink(entry)).toBe('https://feeds.test/a');
    expect(others.map((url) => entryLink({ ...entry, url }))).toEqual([null, null, null, null, null]);
});
